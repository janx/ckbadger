//! Transaction index operations.

use anyhow::{anyhow, Context};
use std::collections::HashMap;

use crate::keys;
use crate::store::CkbadgerStore;
use crate::types::TxIndexEntry;

pub(crate) type TxByHashBatchEntry = (Vec<u8>, Option<(i64, i32, TxIndexEntry)>);
/// A canonical transaction's hash and its location: `(tx_hash, block_num, tx_idx)`.
pub type TxLocation = ([u8; 32], i64, i32);

pub(crate) type CanonicalTxIdentityBatchEntry = (Vec<u8>, Option<(i64, i32, Vec<u8>)>);

use crate::bytes_to_hex;

use ckbadger_common::cycles::ReplayFailure;
use ckbadger_common::cycles_task::{TransactionCycles, TxGroupCyclesRecord};

pub enum TxCyclesWrite<'a> {
    ExecutionExempt,
    Groups(&'a TransactionCycles),
    ReplayFailed {
        block_hash: [u8; 32],
        failure: ReplayFailure,
    },
}

impl CkbadgerStore {
    pub fn get_tx_index(
        &self,
        block_num: i64,
        tx_idx: i32,
    ) -> anyhow::Result<Option<TxIndexEntry>> {
        let key = keys::encode_composite(&[
            &keys::encode_block_num(block_num),
            &keys::encode_tx_idx(tx_idx),
        ]);
        match self.get_cf(self.cf_tx_index(), &key)? {
            Some(value) => Ok(Some(bincode::deserialize(&value)?)),
            None => Ok(None),
        }
    }

    /// Look up block_num and tx_idx by transaction hash.
    pub fn get_tx_location(&self, tx_hash: &[u8]) -> anyhow::Result<Option<(i64, i32)>> {
        match self.get_cf(self.cf_tx_hash_map(), tx_hash)? {
            None => Ok(None),
            Some(value) if value.len() == 12 => {
                let block_num = keys::decode_block_num(&value[..8]);
                let tx_idx = keys::decode_tx_idx(&value[8..12]);
                Ok(Some((block_num, tx_idx)))
            }
            Some(value) => {
                anyhow::bail!(
                    "tx_hash_map: corrupt value length {} (expected 12) for tx_hash=0x{}",
                    value.len(),
                    bytes_to_hex(tx_hash)
                )
            }
        }
    }

    /// For each of `prefixes`, every canonical transaction whose hash starts
    /// with it, in hash order, with its location: `(tx_hash, block_num,
    /// tx_idx)`, index-aligned with `prefixes`. One iterator over the hash map
    /// for them all ([`CkbadgerStore::prefix_rows_many_cf`]). A proposal short
    /// id is such a prefix (RFC 0020: a transaction's proposal id is the first
    /// bits of its hash), so this is how a block's short ids are resolved to
    /// the transactions they name.
    pub fn get_tx_locations_by_hash_prefixes(
        &self,
        prefixes: &[&[u8]],
    ) -> anyhow::Result<Vec<Vec<TxLocation>>> {
        for prefix in prefixes {
            anyhow::ensure!(
                (1..=32).contains(&prefix.len()),
                "tx_hash_map: a hash prefix is 1 to 32 bytes, got {} (0x{})",
                prefix.len(),
                bytes_to_hex(prefix)
            );
        }
        let rows = self
            .prefix_rows_many_cf(self.cf_tx_hash_map(), prefixes)
            .context("tx_hash_map: prefix read")?;
        rows.into_iter()
            .map(|under| {
                under
                    .into_iter()
                    .map(|(key, value)| {
                        let tx_hash: [u8; 32] = key.as_ref().try_into().map_err(|_| {
                            anyhow!(
                                "tx_hash_map: key 0x{} is {} bytes, expected 32",
                                bytes_to_hex(&key),
                                key.len()
                            )
                        })?;
                        anyhow::ensure!(
                            value.len() == 12,
                            "tx_hash_map: corrupt value length {} (expected 12) for tx_hash=0x{}",
                            value.len(),
                            bytes_to_hex(&tx_hash)
                        );
                        Ok((
                            tx_hash,
                            keys::decode_block_num(&value[..8]),
                            keys::decode_tx_idx(&value[8..12]),
                        ))
                    })
                    .collect()
            })
            .collect()
    }

    /// Get full transaction info: location + index entry.
    pub fn get_tx_by_hash(
        &self,
        tx_hash: &[u8],
    ) -> anyhow::Result<Option<(i64, i32, TxIndexEntry)>> {
        if let Some((block_num, tx_idx)) = self.get_tx_location(tx_hash)? {
            let entry = self.get_tx_index(block_num, tx_idx)?.ok_or_else(|| anyhow!(
                "tx_hash_map points to missing tx_index: hash=0x{}, block={block_num}, index={tx_idx}",
                bytes_to_hex(tx_hash)
            ))?;
            anyhow::ensure!(entry.tx_hash.as_slice() == tx_hash,
                "tx_hash_map/index hash mismatch: requested=0x{}, indexed=0x{}, block={block_num}, index={tx_idx}",
                bytes_to_hex(tx_hash), bytes_to_hex(&entry.tx_hash));
            return Ok(Some((block_num, tx_idx, entry)));
        }
        Ok(None)
    }

    /// Batch-fetch transaction location + index entry by tx hash.
    pub fn get_txs_by_hash_batch(
        &self,
        tx_hashes: &[Vec<u8>],
    ) -> anyhow::Result<Vec<TxByHashBatchEntry>> {
        if tx_hashes.is_empty() {
            return Ok(Vec::new());
        }

        let tx_hash_cf = self.cf_tx_hash_map();
        let tx_index_cf = self.cf_tx_index();

        let tx_hash_cf_keys: Vec<(&rocksdb::ColumnFamily, &[u8])> = tx_hashes
            .iter()
            .map(|hash| (tx_hash_cf, hash.as_slice()))
            .collect();
        let location_values = self.multi_get_cf(tx_hash_cf_keys);

        let mut locations: Vec<Option<(i64, i32)>> = vec![None; tx_hashes.len()];
        let mut present_indices = Vec::new();
        let mut tx_index_keys: Vec<Vec<u8>> = Vec::new();
        for (i, value_result) in location_values.into_iter().enumerate() {
            match value_result {
                Ok(Some(value)) => {
                    if value.len() != 12 {
                        return Err(anyhow!(
                            "invalid tx_hash_map value length in get_txs_by_hash_batch: tx_hash=0x{}, value_len={}",
                            bytes_to_hex(&tx_hashes[i]),
                            value.len()
                        ));
                    }
                    let block_num = keys::decode_block_num(&value[..8]);
                    let tx_idx = keys::decode_tx_idx(&value[8..12]);
                    locations[i] = Some((block_num, tx_idx));
                    present_indices.push(i);
                    tx_index_keys.push(keys::encode_composite(&[
                        &keys::encode_block_num(block_num),
                        &keys::encode_tx_idx(tx_idx),
                    ]));
                }
                Ok(None) => {}
                Err(e) => {
                    return Err(anyhow!(
                        "rocksdb multi_get failed in get_txs_by_hash_batch: tx_hash=0x{}, error={}",
                        bytes_to_hex(&tx_hashes[i]),
                        e
                    ));
                }
            }
        }

        let tx_index_cf_keys: Vec<(&rocksdb::ColumnFamily, &[u8])> = tx_index_keys
            .iter()
            .map(|key| (tx_index_cf, key.as_slice()))
            .collect();
        let tx_index_values = self.multi_get_cf(tx_index_cf_keys);
        let mut tx_entries: HashMap<usize, TxIndexEntry> = HashMap::new();
        for (batch_idx, value_result) in tx_index_values.into_iter().enumerate() {
            let out_idx = present_indices[batch_idx];
            match value_result {
                Ok(Some(value)) => {
                    let entry = bincode::deserialize::<TxIndexEntry>(&value).map_err(|e| {
                        anyhow!(
                            "failed to deserialize tx index in get_txs_by_hash_batch: tx_hash=0x{}, error={}",
                            bytes_to_hex(&tx_hashes[out_idx]),
                            e
                        )
                    })?;
                    anyhow::ensure!(
                        entry.tx_hash.as_slice() == tx_hashes[out_idx].as_slice(),
                        "tx_hash_map/index hash mismatch: requested=0x{}, indexed=0x{}",
                        bytes_to_hex(&tx_hashes[out_idx]),
                        bytes_to_hex(&entry.tx_hash)
                    );
                    tx_entries.insert(out_idx, entry);
                }
                Ok(None) => {
                    let (block_num, tx_idx) =
                        locations[out_idx].expect("location recorded for present index");
                    return Err(anyhow!("tx_hash_map points to missing tx_index: hash=0x{}, block={block_num}, index={tx_idx}", bytes_to_hex(&tx_hashes[out_idx])));
                }
                Err(e) => {
                    return Err(anyhow!(
                        "rocksdb multi_get failed while reading tx_index in get_txs_by_hash_batch: tx_hash=0x{}, error={}",
                        bytes_to_hex(&tx_hashes[out_idx]),
                        e
                    ));
                }
            }
        }

        let mut out = Vec::with_capacity(tx_hashes.len());
        for (i, tx_hash) in tx_hashes.iter().enumerate() {
            let item = locations[i].and_then(|(block_num, tx_idx)| {
                tx_entries
                    .get(&i)
                    .cloned()
                    .map(|entry| (block_num, tx_idx, entry))
            });
            out.push((tx_hash.clone(), item));
        }
        Ok(out)
    }

    /// Batch-fetch canonical transaction identity by tx hash:
    /// `(block_num, tx_idx, canonical_block_hash)`.
    pub fn get_canonical_tx_identities_by_hash_batch(
        &self,
        tx_hashes: &[Vec<u8>],
    ) -> anyhow::Result<Vec<CanonicalTxIdentityBatchEntry>> {
        let tx_rows = self.get_txs_by_hash_batch(tx_hashes)?;
        if tx_rows.is_empty() {
            return Ok(Vec::new());
        }

        let mut block_numbers = Vec::new();
        let mut seen_blocks = std::collections::HashSet::new();
        for (_, row_opt) in &tx_rows {
            if let Some((block_num, _, _)) = row_opt {
                if seen_blocks.insert(*block_num) {
                    block_numbers.push(*block_num);
                }
            }
        }

        let headers_by_block = self.get_block_headers_batch(&block_numbers)?;
        let mut out = Vec::with_capacity(tx_rows.len());
        for (tx_hash, row_opt) in tx_rows {
            let identity = match row_opt {
                Some((block_num, tx_idx, _)) => {
                    let header = headers_by_block.get(&block_num).ok_or_else(|| {
                        anyhow!(
                            "missing block header while resolving canonical tx identity: tx_hash=0x{}, block_num={}, tx_idx={}",
                            bytes_to_hex(&tx_hash),
                            block_num,
                            tx_idx
                        )
                    })?;
                    Some((block_num, tx_idx, header.hash.clone()))
                }
                None => None,
            };
            out.push((tx_hash, identity));
        }
        Ok(out)
    }

    /// Atomically verify canonical identity and persist cycles at a known slot.
    /// The write gate excludes every domain batch commit, including reorg cleanup.
    pub fn persist_tx_cycles(
        &self,
        block_num: i64,
        tx_idx: i32,
        expected_hash: &[u8; 32],
        write: TxCyclesWrite<'_>,
    ) -> anyhow::Result<()> {
        self.with_domain_write_gate(|db| {
            let mapped = self.get_tx_location(expected_hash)?.ok_or_else(|| anyhow!(
                "canonical tx identity disappeared: hash=0x{}, block={block_num}, index={tx_idx}",
                bytes_to_hex(expected_hash)
            ))?;
            anyhow::ensure!(mapped == (block_num, tx_idx),
                "canonical tx identity moved: hash=0x{}, expected={block_num}:{tx_idx}, actual={}:{}",
                bytes_to_hex(expected_hash), mapped.0, mapped.1);
            let mut entry = self.get_tx_index(block_num, tx_idx)?.ok_or_else(|| anyhow!(
                "canonical tx index disappeared: hash=0x{}, block={block_num}, index={tx_idx}",
                bytes_to_hex(expected_hash)
            ))?;
            anyhow::ensure!(entry.tx_hash == *expected_hash,
                "canonical tx identity changed: expected=0x{}, actual=0x{}, block={block_num}, index={tx_idx}",
                bytes_to_hex(expected_hash), bytes_to_hex(&entry.tx_hash));
            anyhow::ensure!(entry.cycles.is_none_or(|stored| stored >= -1),
                "invalid stored cycles: block={block_num}, index={tx_idx}, hash=0x{}, cycles={:?}",
                bytes_to_hex(expected_hash), entry.cycles);
            let (cycles, record) = match write {
                TxCyclesWrite::ExecutionExempt => {
                    anyhow::ensure!(entry.is_cellbase || block_num == 0,
                        "non-exempt transaction cannot skip cycles replay: block={block_num}, index={tx_idx}");
                    anyhow::ensure!(entry.cycles.is_none_or(|stored| stored == 0),
                        "execution-exempt transaction has nonzero stored cycles: block={block_num}, index={tx_idx}, cycles={:?}", entry.cycles);
                    (0, None)
                }
                TxCyclesWrite::Groups(groups) => {
                    anyhow::ensure!(!entry.is_cellbase && block_num != 0,
                        "execution-exempt transaction cannot store replay groups: hash=0x{}, block={block_num}, index={tx_idx}", bytes_to_hex(expected_hash));
                    groups.validate().map_err(anyhow::Error::msg)?;
                    anyhow::ensure!(!entry.cycles.is_some_and(|stored| stored > 0 && stored != groups.cycles),
                        "cycles total mismatch: block={block_num}, index={tx_idx}, hash=0x{}, stored={:?}, calculated={}",
                        bytes_to_hex(expected_hash), entry.cycles, groups.cycles);
                    (groups.cycles, Some(TxGroupCyclesRecord::Complete(groups.clone())))
                }
                TxCyclesWrite::ReplayFailed { block_hash, failure } => {
                    anyhow::ensure!(!entry.is_cellbase && block_num != 0,
                        "execution-exempt transaction cannot store replay failure: hash=0x{}, block={block_num}, index={tx_idx}", bytes_to_hex(expected_hash));
                    anyhow::ensure!(!matches!(self.get_tx_group_cycles_record(expected_hash)?, Some(TxGroupCyclesRecord::Complete(_))),
                        "complete cycles replay cannot regress to failed: hash=0x{}, block={block_num}, index={tx_idx}", bytes_to_hex(expected_hash));
                    (entry.cycles.filter(|stored| *stored > 0).unwrap_or(-1),
                        Some(TxGroupCyclesRecord::Failed { block_hash, failure }))
                }
            };
            if let Some(record) = &record {
                let header = self.get_block_header(block_num)?.ok_or_else(|| anyhow!(
                    "canonical block disappeared while persisting cycles: block={block_num}"
                ))?;
                let record_hash = match record {
                    TxGroupCyclesRecord::Complete(groups) => groups.block_hash,
                    TxGroupCyclesRecord::Failed { block_hash, .. } => *block_hash,
                };
                anyhow::ensure!(header.hash.as_slice() == record_hash,
                    "canonical block changed while persisting cycles: block={block_num}");
            }
            entry.cycles = Some(cycles);
            let key = keys::encode_composite(&[
                &keys::encode_block_num(block_num),
                &keys::encode_tx_idx(tx_idx),
            ]);
            // An unjournaled StoreBatch, so the journal discipline sees each
            // write (both CFs are RangeByBlock), written under the gate the
            // closure holds: the store's only raw WriteBatch commit is the
            // rollback core's.
            let mut batch = crate::StoreBatch::new(self);
            batch.put_raw_cf_by_name(
                crate::store::CF_TX_INDEX,
                &key,
                &bincode::serialize(&entry).with_context(|| {
                    format!("failed to serialize tx index entry {block_num}:{tx_idx}")
                })?,
            )?;
            // The record lives at the transaction's canonical slot, so the
            // rollback that removes the slot's tx_index row removes it too.
            if let Some(record) = record {
                batch.put_raw_cf_by_name(
                    crate::store::CF_TX_GROUP_CYCLES,
                    &key,
                    &bincode::serialize(&record)?,
                )?;
            } else {
                batch.delete_raw_cf_by_name(crate::store::CF_TX_GROUP_CYCLES, &key)?;
            }
            db.write(batch.into_write_batch()?).with_context(|| format!(
                "failed to write canonical tx cycles: hash=0x{}, block={block_num}, index={tx_idx}",
                bytes_to_hex(expected_hash)
            ))
        })
    }

    /// The lazy cycles record of a canonical transaction: read at the
    /// transaction's canonical slot (`tx_hash_map` -> `block ‖ tx_idx`), so a
    /// record of a slot another block once held cannot be read.
    pub fn get_tx_group_cycles_record(
        &self,
        tx_hash: &[u8],
    ) -> anyhow::Result<Option<TxGroupCyclesRecord>> {
        let Some((block_num, tx_idx, tx)) = self.get_tx_by_hash(tx_hash)? else {
            return Ok(None);
        };
        let Some(bytes) = self.get_cf(
            self.cf_tx_group_cycles(),
            &keys::encode_tx_slot_key(block_num, tx_idx),
        )?
        else {
            return Ok(None);
        };
        let record: TxGroupCyclesRecord = bincode::deserialize(&bytes).with_context(|| {
            format!(
                "undecodable lazy group cycles: tx=0x{} block={block_num} index={tx_idx}",
                hex::encode(tx_hash)
            )
        })?;
        if let TxGroupCyclesRecord::Complete(result) = &record {
            result.validate().map_err(anyhow::Error::msg)?;
            anyhow::ensure!(
                tx.cycles == Some(result.cycles),
                "lazy group cycles differ from canonical total: tx=0x{} total={:?} groups={}",
                hex::encode(tx_hash),
                tx.cycles,
                result.cycles
            );
        }
        Ok(Some(record))
    }

    pub fn get_tx_cycles_result(
        &self,
        tx_hash: &[u8],
    ) -> anyhow::Result<Option<TransactionCycles>> {
        Ok(match self.get_tx_group_cycles_record(tx_hash)? {
            Some(TxGroupCyclesRecord::Complete(result)) => Some(result),
            Some(TxGroupCyclesRecord::Failed { .. }) | None => None,
        })
    }

    /// List transactions for a block, ordered by tx_index.
    pub fn list_block_txs(&self, block_num: i64) -> anyhow::Result<Vec<(i32, TxIndexEntry)>> {
        let prefix = keys::encode_block_num(block_num);
        let iter = self.prefix_iterator_cf(self.cf_tx_index(), &prefix);

        let mut results = Vec::new();
        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!("failed to iterate tx_index in list_block_txs: {}", e)
            })?;
            if !key.starts_with(&prefix) {
                break;
            }
            if key.len() == 12 {
                let tx_idx = keys::decode_tx_idx(&key[8..12]);
                let entry: TxIndexEntry = bincode::deserialize(&value)?;
                results.push((tx_idx, entry));
            }
        }
        Ok(results)
    }

    /// List the highest-indexed transactions below `before_tx_idx`, in ascending order.
    ///
    /// Collects all entries with `tx_idx < before_tx_idx`, then returns the last
    /// `limit` entries (the ones closest to the cursor). This is used for
    /// descending cross-block pagination where we need the highest tx indices
    /// within a block that are below the cursor position.
    pub fn list_block_txs_before(
        &self,
        block_num: i64,
        before_tx_idx: i32,
        limit: usize,
    ) -> anyhow::Result<Vec<(i32, TxIndexEntry)>> {
        let prefix = keys::encode_block_num(block_num);
        let iter = self.prefix_iterator_cf(self.cf_tx_index(), &prefix);

        let mut all = Vec::new();
        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!("failed to iterate tx_index in list_block_txs_before: {}", e)
            })?;
            if !key.starts_with(&prefix) {
                break;
            }
            if key.len() == 12 {
                let tx_idx = keys::decode_tx_idx(&key[8..12]);
                if tx_idx >= before_tx_idx {
                    break;
                }
                let entry: TxIndexEntry = bincode::deserialize(&value)?;
                all.push((tx_idx, entry));
            }
        }
        // Return the last `limit` entries (highest tx_idx values below cursor)
        if all.len() > limit {
            Ok(all.split_off(all.len() - limit))
        } else {
            Ok(all)
        }
    }

    /// List transactions for a block with tx_idx > `after_tx_idx`, ordered ascending.
    /// Returns at most `limit` entries. Used for ascending single-block pagination.
    pub fn list_block_txs_after(
        &self,
        block_num: i64,
        after_tx_idx: i32,
        limit: usize,
    ) -> anyhow::Result<Vec<(i32, TxIndexEntry)>> {
        let prefix = keys::encode_block_num(block_num);
        let iter = self.prefix_iterator_cf(self.cf_tx_index(), &prefix);

        let mut results = Vec::new();
        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!("failed to iterate tx_index in list_block_txs_after: {}", e)
            })?;
            if !key.starts_with(&prefix) {
                break;
            }
            if key.len() == 12 {
                let tx_idx = keys::decode_tx_idx(&key[8..12]);
                if tx_idx <= after_tx_idx {
                    continue;
                }
                let entry: TxIndexEntry = bincode::deserialize(&value)?;
                results.push((tx_idx, entry));
                if results.len() >= limit {
                    break;
                }
            }
        }
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;
    use crate::StoreBatch;

    fn make_header(hash_byte: u8) -> crate::types::CachedBlockHeader {
        crate::types::CachedBlockHeader {
            hash: vec![hash_byte; 32],
            timestamp: 1_700_000_000_000,
            epoch_number: 0,
            epoch_index: 0,
            epoch_length: 1,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_000_000,
        }
    }

    /// A proposal short id resolves to every canonical transaction whose hash
    /// starts with it, with its location, and to nothing else: not a hash
    /// that shares fewer bytes, not one just past the prefix.
    #[test]
    fn hash_prefix_lists_every_transaction_under_it_with_its_location() {
        let dir = tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let short_id = [0xA2u8; 10];
        let under = |tail: u8| {
            let mut hash = [tail; 32];
            hash[..10].copy_from_slice(&short_id);
            hash
        };
        let mut near = under(0x00);
        near[9] = 0xA1; // shares nine bytes
        let mut past = under(0x00);
        past[9] = 0xA3; // the next prefix up
        let mut batch = StoreBatch::new(&store);
        batch.put_tx_hash_map(&under(0x02), 21_120_342, 3);
        batch.put_tx_hash_map(&under(0x01), 21_120_401, 1);
        batch.put_tx_hash_map(&near, 7, 1);
        batch.put_tx_hash_map(&past, 8, 1);
        batch.commit().unwrap();

        // asked out of order and next to each other, one iterator answers each prefix exactly
        let other: &[u8] = &[0xA2, 0xA2, 0x00];
        assert_eq!(
            store
                .get_tx_locations_by_hash_prefixes(&[other, &short_id, &near[..10]])
                .unwrap(),
            vec![
                vec![],
                vec![(under(0x01), 21_120_401, 1), (under(0x02), 21_120_342, 3)],
                vec![(near, 7, 1)],
            ]
        );
        assert!(store.get_tx_locations_by_hash_prefixes(&[&[]]).is_err());
    }

    #[test]
    fn failed_group_replay_preserves_scalar_and_can_be_retried() {
        let dir = tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let tx_hash = [0x11u8; 32];
        let block_num = 123;
        let tx_idx = 2;

        let mut batch = StoreBatch::new(&store);
        batch.put_tx_hash_map(&tx_hash, block_num, tx_idx);
        batch.put_tx_index(
            block_num,
            tx_idx,
            &TxIndexEntry {
                tx_hash,
                is_cellbase: false,
                timestamp: 1_700_000_000_000,
                inputs_count: 1,
                outputs_count: 1,
                fee: 1_000,
                tx_size: 200,
                cycles: Some(12_345),
                semantic_tags: 0,
            },
        );
        batch.commit().unwrap();

        let (_, _, updated) = store.get_tx_by_hash(&tx_hash).unwrap().unwrap();
        assert_eq!(updated.cycles, Some(12_345));
        assert_eq!(updated.tx_hash, tx_hash);
        use ckbadger_common::cycles_task::{ScriptGroupCycles, ScriptGroupKind, TransactionCycles};
        let mut header_batch = StoreBatch::new(&store);
        header_batch.put_block_header(block_num, &make_header(0x77));
        header_batch.commit().unwrap();
        // The cycles worker runs under the indexer's journal discipline: its
        // writes (tx_index, tx_group_cycles) go through an unjournaled
        // StoreBatch and pass it, with no raw WriteBatch.
        store.enforce_journal_discipline();
        store
            .persist_tx_cycles(
                block_num,
                tx_idx,
                &tx_hash,
                TxCyclesWrite::ReplayFailed {
                    block_hash: [0x77; 32],
                    failure: ReplayFailure::DependencyResolution,
                },
            )
            .unwrap();
        assert_eq!(
            store
                .get_tx_index(block_num, tx_idx)
                .unwrap()
                .unwrap()
                .cycles,
            Some(12_345)
        );
        assert_eq!(
            store.get_tx_group_cycles_record(&tx_hash).unwrap(),
            Some(TxGroupCyclesRecord::Failed {
                block_hash: [0x77; 32],
                failure: ReplayFailure::DependencyResolution
            })
        );
        // The record lives at the transaction's canonical slot, in its own
        // RangeByBlock CF, so a rollback of the block removes it.
        assert!(store
            .get_cf(
                store.cf_tx_group_cycles(),
                &keys::encode_tx_slot_key(block_num, tx_idx)
            )
            .unwrap()
            .is_some());
        let result = TransactionCycles {
            block_hash: [0x77; 32],
            cycles: 12_345,
            groups: vec![
                ScriptGroupCycles {
                    script_hash: [1; 32],
                    group_type: ScriptGroupKind::Lock,
                    cycles: 12_000,
                },
                ScriptGroupCycles {
                    script_hash: [2; 32],
                    group_type: ScriptGroupKind::Type,
                    cycles: 345,
                },
            ],
        };
        store
            .persist_tx_cycles(block_num, tx_idx, &tx_hash, TxCyclesWrite::Groups(&result))
            .unwrap();
        assert_eq!(
            store.get_tx_group_cycles_record(&tx_hash).unwrap(),
            Some(TxGroupCyclesRecord::Complete(result.clone()))
        );
        let bad = TransactionCycles {
            cycles: 12_346,
            ..result.clone()
        };
        assert!(store
            .persist_tx_cycles(block_num, tx_idx, &tx_hash, TxCyclesWrite::Groups(&bad))
            .unwrap_err()
            .to_string()
            .contains("differs"));
        assert_eq!(
            store.get_tx_group_cycles_record(&tx_hash).unwrap(),
            Some(TxGroupCyclesRecord::Complete(result.clone()))
        );
        let mut conflicting_total = result.clone();
        conflicting_total.cycles += 1;
        conflicting_total.groups[0].cycles += 1;
        let error = store
            .persist_tx_cycles(
                block_num,
                tx_idx,
                &tx_hash,
                TxCyclesWrite::Groups(&conflicting_total),
            )
            .expect_err("group execution must not replace a different canonical positive total");
        let message = error.to_string();
        assert!(message.contains("cycles total mismatch"), "{message}");
        assert!(message.contains("block=123"), "{message}");
        assert!(message.contains("index=2"), "{message}");
        assert!(message.contains(&hex::encode(tx_hash)), "{message}");
        assert_eq!(
            store.get_tx_by_hash(&tx_hash).unwrap().unwrap().2.cycles,
            Some(12_345)
        );
        assert_eq!(
            store.get_tx_cycles_result(&tx_hash).unwrap(),
            Some(result.clone())
        );
        let wrong_block = TransactionCycles {
            block_hash: [0x88; 32],
            ..result.clone()
        };
        assert!(store
            .persist_tx_cycles(
                block_num,
                tx_idx,
                &tx_hash,
                TxCyclesWrite::Groups(&wrong_block)
            )
            .unwrap_err()
            .to_string()
            .contains("canonical block changed"));
        assert_eq!(
            store.get_tx_group_cycles_record(&tx_hash).unwrap(),
            Some(TxGroupCyclesRecord::Complete(result.clone()))
        );
        let append_dir = tempdir().unwrap();
        let append = CkbadgerStore::open_append_only(append_dir.path()).unwrap();
        let error = store
            .persist_tx_cycles(
                block_num,
                tx_idx,
                &tx_hash,
                TxCyclesWrite::ReplayFailed {
                    block_hash: [0x77; 32],
                    failure: ReplayFailure::DependencyResolution,
                },
            )
            .expect_err("a complete replay must never regress to failed");
        assert!(error.to_string().contains(&hex::encode(tx_hash)));
        assert!(error.to_string().contains("123"));
        assert_eq!(
            store.get_tx_by_hash(&tx_hash).unwrap().unwrap().2.cycles,
            Some(12_345)
        );
        assert_eq!(
            store.get_tx_group_cycles_record(&tx_hash).unwrap(),
            Some(TxGroupCyclesRecord::Complete(result.clone()))
        );
        assert!(append
            .persist_tx_cycles(
                block_num,
                tx_idx,
                &tx_hash,
                TxCyclesWrite::ReplayFailed {
                    block_hash: [0x77; 32],
                    failure: ReplayFailure::DependencyResolution
                }
            )
            .is_err());
        assert!(append
            .persist_tx_cycles(block_num, tx_idx, &tx_hash, TxCyclesWrite::Groups(&result))
            .is_err());
        assert!(append
            .persist_tx_cycles(block_num, tx_idx, &tx_hash, TxCyclesWrite::ExecutionExempt)
            .is_err());
        assert_eq!(
            append
                .iterator_cf(append.cf_cells(), rocksdb::IteratorMode::Start)
                .count(),
            0
        );
        let stale = store
            .persist_tx_cycles(
                block_num,
                tx_idx,
                &tx_hash,
                TxCyclesWrite::ReplayFailed {
                    block_hash: [0x88; 32],
                    failure: ReplayFailure::DependencyResolution,
                },
            )
            .unwrap_err();
        assert!(stale.to_string().contains(&hex::encode(tx_hash)));
        assert_eq!(
            store.get_tx_group_cycles_record(&tx_hash).unwrap(),
            Some(TxGroupCyclesRecord::Complete(result.clone()))
        );
        store
            .persist_tx_cycles(block_num, tx_idx, &tx_hash, TxCyclesWrite::Groups(&result))
            .unwrap();
        assert_eq!(store.get_tx_cycles_result(&tx_hash).unwrap(), Some(result));
    }

    #[test]
    fn execution_exempt_transactions_reject_group_records_without_mutation() {
        use ckbadger_common::cycles_task::{ScriptGroupCycles, ScriptGroupKind};
        for (block, cellbase) in [(123, true), (0, false)] {
            let dir = tempdir().unwrap();
            let store = CkbadgerStore::open_domain(dir.path()).unwrap();
            let hash = [0x11; 32];
            let mut batch = StoreBatch::new(&store);
            batch.put_block_header(block, &make_header(0x77));
            batch.put_tx_hash_map(&hash, block, 0);
            batch.put_tx_index(
                block,
                0,
                &TxIndexEntry {
                    tx_hash: hash,
                    is_cellbase: cellbase,
                    timestamp: 1,
                    inputs_count: 1,
                    outputs_count: 1,
                    fee: 0,
                    tx_size: 1,
                    cycles: None,
                    semantic_tags: 0,
                },
            );
            batch.commit().unwrap();
            let groups = TransactionCycles {
                block_hash: [0x77; 32],
                cycles: 42,
                groups: vec![ScriptGroupCycles {
                    script_hash: [1; 32],
                    group_type: ScriptGroupKind::Lock,
                    cycles: 42,
                }],
            };
            for write in [
                TxCyclesWrite::Groups(&groups),
                TxCyclesWrite::ReplayFailed {
                    block_hash: [0x77; 32],
                    failure: ReplayFailure::DependencyResolution,
                },
            ] {
                let error = store
                    .persist_tx_cycles(block, 0, &hash, write)
                    .expect_err("execution-exempt transaction cannot have a replay record");
                assert!(error.to_string().contains("execution-exempt"));
                assert_eq!(store.get_tx_index(block, 0).unwrap().unwrap().cycles, None);
                assert_eq!(store.get_tx_group_cycles_record(&hash).unwrap(), None);
            }
        }
    }

    #[test]
    fn invalid_stored_cycles_do_not_change_the_transaction() {
        let dir = tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let tx_hash = [0x11; 32];
        let mut batch = StoreBatch::new(&store);
        batch.put_tx_hash_map(&tx_hash, 123, 2);
        batch.put_tx_index(
            123,
            2,
            &TxIndexEntry {
                tx_hash,
                is_cellbase: false,
                timestamp: 1,
                inputs_count: 1,
                outputs_count: 1,
                fee: 0,
                tx_size: 1,
                cycles: None,
                semantic_tags: 0,
            },
        );
        batch.commit().unwrap();
        let (_, _, mut corrupt) = store.get_tx_by_hash(&tx_hash).unwrap().unwrap();
        corrupt.cycles = Some(-2);
        let mut batch = StoreBatch::new(&store);
        batch.put_tx_index(123, 2, &corrupt);
        batch.commit().unwrap();
        let error = store
            .persist_tx_cycles(123, 2, &tx_hash, TxCyclesWrite::ExecutionExempt)
            .unwrap_err();
        assert!(
            error.to_string().contains("invalid stored cycles"),
            "{error:#}"
        );
        assert_eq!(
            store.get_tx_index(123, 2).unwrap().unwrap().cycles,
            Some(-2)
        );
    }

    #[test]
    fn missing_cycles_identity_is_rejected() {
        let dir = tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let tx_hash = [0x22u8; 32];
        let err = store
            .persist_tx_cycles(123, 2, &tx_hash, TxCyclesWrite::ExecutionExempt)
            .unwrap_err();
        assert!(err.to_string().contains("identity disappeared"));
    }

    #[test]
    fn stale_tx_hash_mapping_cannot_overwrite_replacement_at_same_position() {
        let dir = tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let old_hash = [0x11; 32];
        let replacement_hash = [0x22; 32];
        let mut batch = StoreBatch::new(&store);
        batch.put_tx_hash_map(&old_hash, 12, 1);
        batch.put_tx_index(
            12,
            1,
            &TxIndexEntry {
                tx_hash: replacement_hash,
                is_cellbase: false,
                timestamp: 0,
                inputs_count: 1,
                outputs_count: 1,
                fee: 0,
                tx_size: 1,
                cycles: None,
                semantic_tags: 0,
            },
        );
        batch.commit().unwrap();

        let error = format!(
            "{:#}",
            store
                .persist_tx_cycles(
                    12,
                    1,
                    &old_hash,
                    TxCyclesWrite::ReplayFailed {
                        block_hash: [0; 32],
                        failure: ReplayFailure::DependencyResolution,
                    }
                )
                .unwrap_err()
        );
        assert!(error.contains("identity"), "{error}");
        assert_eq!(store.get_tx_index(12, 1).unwrap().unwrap().cycles, None);
    }

    #[test]
    fn cycles_update_waits_for_canonical_batch_and_rechecks_identity() {
        use std::sync::{mpsc, Arc};
        use std::time::Duration;

        let dir = tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let old_hash = [0x31; 32];
        let replacement_hash = [0x32; 32];
        let old_entry = TxIndexEntry {
            tx_hash: old_hash,
            is_cellbase: false,
            timestamp: 0,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 1,
            cycles: None,
            semantic_tags: 0,
        };
        let mut initial = StoreBatch::new(&store);
        initial.put_tx_hash_map(&old_hash, 12, 1);
        initial.put_tx_index(12, 1, &old_entry);
        initial.commit().unwrap();

        let (started_tx, started_rx) = mpsc::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        let worker_store = Arc::clone(&store);
        store
            .with_domain_write_gate(|db| {
                let worker = std::thread::spawn(move || {
                    started_tx.send(()).unwrap();
                    finished_tx
                        .send(worker_store.persist_tx_cycles(
                            12,
                            1,
                            &old_hash,
                            TxCyclesWrite::ReplayFailed {
                                block_hash: [0; 32],
                                failure: ReplayFailure::DependencyResolution,
                            },
                        ))
                        .unwrap();
                });
                started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
                assert!(finished_rx.recv_timeout(Duration::from_millis(30)).is_err());
                let mut replacement = rocksdb::WriteBatch::default();
                let key =
                    keys::encode_composite(&[&keys::encode_block_num(12), &keys::encode_tx_idx(1)]);
                replacement.put_cf(
                    store.cf_tx_index(),
                    key,
                    bincode::serialize(&TxIndexEntry {
                        tx_hash: replacement_hash,
                        ..old_entry
                    })
                    .unwrap(),
                );
                db.write(replacement)?;
                // The worker can finish only after this gate is released.
                drop(worker);
                Ok(())
            })
            .unwrap();
        let error = finished_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("identity changed"),
            "{error:#}"
        );
        assert_eq!(store.get_tx_index(12, 1).unwrap().unwrap().cycles, None);
    }

    #[test]
    fn tx_hash_map_cannot_resolve_a_missing_indexed_transaction() {
        let dir = tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let requested = [0x31u8; 32];
        let mut batch = StoreBatch::new(&store);
        batch.put_tx_hash_map(&requested, 7, 0);
        batch.commit().unwrap();
        for error in [
            store.get_tx_by_hash(&requested).unwrap_err(),
            store
                .get_txs_by_hash_batch(&[requested.to_vec()])
                .unwrap_err(),
        ] {
            let message = error.to_string();
            assert!(message.contains("missing tx_index"), "{message}");
            assert!(message.contains("block=7"), "{message}");
            assert!(message.contains("index=0"), "{message}");
        }
    }

    #[test]
    fn tx_hash_map_cannot_resolve_a_different_indexed_transaction() {
        let dir = tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let requested = [0x11u8; 32];
        let mut batch = StoreBatch::new(&store);
        batch.put_tx_hash_map(&requested, 7, 0);
        batch.put_tx_index(
            7,
            0,
            &TxIndexEntry {
                tx_hash: [0x22; 32],
                is_cellbase: false,
                timestamp: 1_700_000_000_000,
                inputs_count: 1,
                outputs_count: 1,
                fee: 1,
                tx_size: 100,
                cycles: None,
                semantic_tags: 0,
            },
        );
        batch.commit().unwrap();
        assert!(store
            .get_tx_by_hash(&requested)
            .unwrap_err()
            .to_string()
            .contains("hash mismatch"));
        assert!(store
            .get_txs_by_hash_batch(&[requested.to_vec()])
            .unwrap_err()
            .to_string()
            .contains("hash mismatch"));
    }

    #[test]
    fn test_get_txs_by_hash_batch_reads_multiple_entries() {
        let dir = tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let tx_hash_a = [0x11u8; 32];
        let tx_hash_b = [0x22u8; 32];
        let tx_hash_missing = [0x33u8; 32];

        let entry_a = TxIndexEntry {
            tx_hash: tx_hash_a,
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: 1,
            fee: 1_000,
            tx_size: 200,
            cycles: Some(10),
            semantic_tags: 0,
        };
        let entry_b = TxIndexEntry {
            tx_hash: tx_hash_b,
            is_cellbase: false,
            timestamp: 1_700_000_000_111,
            inputs_count: 2,
            outputs_count: 2,
            fee: 2_000,
            tx_size: 300,
            cycles: Some(20),
            semantic_tags: 0,
        };

        let mut batch = StoreBatch::new(&store);
        batch.put_tx_hash_map(&tx_hash_a, 100, 1);
        batch.put_tx_index(100, 1, &entry_a);
        batch.put_tx_hash_map(&tx_hash_b, 101, 2);
        batch.put_tx_index(101, 2, &entry_b);
        batch.commit().unwrap();

        let rows = store
            .get_txs_by_hash_batch(&[
                tx_hash_a.to_vec(),
                tx_hash_b.to_vec(),
                tx_hash_missing.to_vec(),
            ])
            .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].0, tx_hash_a.to_vec());
        assert_eq!(rows[0].1.as_ref().unwrap().0, 100);
        assert_eq!(rows[0].1.as_ref().unwrap().1, 1);
        assert_eq!(rows[0].1.as_ref().unwrap().2.cycles, Some(10));
        assert_eq!(rows[1].0, tx_hash_b.to_vec());
        assert_eq!(rows[1].1.as_ref().unwrap().0, 101);
        assert_eq!(rows[1].1.as_ref().unwrap().1, 2);
        assert_eq!(rows[1].1.as_ref().unwrap().2.cycles, Some(20));
        assert!(rows[2].1.is_none());
    }

    #[test]
    fn test_get_txs_by_hash_batch_fails_on_invalid_location_payload() {
        let dir = tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let tx_hash = [0x44u8; 32];
        store
            .put_cf(store.cf_tx_hash_map(), &tx_hash, b"short")
            .unwrap();

        let err = store
            .get_txs_by_hash_batch(&[tx_hash.to_vec()])
            .unwrap_err();
        assert!(err
            .to_string()
            .contains("invalid tx_hash_map value length in get_txs_by_hash_batch"));
    }

    #[test]
    fn test_list_block_txs_before_returns_highest_below_cursor() {
        let dir = tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let block_num = 500i64;
        let mut batch = StoreBatch::new(&store);
        for i in 0..5 {
            batch.put_tx_index(
                block_num,
                i,
                &TxIndexEntry {
                    tx_hash: [0u8; 32],
                    is_cellbase: i == 0,
                    timestamp: 1_700_000_000_000,
                    inputs_count: 1,
                    outputs_count: 1,
                    fee: (i as i64) * 100,
                    tx_size: 200,
                    cycles: None,
                    semantic_tags: 0,
                },
            );
        }
        batch.commit().unwrap();

        // before_tx_idx=3 should return txs 0,1,2
        let results = store.list_block_txs_before(block_num, 3, 100).unwrap();
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].0, 0);
        assert_eq!(results[1].0, 1);
        assert_eq!(results[2].0, 2);

        // before_tx_idx=i32::MAX should return all 5
        let all = store
            .list_block_txs_before(block_num, i32::MAX, 100)
            .unwrap();
        assert_eq!(all.len(), 5);

        // limit=2 should return the HIGHEST 2 below cursor (3, 4)
        let limited = store.list_block_txs_before(block_num, i32::MAX, 2).unwrap();
        assert_eq!(limited.len(), 2);
        assert_eq!(limited[0].0, 3);
        assert_eq!(limited[1].0, 4);

        // limit=2, before_tx_idx=4 should return (2, 3) — highest 2 below 4
        let limited2 = store.list_block_txs_before(block_num, 4, 2).unwrap();
        assert_eq!(limited2.len(), 2);
        assert_eq!(limited2[0].0, 2);
        assert_eq!(limited2[1].0, 3);

        // before_tx_idx=0 should return empty
        let empty = store.list_block_txs_before(block_num, 0, 100).unwrap();
        assert!(empty.is_empty());
    }

    #[test]
    fn test_list_block_txs_after_returns_ascending() {
        let dir = tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let block_num = 600i64;
        let mut batch = StoreBatch::new(&store);
        for i in 0..5 {
            batch.put_tx_index(
                block_num,
                i,
                &TxIndexEntry {
                    tx_hash: [0u8; 32],
                    is_cellbase: i == 0,
                    timestamp: 1_700_000_000_000,
                    inputs_count: 1,
                    outputs_count: 1,
                    fee: (i as i64) * 100,
                    tx_size: 200,
                    cycles: None,
                    semantic_tags: 0,
                },
            );
        }
        batch.commit().unwrap();

        // after_tx_idx=-1 should return all from start
        let all = store.list_block_txs_after(block_num, -1, 100).unwrap();
        assert_eq!(all.len(), 5);
        assert_eq!(all[0].0, 0);
        assert_eq!(all[4].0, 4);

        // after_tx_idx=1 should return txs 2,3,4
        let results = store.list_block_txs_after(block_num, 1, 100).unwrap();
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].0, 2);
        assert_eq!(results[1].0, 3);
        assert_eq!(results[2].0, 4);

        // limit caps results
        let limited = store.list_block_txs_after(block_num, -1, 2).unwrap();
        assert_eq!(limited.len(), 2);
        assert_eq!(limited[0].0, 0);
        assert_eq!(limited[1].0, 1);

        // after last tx returns empty
        let empty = store.list_block_txs_after(block_num, 4, 100).unwrap();
        assert!(empty.is_empty());
    }

    #[test]
    fn test_get_canonical_tx_identities_by_hash_batch_reads_block_hashes() {
        let dir = tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let tx_hash = [0x55u8; 32];
        let missing_tx = [0x66u8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_tx_hash_map(&tx_hash, 200, 3);
        batch.put_tx_index(
            200,
            3,
            &TxIndexEntry {
                tx_hash,
                is_cellbase: false,
                timestamp: 1_700_000_000_000,
                inputs_count: 1,
                outputs_count: 1,
                fee: 0,
                tx_size: 100,
                cycles: None,
                semantic_tags: 0,
            },
        );
        batch.put_block_header(200, &make_header(0xAB));
        batch.commit().unwrap();

        let rows = store
            .get_canonical_tx_identities_by_hash_batch(&[tx_hash.to_vec(), missing_tx.to_vec()])
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, tx_hash.to_vec());
        assert_eq!(rows[0].1, Some((200, 3, vec![0xAB; 32])));
        assert_eq!(rows[1], (missing_tx.to_vec(), None));
    }
}
