//! Object operations: mNFT-specific ops + cross-standard collection activity queries.

use crate::keys;
use crate::store::CkbadgerStore;
use crate::types::{
    AssetAction, MnftCollectionAggregate, MnftDailyDelta, MnftTypeIndex,
    ObjectCollectionActivityEntry, ObjectEntry,
};

pub(crate) type MnftBatchEntry = (Vec<u8>, Option<ObjectEntry>);

/// One page of a collection activity feed, `(block_number, tx_index, entry)`
/// rows newest first, with what its completion read: the block headers (one
/// per distinct block) and each row's `tx_index` entry (in row order). A
/// reader that also serves a header field (the chain time) or the whole
/// transaction takes it from here instead of reading it again.
pub type CollectionActivityPage = (
    Vec<(i64, i32, ObjectCollectionActivityEntry)>,
    HashMap<i64, crate::types::CachedBlockHeader>,
    Vec<crate::types::TxIndexEntry>,
);

use crate::bytes_to_hex;
use crate::types::{
    decode_stored_collection_activity, CollectionActivityDailyBlockDeltas,
    CollectionActivityDailyCounts,
};
use std::collections::HashMap;

/// Decode a `collection_activity_daily` value, naming the row on failure.
fn decode_collection_activity_daily(
    collection_id: &[u8],
    day: u32,
    value: &[u8],
) -> anyhow::Result<CollectionActivityDailyCounts> {
    bincode::deserialize(value).map_err(|e| {
        anyhow::anyhow!(
            "invalid collection_activity_daily value: collection=0x{} day={day} value_len={}: {e}",
            bytes_to_hex(collection_id),
            value.len()
        )
    })
}

impl CkbadgerStore {
    /// A collection's `collection_activity_daily` rows, ascending by day.
    /// O(days the collection was active), no activity row read.
    pub fn list_collection_activity_daily(
        &self,
        collection_id: &[u8],
    ) -> anyhow::Result<Vec<(u32, CollectionActivityDailyCounts)>> {
        let prefix = keys::pad_id_32(collection_id);
        let mut rows = Vec::new();
        for item in self.prefix_iterator_cf(self.cf_collection_activity_daily(), &prefix) {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate collection_activity_daily: collection=0x{}: {e}",
                    bytes_to_hex(&prefix)
                )
            })?;
            let (_, day) = keys::decode_collection_activity_daily_key(&key)?;
            rows.push((day, decode_collection_activity_daily(&prefix, day, &value)?));
        }
        Ok(rows)
    }

    /// The stored rows of `days` (`(padded collection id, YYYYMMDD)`), one
    /// `multi_get`, `None` where a day has no row.
    pub fn get_collection_activity_daily_batch(
        &self,
        days: &[([u8; 32], u32)],
    ) -> anyhow::Result<Vec<Option<CollectionActivityDailyCounts>>> {
        let keys: Vec<_> = days
            .iter()
            .map(|(collection_id, day)| {
                keys::encode_collection_activity_daily_key(collection_id, *day)
            })
            .collect();
        let cf = self.cf_collection_activity_daily();
        self.multi_get_cf_sorted(keys.iter().map(|key| (cf, key.as_slice())).collect())
            .into_iter()
            .zip(days)
            .map(|(value, (collection_id, day))| {
                match value.map_err(|e| {
                    anyhow::anyhow!(
                        "collection_activity_daily read failed: collection=0x{} day={day}: {e}",
                        bytes_to_hex(collection_id)
                    )
                })? {
                    Some(bytes) => {
                        decode_collection_activity_daily(collection_id, *day, &bytes).map(Some)
                    }
                    None => Ok(None),
                }
            })
            .collect()
    }

    /// Stage a live batch's `collection_activity_daily` contributions into
    /// `batch`, block by block: each touched `(collection, day)` row is read
    /// once through the batch (its block overlay on a live batch, one
    /// `multi_get`) and written in the scope of every block that adds to it,
    /// with the value it has at the end of that block, so the block journal
    /// restores it at any block of the batch. The batch carries the
    /// collection activity rows themselves, so rows and counts commit
    /// together.
    pub fn stage_collection_activity_daily(
        &self,
        deltas: &CollectionActivityDailyBlockDeltas,
        batch: &mut crate::batch::StoreBatch,
    ) -> anyhow::Result<()> {
        let mut days: Vec<([u8; 32], u32)> = deltas
            .iter()
            .flat_map(|(_, block_deltas)| block_deltas.iter().map(|(key, _)| *key))
            .collect();
        days.sort_unstable();
        days.dedup();
        let row_keys: Vec<Vec<u8>> = days
            .iter()
            .map(|(collection_id, day)| {
                keys::encode_collection_activity_daily_key(collection_id, *day).to_vec()
            })
            .collect();
        let stored =
            batch.get_current_many(crate::store::CF_COLLECTION_ACTIVITY_DAILY, &row_keys)?;
        let mut current: HashMap<([u8; 32], u32), Option<CollectionActivityDailyCounts>> =
            HashMap::with_capacity(days.len());
        for ((collection_id, day), value) in days.into_iter().zip(stored) {
            let counts = value
                .map(|bytes| decode_collection_activity_daily(&collection_id, day, &bytes))
                .transpose()?;
            current.insert((collection_id, day), counts);
        }
        for (block, block_deltas) in deltas.iter() {
            let mut scope = batch.at(block);
            for ((collection_id, day), added) in block_deltas.iter() {
                let previous = current.get_mut(&(*collection_id, *day)).ok_or_else(|| {
                    anyhow::anyhow!(
                        "collection_activity_daily row not read before staging: collection=0x{} day={day} block={block}",
                        bytes_to_hex(collection_id)
                    )
                })?;
                let next = match previous {
                    Some(stored) => stored.checked_add(added).ok_or_else(|| {
                        anyhow::anyhow!(
                            "collection_activity_daily overflow: collection=0x{} day={day} block={block} stored={stored:?} added={added:?}",
                            bytes_to_hex(collection_id)
                        )
                    })?,
                    None => *added,
                };
                scope.put_collection_activity_daily(collection_id, *day, &next);
                *previous = Some(next);
            }
        }
        Ok(())
    }

    pub fn get_mnft(&self, id: &[u8]) -> anyhow::Result<Option<ObjectEntry>> {
        match self.get_cf(self.cf_mnft_data(), id)? {
            Some(value) => Ok(Some(bincode::deserialize(&value)?)),
            None => Ok(None),
        }
    }

    /// Batch-fetch multiple object entries by ID in a single RocksDB multi_get.
    pub fn get_mnfts_batch(&self, ids: &[Vec<u8>]) -> anyhow::Result<Vec<MnftBatchEntry>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let cf = self.cf_mnft_data();
        let cf_keys: Vec<(&rocksdb::ColumnFamily, &[u8])> =
            ids.iter().map(|id| (cf, id.as_slice())).collect();
        let values = self.multi_get_cf(cf_keys);
        let mut result = Vec::with_capacity(ids.len());
        for (id, value_result) in ids.iter().zip(values) {
            let entry = match value_result {
                Ok(Some(value)) => {
                    Some(bincode::deserialize::<ObjectEntry>(&value).map_err(|e| {
                        anyhow::anyhow!(
                            "failed to deserialize object entry in get_objects_batch: object_id=0x{}, error={}",
                            bytes_to_hex(id),
                            e
                        )
                    })?)
                }
                Ok(None) => None,
                Err(e) => {
                    return Err(anyhow::anyhow!(
                        "rocksdb multi_get failed in get_objects_batch: object_id=0x{}, error={}",
                        bytes_to_hex(id),
                        e
                    ));
                }
            };
            result.push((id.clone(), entry));
        }
        Ok(result)
    }

    /// List all objects.
    pub fn list_mnfts(&self, limit: usize) -> anyhow::Result<Vec<(Vec<u8>, ObjectEntry)>> {
        let iter = self.iterator_cf(self.cf_mnft_data(), rocksdb::IteratorMode::Start);
        let mut results = Vec::new();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!("failed to iterate object_data in list_objects: {}", e)
            })?;
            let entry: ObjectEntry = bincode::deserialize(&value).map_err(|e| {
                anyhow::anyhow!(
                    "failed to deserialize object entry in list_objects: object_id=0x{}, error={}",
                    bytes_to_hex(&key),
                    e
                )
            })?;
            results.push((key.to_vec(), entry));
            if results.len() >= limit {
                break;
            }
        }
        Ok(results)
    }

    /// Get pre-aggregated data for an object collection.
    pub fn get_mnft_collection_aggregate(
        &self,
        collection_id: &[u8],
    ) -> anyhow::Result<Option<MnftCollectionAggregate>> {
        match self.get_cf(self.cf_mnft_collection_agg(), collection_id)? {
            Some(value) => Ok(Some(bincode::deserialize(&value)?)),
            None => Ok(None),
        }
    }

    /// List all object collection aggregates. Scans the small `object_collection_agg` CF.
    pub fn list_mnft_collection_aggregates(
        &self,
    ) -> anyhow::Result<Vec<(Vec<u8>, MnftCollectionAggregate)>> {
        let iter = self.iterator_cf(self.cf_mnft_collection_agg(), rocksdb::IteratorMode::Start);
        let mut results = Vec::new();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate object_collection_agg in list_object_collection_aggregates: {}",
                    e
                )
            })?;
            let agg: MnftCollectionAggregate = bincode::deserialize(&value).map_err(|e| {
                anyhow::anyhow!(
                    "failed to deserialize object collection aggregate in list_object_collection_aggregates: collection_id=0x{}, error={}",
                    bytes_to_hex(&key),
                    e
                )
            })?;
            results.push((key.to_vec(), agg));
        }
        Ok(results)
    }

    /// Get the live object count for a specific owner in a collection.
    pub fn get_mnft_collection_owner_count(
        &self,
        collection_id: &[u8],
        lock_hash: &[u8],
    ) -> anyhow::Result<i64> {
        if collection_id.is_empty() || collection_id.len() > 32 {
            anyhow::bail!(
                "invalid collection_id length in get_object_collection_owner_count: expected 1..=32, got {}",
                collection_id.len()
            );
        }
        if lock_hash.len() != 32 {
            anyhow::bail!(
                "invalid lock_hash length in get_object_collection_owner_count: expected 32, got {}",
                lock_hash.len()
            );
        }

        let key = keys::encode_object_collection_owner_key(collection_id, lock_hash);
        match self.get_cf(self.cf_stats_mnft(), &key)? {
            Some(value) if value.len() == 8 => {
                Ok(i64::from_le_bytes(value[..8].try_into().unwrap()))
            }
            _ => Ok(0),
        }
    }

    /// List all owners and live object counts for a collection.
    pub fn list_mnft_collection_owner_counts(
        &self,
        collection_id: &[u8],
    ) -> anyhow::Result<Vec<(Vec<u8>, i64)>> {
        if collection_id.is_empty() || collection_id.len() > 32 {
            anyhow::bail!(
                "invalid collection_id length in list_object_collection_owner_counts: expected 1..=32, got {}",
                collection_id.len()
            );
        }

        let prefix = keys::encode_object_collection_owner_prefix(collection_id);
        let iter = self.prefix_iterator_cf(self.cf_stats_mnft(), &prefix);
        let mut results = Vec::new();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate stats_mnft in list_object_collection_owner_counts: {}",
                    e
                )
            })?;
            if !key.starts_with(&prefix) {
                break;
            }
            if key.len() != keys::OBJECT_COLLECTION_OWNER_KEY_SIZE {
                anyhow::bail!(
                    "invalid object collection owner key length: expected {}, got {}",
                    keys::OBJECT_COLLECTION_OWNER_KEY_SIZE,
                    key.len()
                );
            }
            if value.len() != 8 {
                anyhow::bail!(
                    "invalid object collection owner value length: expected 8, got {}",
                    value.len()
                );
            }

            let count = i64::from_le_bytes(value[..8].try_into().unwrap());
            if count <= 0 {
                continue;
            }
            results.push((key[33..65].to_vec(), count));
        }

        Ok(results)
    }

    pub fn get_mnft_type_index(
        &self,
        type_script_hash: &[u8],
    ) -> anyhow::Result<Option<MnftTypeIndex>> {
        let key = keys::encode_object_type_index_key(type_script_hash);
        match self.get_cf(self.cf_stats_mnft(), &key)? {
            Some(value) => Ok(Some(bincode::deserialize(&value)?)),
            None => Ok(None),
        }
    }

    pub fn put_mnft_type_index_direct(
        &self,
        type_script_hash: &[u8],
        index: &MnftTypeIndex,
    ) -> anyhow::Result<()> {
        let key = keys::encode_object_type_index_key(type_script_hash);
        let value = bincode::serialize(index)?;
        self.put_cf(self.cf_stats_mnft(), &key, &value)
    }

    pub fn get_mnft_daily_delta(
        &self,
        collection_id: &[u8],
        date_yyyymmdd: u32,
    ) -> anyhow::Result<Option<MnftDailyDelta>> {
        let key = keys::encode_object_daily_key(collection_id, date_yyyymmdd);
        match self.get_cf(self.cf_stats_mnft(), &key)? {
            Some(value) => Ok(Some(bincode::deserialize(&value)?)),
            None => Ok(None),
        }
    }

    pub fn put_mnft_daily_delta(
        &self,
        collection_id: &[u8],
        date_yyyymmdd: u32,
        delta: &MnftDailyDelta,
    ) -> anyhow::Result<()> {
        let key = keys::encode_object_daily_key(collection_id, date_yyyymmdd);
        let value = bincode::serialize(delta)?;
        self.put_cf(self.cf_stats_mnft(), &key, &value)
    }

    pub fn list_mnft_daily_deltas(
        &self,
        collection_id: &[u8],
    ) -> anyhow::Result<Vec<(u32, MnftDailyDelta)>> {
        self.list_mnft_daily_deltas_in_range(collection_id, None, None)
    }

    pub fn list_mnft_daily_deltas_in_range(
        &self,
        collection_id: &[u8],
        from_date_yyyymmdd: Option<u32>,
        to_date_yyyymmdd: Option<u32>,
    ) -> anyhow::Result<Vec<(u32, MnftDailyDelta)>> {
        let prefix = keys::encode_object_daily_prefix(collection_id);
        let start_key =
            keys::encode_object_daily_key(collection_id, from_date_yyyymmdd.unwrap_or(u32::MIN));
        let iter = self.iterator_cf(
            self.cf_stats_mnft(),
            rocksdb::IteratorMode::From(&start_key, rocksdb::Direction::Forward),
        );
        let mut results = Vec::new();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate stats_mnft in list_object_daily_deltas_in_range: {}",
                    e
                )
            })?;
            if !key.starts_with(&prefix) {
                break;
            }
            if key.len() != keys::OBJECT_DAILY_KEY_SIZE {
                continue;
            }
            let (_, date) = keys::decode_object_daily_key(&key);
            if let Some(to_date) = to_date_yyyymmdd {
                if date > to_date {
                    break;
                }
            }
            let delta: MnftDailyDelta = bincode::deserialize(&value).map_err(|e| {
                anyhow::anyhow!(
                    "failed to deserialize object daily delta in list_object_daily_deltas_in_range: collection_id=0x{}, date={}, error={}",
                    bytes_to_hex(collection_id),
                    date,
                    e
                )
            })?;
            results.push((date, delta));
        }

        Ok(results)
    }

    /// List object IDs in a collection via the `object_by_collection` secondary index.
    ///
    /// Pagination is keyset-based by `object_id` lexicographic order.
    /// - `cursor = None` starts from the beginning.
    /// - `cursor = Some(id)` starts AFTER that id.
    pub fn list_mnft_ids_by_collection(
        &self,
        collection_id: &[u8],
        cursor: Option<&[u8]>,
        limit: usize,
    ) -> anyhow::Result<Vec<Vec<u8>>> {
        if limit == 0 {
            return Ok(Vec::new());
        }

        let prefix = keys::encode_object_by_collection_prefix(collection_id);
        let start_object_id = cursor.unwrap_or(&[]);
        let start_key = keys::encode_object_by_collection_key(collection_id, start_object_id);

        let iter = self.iterator_cf(
            self.cf_mnft_by_collection(),
            rocksdb::IteratorMode::From(&start_key, rocksdb::Direction::Forward),
        );
        let mut results = Vec::new();

        for item in iter {
            let (key, _) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate object_by_collection in list_object_ids_by_collection: {}",
                    e
                )
            })?;
            if !key.starts_with(&prefix) {
                break;
            }

            if cursor.is_some() && key.as_ref() == start_key.as_slice() {
                continue;
            }

            let Some((_, object_id)) = keys::decode_object_by_collection_key(&key) else {
                anyhow::bail!("invalid object_by_collection key length: {}", key.len());
            };
            if object_id.is_empty() {
                anyhow::bail!("invalid empty object_id in object_by_collection key");
            }

            results.push(object_id);
            if results.len() >= limit {
                break;
            }
        }

        Ok(results)
    }

    /// List pre-computed activities for an object collection, newest first:
    /// `(block_number, tx_index, entry)`. See [`Self::list_collection_activities`].
    pub fn list_object_collection_activities(
        &self,
        collection_id: &[u8],
        limit: usize,
        cursor: Option<(i64, i32)>,
        action_filter: Option<&str>,
    ) -> anyhow::Result<Vec<(i64, i32, ObjectCollectionActivityEntry)>> {
        Ok(self
            .list_object_collection_activity_page(collection_id, limit, cursor, action_filter)?
            .0)
    }

    /// [`Self::list_object_collection_activities`] with the block headers the
    /// page's completion read.
    pub fn list_object_collection_activity_page(
        &self,
        collection_id: &[u8],
        limit: usize,
        cursor: Option<(i64, i32)>,
        action_filter: Option<&str>,
    ) -> anyhow::Result<CollectionActivityPage> {
        self.list_collection_activities(
            crate::store::CF_OBJECT_COLLECTION_ACTIVITIES,
            collection_id,
            limit,
            cursor,
            action_filter,
        )
    }

    /// One page of a collection activity feed (`cf` is
    /// `object_collection_activities` or `identity_collection_activities`),
    /// newest first, strictly older than `cursor`, only the rows whose actions
    /// contain `action_filter` when given. A prefix scan collects the page's
    /// positions and actions; the page is then completed by one helper — the
    /// tx hash and timestamp from `tx_index`, the block hash from
    /// `block_headers`, one `multi_get` each. A key of another width or a
    /// value that is not a list of actions is an error (re-sync required).
    pub(crate) fn list_collection_activities(
        &self,
        cf: &'static str,
        collection_id: &[u8],
        limit: usize,
        cursor: Option<(i64, i32)>,
        action_filter: Option<&str>,
    ) -> anyhow::Result<CollectionActivityPage> {
        if limit == 0 {
            return Ok((Vec::new(), HashMap::new(), Vec::new()));
        }
        let action_filter = match action_filter {
            Some(s) => Some(match s {
                "mint" => AssetAction::Mint,
                "transfer" => AssetAction::Transfer,
                "burn" => AssetAction::Burn,
                "recycle" => AssetAction::Recycle,
                "renew" => AssetAction::Renew,
                "update" => AssetAction::Update,
                other => anyhow::bail!("unsupported action filter in {cf}: {:?}", other),
            }),
            None => None,
        };

        let prefix = keys::encode_object_collection_activity_prefix(collection_id);
        let start_key = match cursor {
            Some((cursor_block, cursor_tx_idx)) => {
                keys::encode_object_collection_activity_seek_after_key(
                    collection_id,
                    cursor_block,
                    cursor_tx_idx,
                )
            }
            None => prefix.to_vec(),
        };
        let iter = self.iterator_cf(
            self.cf(cf),
            rocksdb::IteratorMode::From(&start_key, rocksdb::Direction::Forward),
        );

        let mut rows = Vec::new();
        for item in iter {
            let (key, value) =
                item.map_err(|e| anyhow::anyhow!("failed to iterate {cf}: {}", e))?;
            if !key.starts_with(&prefix) {
                break;
            }
            let (_, block_num, tx_idx) = keys::decode_object_collection_activity_key(&key)?;
            let actions = decode_stored_collection_activity(&value).map_err(|e| {
                anyhow::anyhow!(
                    "{cf} row of collection 0x{} at block={block_num}, tx_idx={tx_idx}: {e:#}",
                    bytes_to_hex(&prefix)
                )
            })?;
            if let Some(filter) = &action_filter {
                if !actions
                    .iter()
                    .any(|a| std::mem::discriminant(a) == std::mem::discriminant(filter))
                {
                    continue;
                }
            }
            rows.push((block_num, tx_idx, actions));
            if rows.len() >= limit {
                break;
            }
        }
        self.complete_collection_activities(cf, rows)
    }

    /// Stored collection activity rows completed into entries: the tx hash and
    /// timestamp from `tx_index` at each position, the block hash from
    /// `block_headers` — one `multi_get` each for the whole slice. The headers
    /// and the entries read come back with the rows.
    fn complete_collection_activities(
        &self,
        row_kind: &str,
        rows: Vec<(i64, i32, Vec<AssetAction>)>,
    ) -> anyhow::Result<CollectionActivityPage> {
        let positions: Vec<(i64, i32)> = rows.iter().map(|(b, t, _)| (*b, *t)).collect();
        let entries = self.tx_index_entries_at(row_kind, &positions)?;
        let mut blocks: Vec<i64> = positions.iter().map(|(block, _)| *block).collect();
        blocks.sort_unstable();
        blocks.dedup();
        let headers = self.get_block_headers_batch(&blocks)?;
        let rows = rows
            .into_iter()
            .zip(&entries)
            .map(|((block, tx_idx, actions), entry)| {
                let header = headers.get(&block).ok_or_else(|| {
                    anyhow::anyhow!(
                        "{row_kind} row at block={block}, tx_idx={tx_idx} has no block header"
                    )
                })?;
                Ok((
                    block,
                    tx_idx,
                    ObjectCollectionActivityEntry::from_stored(actions, entry, header.hash.clone()),
                ))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok((rows, headers, entries))
    }

    /// Count total activities for a collection (prefix scan, no deserialization).
    pub fn count_object_collection_activities(&self, collection_id: &[u8]) -> anyhow::Result<i64> {
        let prefix = keys::encode_object_collection_activity_prefix(collection_id);
        let iter = self.iterator_cf(
            self.cf_object_collection_activities(),
            rocksdb::IteratorMode::From(&prefix, rocksdb::Direction::Forward),
        );

        let mut count: i64 = 0;
        for item in iter {
            let (key, _) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate object_collection_activities in count_object_collection_activities: {}",
                    e
                )
            })?;
            if !key.starts_with(&prefix) {
                break;
            }
            count += 1;
        }
        Ok(count)
    }
}

/// Test fixtures: what a collection activity row's position resolves to.
#[cfg(test)]
pub(crate) mod test_support {
    use crate::batch::StoreBatch;
    use crate::types::{CachedBlockHeader, ObjectCollectionActivityEntry, TxIndexEntry};

    /// The `tx_index` entry (tx hash, timestamp) and the block header (block
    /// hash) the row of `entry` at `(block, tx_idx)` is completed from.
    pub(crate) fn index_collection_activity(
        batch: &mut StoreBatch,
        block: i64,
        tx_idx: i32,
        entry: &ObjectCollectionActivityEntry,
    ) {
        batch.put_tx_index(
            block,
            tx_idx,
            &TxIndexEntry {
                tx_hash: entry.tx_hash.as_slice().try_into().unwrap(),
                is_cellbase: false,
                timestamp: entry.timestamp_ms,
                inputs_count: 1,
                outputs_count: 1,
                fee: 0,
                tx_size: 0,
                cycles: None,
                semantic_tags: 0,
            },
        );
        batch.put_block_header(
            block,
            &CachedBlockHeader {
                hash: entry.block_hash.clone(),
                timestamp: entry.timestamp_ms,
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
                chain_time_ms: entry.timestamp_ms,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::StoreBatch;
    use crate::types::{
        CollectionActivityDailyDeltas, MnftDailyDelta, MnftTypeIndex, ObjectStandard,
    };
    use tempfile::TempDir;

    fn test_store() -> (TempDir, CkbadgerStore) {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        (dir, store)
    }

    fn test_domain_store() -> (TempDir, CkbadgerStore) {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        (dir, store)
    }

    /// The one rule: a row adds 1 to each of minted / transferred / burned
    /// it carries (`AssetAction::collection_change`: a Recycle is burned);
    /// Renew / Update add nothing and an all-zero row adds no day. Days fold
    /// per padded collection id and seal in day order.
    #[test]
    fn test_collection_activity_daily_rule_folds_rows_per_padded_collection_and_day() {
        use crate::types::{AssetAction::*, CollectionActivityDailyCounts};
        assert_eq!(
            CollectionActivityDailyCounts::of_actions(&[Mint, Burn, Update]),
            CollectionActivityDailyCounts {
                mint_transactions: 1,
                transfer_transactions: 0,
                burn_transactions: 1,
            }
        );
        // Re-written by lane "the `.bit` collection row says what its items'
        // cells did" (layout 14): this row counted nothing; its Recycle is a
        // burn, as the collection's feed calls it.
        assert_eq!(
            CollectionActivityDailyCounts::of_actions(&[Renew, Recycle, Update]),
            CollectionActivityDailyCounts {
                mint_transactions: 0,
                transfer_transactions: 0,
                burn_transactions: 1,
            }
        );
        assert!(CollectionActivityDailyCounts::of_actions(&[Renew, Update]).is_zero());

        let class_id = [0x3cu8; 24];
        let mut deltas = CollectionActivityDailyDeltas::new();
        deltas.add_row(&class_id, 20261006, &[Mint]).unwrap();
        deltas
            .add_row(&class_id, 20261006, &[Mint, Transfer])
            .unwrap();
        deltas.add_row(&class_id, 20261007, &[Update]).unwrap();
        deltas.add_row(&class_id, 20261013, &[Burn]).unwrap();
        let mut other = CollectionActivityDailyDeltas::new();
        other
            .add_row(&keys::pad_id_32(&class_id), 20261013, &[Burn])
            .unwrap();
        deltas.merge(&other).unwrap();
        assert_eq!(deltas.len(), 2, "the update-only day has no key");
        let sealed = deltas.split_before(20261013);
        assert_eq!(
            sealed,
            vec![(
                (keys::pad_id_32(&class_id), 20261006),
                CollectionActivityDailyCounts {
                    mint_transactions: 2,
                    transfer_transactions: 1,
                    burn_transactions: 0,
                }
            )]
        );
        assert_eq!(
            deltas.iter().collect::<Vec<_>>(),
            vec![(
                &(keys::pad_id_32(&class_id), 20261013),
                &CollectionActivityDailyCounts {
                    mint_transactions: 0,
                    transfer_transactions: 0,
                    burn_transactions: 2,
                }
            )]
        );
    }

    /// A day key is the padded collection id then the day, big-endian, so a
    /// collection's days list ascending under its prefix; the UTC+8 day of a
    /// chain time is the one `stats_day` gives.
    #[test]
    fn test_collection_activity_daily_keys_sort_by_collection_then_day() {
        let a = keys::encode_collection_activity_daily_key(&[0x01; 20], 20261231);
        let b = keys::encode_collection_activity_daily_key(&[0x01; 20], 20270101);
        let c = keys::encode_collection_activity_daily_key(&[0x02; 32], 20200101);
        assert!(a < b && b < c);
        assert_eq!(
            keys::decode_collection_activity_daily_key(&b).unwrap(),
            (keys::pad_id_32(&[0x01; 20]), 20270101)
        );
        assert!(keys::decode_collection_activity_daily_key(&b[..35]).is_err());
        // 2026-10-18T16:00:00Z is 2026-10-19 00:00 at UTC+8.
        assert_eq!(
            keys::stats_day_yyyymmdd(1_792_339_199_999).unwrap(),
            20261018
        );
        assert_eq!(
            keys::stats_day_yyyymmdd(1_792_339_200_000).unwrap(),
            20261019
        );
    }

    /// The live writer's staging adds a batch's contributions to the
    /// committed day rows (one read per touched day, two blocks of one batch
    /// adding to the same day thread through it) and the reader lists a
    /// collection's days ascending, other collections excluded.
    #[test]
    fn test_stage_collection_activity_daily_adds_to_committed_rows() {
        use crate::types::{AssetAction::*, CollectionActivityDailyCounts};
        let (_dir, store) = test_domain_store();
        let collection = [0x5au8; 32];
        for batch_rows in [
            vec![(10, 20261006, vec![Mint]), (11, 20261013, vec![Transfer])],
            vec![(12, 20261006, vec![Mint, Burn]), (13, 20261006, vec![Burn])],
        ] {
            let mut deltas = CollectionActivityDailyBlockDeltas::new();
            for (block, day, actions) in &batch_rows {
                deltas.add_row(*block, &collection, *day, actions).unwrap();
            }
            deltas.add_row(12, &[0x5b; 32], 20261006, &[Mint]).unwrap();
            let mut batch = StoreBatch::new(&store);
            store
                .stage_collection_activity_daily(&deltas, &mut batch)
                .unwrap();
            batch.commit().unwrap();
        }
        let counts = |mint, transfer, burn| CollectionActivityDailyCounts {
            mint_transactions: mint,
            transfer_transactions: transfer,
            burn_transactions: burn,
        };
        assert_eq!(
            store.list_collection_activity_daily(&collection).unwrap(),
            vec![(20261006, counts(2, 0, 2)), (20261013, counts(0, 1, 0))]
        );
        assert_eq!(
            store.list_collection_activity_daily(&[0x5b; 32]).unwrap(),
            vec![(20261006, counts(2, 0, 0))]
        );
    }

    /// On a live (journaled) batch every block that adds to a day writes the
    /// row in its own scope, so the journal holds the row's value at the end
    /// of the previous block for each of them.
    #[test]
    fn test_stage_collection_activity_daily_journals_each_block() {
        use crate::types::{AssetAction::*, CollectionActivityDailyCounts};
        let (_dir, store) = test_domain_store();
        let collection = [0x5au8; 32];
        let committed = CollectionActivityDailyCounts {
            mint_transactions: 4,
            transfer_transactions: 0,
            burn_transactions: 0,
        };
        let mut seed = StoreBatch::new(&store);
        seed.put_collection_activity_daily(&collection, 20261006, &committed);
        seed.commit().unwrap();

        let mut deltas = CollectionActivityDailyBlockDeltas::new();
        deltas.add_row(20, &collection, 20261006, &[Mint]).unwrap();
        deltas.add_row(21, &collection, 20261006, &[Burn]).unwrap();
        let overlay = crate::block_overlay::SharedBlockOverlay::new(&store).unwrap();
        let mut batch = StoreBatch::journaled(&store, &overlay, 0);
        store
            .stage_collection_activity_daily(&deltas, &mut batch)
            .unwrap();
        let mut counters = std::collections::HashMap::new();
        batch
            .stage_journal(&mut |block| crate::block_overlay::journal_seq(&mut counters, block))
            .unwrap();
        batch.commit().unwrap();

        let key = keys::encode_collection_activity_daily_key(&collection, 20261006).to_vec();
        let journal: Vec<(i64, Option<Vec<u8>>)> = store
            .iterator_cf(
                store.cf_reorg_undo_log_by_block(),
                rocksdb::IteratorMode::Start,
            )
            .map(|row| {
                let (row_key, value) = row.unwrap();
                let (block, _) = keys::decode_reorg_undo_log_key(&row_key);
                let entry = crate::block_overlay::decode_journal_value(&value).unwrap();
                assert_eq!(entry.key, key.as_slice());
                (block, entry.previous.map(<[u8]>::to_vec))
            })
            .collect();
        let after_20 = CollectionActivityDailyCounts {
            mint_transactions: 5,
            ..committed
        };
        assert_eq!(
            journal,
            vec![
                (20, Some(bincode::serialize(&committed).unwrap())),
                (21, Some(bincode::serialize(&after_20).unwrap())),
            ]
        );
        assert_eq!(
            store.list_collection_activity_daily(&collection).unwrap(),
            vec![(
                20261006,
                CollectionActivityDailyCounts {
                    burn_transactions: 1,
                    ..after_20
                }
            )]
        );
    }

    #[test]
    fn test_get_object_collection_aggregate_missing() {
        let (_dir, store) = test_store();
        let id = [0x01u8; 32];
        assert!(store.get_mnft_collection_aggregate(&id).unwrap().is_none());
    }

    #[test]
    fn test_put_and_get_mnft_collection_aggregate() {
        let (_dir, store) = test_store();
        let id = [0x01u8; 32];
        let agg = MnftCollectionAggregate {
            name: Some("Test mNFT Class".to_string()),
            standard: ObjectStandard::MnftClass,
            total_count: 50,
            live_count: 42,
            holders_count: 11,
            activities_count: 37,
            ..Default::default()
        };

        let mut batch = StoreBatch::new(&store);
        batch.put_mnft_collection_aggregate(&id, &agg);
        batch.commit().unwrap();

        let result = store.get_mnft_collection_aggregate(&id).unwrap().unwrap();
        assert_eq!(result.name.as_deref(), Some("Test mNFT Class"));
        assert_eq!(result.standard, ObjectStandard::MnftClass);
        assert_eq!(result.total_count, 50);
        assert_eq!(result.live_count, 42);
        assert_eq!(result.holders_count, 11);
        assert_eq!(result.activities_count, 37);
    }

    #[test]
    fn test_list_mnft_collection_aggregates() {
        let (_dir, store) = test_store();
        let id_a = [0x01u8; 32];
        let id_b = [0x02u8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_mnft_collection_aggregate(
            &id_a,
            &MnftCollectionAggregate {
                name: Some("Class A".to_string()),
                standard: ObjectStandard::MnftClass,
                total_count: 10,
                live_count: 8,
                holders_count: 3,
                activities_count: 15,
                ..Default::default()
            },
        );
        batch.put_mnft_collection_aggregate(
            &id_b,
            &MnftCollectionAggregate {
                name: Some("Spore Cluster".to_string()),
                standard: ObjectStandard::SporeCluster,
                total_count: 100,
                live_count: 90,
                holders_count: 50,
                activities_count: 800,
                ..Default::default()
            },
        );
        batch.commit().unwrap();

        let results = store.list_mnft_collection_aggregates().unwrap();
        assert_eq!(results.len(), 2);
    }

    #[test]
    fn test_object_collection_aggregate_default() {
        let agg = MnftCollectionAggregate::default();
        assert!(agg.name.is_none());
        assert_eq!(agg.standard, ObjectStandard::Spore);
        assert_eq!(agg.total_count, 0);
        assert_eq!(agg.live_count, 0);
        assert_eq!(agg.holders_count, 0);
        assert_eq!(agg.activities_count, 0);
    }

    #[test]
    fn test_object_collection_owner_count_roundtrip() {
        let (_dir, store) = test_store();
        let collection_id = [0x31u8; 32];
        let owner_a = [0x41u8; 32];
        let owner_b = [0x42u8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_mnft_collection_owner_count(&collection_id, &owner_a, 2);
        batch.put_mnft_collection_owner_count(&collection_id, &owner_b, 1);
        batch.commit().unwrap();

        let count_a = store
            .get_mnft_collection_owner_count(&collection_id, &owner_a)
            .unwrap();
        let count_b = store
            .get_mnft_collection_owner_count(&collection_id, &owner_b)
            .unwrap();
        assert_eq!(count_a, 2);
        assert_eq!(count_b, 1);

        let mut rows = store
            .list_mnft_collection_owner_counts(&collection_id)
            .unwrap();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], (owner_a.to_vec(), 2));
        assert_eq!(rows[1], (owner_b.to_vec(), 1));
    }

    #[test]
    fn test_object_collection_owner_count_length_validation() {
        let (_dir, store) = test_store();
        let err = store
            .get_mnft_collection_owner_count(&[0x11; 33], &[0x22; 32])
            .unwrap_err();
        assert!(err
            .to_string()
            .contains("invalid collection_id length in get_object_collection_owner_count"));

        let err = store.list_mnft_collection_owner_counts(&[]).unwrap_err();
        assert!(err
            .to_string()
            .contains("invalid collection_id length in list_object_collection_owner_counts"));
    }

    #[test]
    fn test_list_objects_fails_on_invalid_payload() {
        let (_dir, store) = test_store();
        store
            .put_cf(store.cf_mnft_data(), &[0x11; 32], b"invalid-object-payload")
            .unwrap();

        let err = store.list_mnfts(10).unwrap_err();
        assert!(err
            .to_string()
            .contains("failed to deserialize object entry in list_objects"));
    }

    #[test]
    fn test_get_objects_batch_reads_multiple_entries() {
        let (_dir, store) = test_store();
        let object_a = [0x11u8; 32];
        let object_b = [0x22u8; 32];

        let make_entry = |owner: &[u8]| ObjectEntry {
            unread: None,
            standard: ObjectStandard::MnftToken,
            collection_id: Some(vec![0x01; 32]),
            token_id: None,
            owner_lock_hash: Some(owner.to_vec()),
            name: None,
            description: None,
            is_live: true,
            created_at_block: 1,
            created_at_tx: vec![],
            extra: crate::types::ObjectExtra::MnftToken {
                token_index: 0,
                characteristic: vec![],
                configure: 0,
                state: 0,
            },
        };

        let mut batch = StoreBatch::new(&store);
        batch.put_mnft(&object_a, &make_entry(&[0xA1; 32]));
        batch.put_mnft(&object_b, &make_entry(&[0xA2; 32]));
        batch.commit().unwrap();

        let fetched = store
            .get_mnfts_batch(&[object_a.to_vec(), object_b.to_vec(), vec![0x33; 32]])
            .unwrap();
        assert_eq!(fetched.len(), 3);
        assert_eq!(fetched[0].0, object_a.to_vec());
        assert_eq!(fetched[1].0, object_b.to_vec());
        assert_eq!(
            fetched[0]
                .1
                .as_ref()
                .unwrap()
                .owner_lock_hash
                .as_ref()
                .unwrap(),
            &[0xA1; 32]
        );
        assert_eq!(
            fetched[1]
                .1
                .as_ref()
                .unwrap()
                .owner_lock_hash
                .as_ref()
                .unwrap(),
            &[0xA2; 32]
        );
        assert!(fetched[2].1.is_none());
    }

    #[test]
    fn test_get_objects_batch_fails_on_invalid_payload() {
        let (_dir, store) = test_store();
        let object_id = [0x44u8; 32];
        store
            .put_cf(store.cf_mnft_data(), &object_id, b"invalid-object-payload")
            .unwrap();

        let err = store.get_mnfts_batch(&[object_id.to_vec()]).unwrap_err();
        assert!(err
            .to_string()
            .contains("failed to deserialize object entry in get_objects_batch"));
    }

    #[test]
    fn test_list_object_collection_aggregates_fails_on_invalid_payload() {
        let (_dir, store) = test_store();
        store
            .put_cf(
                store.cf_mnft_collection_agg(),
                &[0x22; 32],
                b"invalid-object-collection-agg",
            )
            .unwrap();

        let err = store.list_mnft_collection_aggregates().unwrap_err();
        assert!(err.to_string().contains(
            "failed to deserialize object collection aggregate in list_object_collection_aggregates"
        ));
    }

    #[test]
    fn test_object_type_index_and_object_daily_delta_roundtrip() {
        let (_dir, store) = test_store();
        let type_script_hash = [0x66u8; 32];
        let collection_id = [0x77u8; 24];

        store
            .put_mnft_type_index_direct(
                &type_script_hash,
                &MnftTypeIndex {
                    collection_id: collection_id.to_vec(),
                },
            )
            .unwrap();
        let loaded_index = store
            .get_mnft_type_index(&type_script_hash)
            .unwrap()
            .unwrap();
        assert_eq!(loaded_index.collection_id, collection_id.to_vec());

        store
            .put_mnft_daily_delta(
                &collection_id,
                20260219,
                &MnftDailyDelta {
                    owned_capacity_delta: 500,
                    owned_knowledge_delta: 320,
                },
            )
            .unwrap();
        let loaded_daily = store
            .get_mnft_daily_delta(&collection_id, 20260219)
            .unwrap()
            .unwrap();
        assert_eq!(loaded_daily.owned_capacity_delta, 500);
        assert_eq!(loaded_daily.owned_knowledge_delta, 320);

        let list = store.list_mnft_daily_deltas(&collection_id).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].0, 20260219);

        let ranged = store
            .list_mnft_daily_deltas_in_range(&collection_id, Some(20260219), Some(20260219))
            .unwrap();
        assert_eq!(ranged.len(), 1);
        assert_eq!(ranged[0].0, 20260219);
    }

    #[test]
    fn test_list_object_daily_deltas_fails_on_invalid_payload() {
        let (_dir, store) = test_store();
        let collection_id = [0x77u8; 24];
        let key = keys::encode_object_daily_key(&collection_id, 20260219);
        store
            .put_cf(store.cf_stats_mnft(), &key, b"invalid-object-daily")
            .unwrap();

        let err = store.list_mnft_daily_deltas(&collection_id).unwrap_err();
        assert!(err.to_string().contains(
            "failed to deserialize object daily delta in list_object_daily_deltas_in_range"
        ));
    }

    #[test]
    fn test_list_object_ids_by_collection_pagination() {
        let (_dir, store) = test_store();
        let collection_id = [0x88u8; 24];
        let object_a = [0x01u8; 20];
        let object_b = [0x02u8; 20];
        let object_c = [0x03u8; 20];

        let mut batch = StoreBatch::new(&store);
        batch.put_mnft_by_collection(&collection_id, &object_b);
        batch.put_mnft_by_collection(&collection_id, &object_c);
        batch.put_mnft_by_collection(&collection_id, &object_a);
        batch.commit().unwrap();

        let first = store
            .list_mnft_ids_by_collection(&collection_id, None, 2)
            .unwrap();
        assert_eq!(first.len(), 2);
        assert_eq!(first[0], object_a.to_vec());
        assert_eq!(first[1], object_b.to_vec());

        let second = store
            .list_mnft_ids_by_collection(&collection_id, Some(&first[1]), 2)
            .unwrap();
        assert_eq!(second, vec![object_c.to_vec()]);
    }

    // ---- Object collection activities ----

    use crate::types::{AssetAction, ObjectCollectionActivityEntry};

    fn make_activity(
        tx_hash: &[u8],
        ts_ms: i64,
        actions: Vec<AssetAction>,
    ) -> ObjectCollectionActivityEntry {
        ObjectCollectionActivityEntry {
            tx_hash: tx_hash.to_vec(),
            block_hash: vec![0x71; 32],
            timestamp_ms: ts_ms,
            actions,
        }
    }

    #[test]
    fn test_list_object_collection_activities_empty() {
        let (_dir, store) = test_domain_store();
        let cid = [0x01u8; 32];
        let results = store
            .list_object_collection_activities(&cid, 10, None, None)
            .unwrap();
        assert!(results.is_empty());
    }

    #[test]
    fn test_list_object_collection_activities_basic_pagination() {
        let (_dir, store) = test_domain_store();
        let cid = [0x01u8; 32];

        let mut batch = StoreBatch::new(&store);
        // Insert 5 activities at different blocks (newest first due to descending key)
        for block in 100..105 {
            let tx_hash = [block as u8; 32];
            batch.put_object_collection_activity(
                &cid,
                block,
                0,
                &make_activity(&tx_hash, block * 1000, vec![AssetAction::Mint]),
            );
            test_support::index_collection_activity(
                &mut batch,
                block,
                0,
                &make_activity(&tx_hash, block * 1000, vec![AssetAction::Mint]),
            );
        }
        batch.commit().unwrap();

        // Request limit=3
        let page1 = store
            .list_object_collection_activities(&cid, 3, None, None)
            .unwrap();
        assert_eq!(page1.len(), 3);
        // Should be newest first: 104, 103, 102
        assert_eq!(page1[0].0, 104);
        assert_eq!(page1[1].0, 103);
        assert_eq!(page1[2].0, 102);

        // Page 2 using cursor
        let cursor = (page1[2].0, page1[2].1);
        let page2 = store
            .list_object_collection_activities(&cid, 3, Some(cursor), None)
            .unwrap();
        assert_eq!(page2.len(), 2);
        assert_eq!(page2[0].0, 101);
        assert_eq!(page2[1].0, 100);
    }

    #[test]
    fn test_list_object_collection_activities_action_filter() {
        let (_dir, store) = test_domain_store();
        let cid = [0x02u8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_object_collection_activity(
            &cid,
            100,
            0,
            &make_activity(&[1u8; 32], 100000, vec![AssetAction::Mint]),
        );
        test_support::index_collection_activity(
            &mut batch,
            100,
            0,
            &make_activity(&[1u8; 32], 100000, vec![AssetAction::Mint]),
        );
        batch.put_object_collection_activity(
            &cid,
            200,
            0,
            &make_activity(&[2u8; 32], 200000, vec![AssetAction::Transfer]),
        );
        test_support::index_collection_activity(
            &mut batch,
            200,
            0,
            &make_activity(&[2u8; 32], 200000, vec![AssetAction::Transfer]),
        );
        batch.put_object_collection_activity(
            &cid,
            300,
            0,
            &make_activity(&[3u8; 32], 300000, vec![AssetAction::Burn]),
        );
        test_support::index_collection_activity(
            &mut batch,
            300,
            0,
            &make_activity(&[3u8; 32], 300000, vec![AssetAction::Burn]),
        );
        batch.commit().unwrap();

        let mints = store
            .list_object_collection_activities(&cid, 10, None, Some("mint"))
            .unwrap();
        assert_eq!(mints.len(), 1);
        assert_eq!(mints[0].0, 100);

        let transfers = store
            .list_object_collection_activities(&cid, 10, None, Some("transfer"))
            .unwrap();
        assert_eq!(transfers.len(), 1);
        assert_eq!(transfers[0].0, 200);

        let burns = store
            .list_object_collection_activities(&cid, 10, None, Some("burn"))
            .unwrap();
        assert_eq!(burns.len(), 1);
        assert_eq!(burns[0].0, 300);
    }

    #[test]
    fn test_list_object_collection_activities_multi_action_per_tx() {
        let (_dir, store) = test_domain_store();
        let cid = [0x03u8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_object_collection_activity(
            &cid,
            500,
            0,
            &make_activity(
                &[5u8; 32],
                500000,
                vec![AssetAction::Mint, AssetAction::Burn],
            ),
        );
        test_support::index_collection_activity(
            &mut batch,
            500,
            0,
            &make_activity(
                &[5u8; 32],
                500000,
                vec![AssetAction::Mint, AssetAction::Burn],
            ),
        );
        batch.commit().unwrap();

        // Should match both mint and burn filters
        let mints = store
            .list_object_collection_activities(&cid, 10, None, Some("mint"))
            .unwrap();
        assert_eq!(mints.len(), 1);

        let burns = store
            .list_object_collection_activities(&cid, 10, None, Some("burn"))
            .unwrap();
        assert_eq!(burns.len(), 1);

        // Transfer filter should not match
        let transfers = store
            .list_object_collection_activities(&cid, 10, None, Some("transfer"))
            .unwrap();
        assert!(transfers.is_empty());
    }

    /// The key is (collection, position), so a collection has one row per
    /// transaction position: a second write replaces the first (the journal
    /// rollback leaves no ghost row to keep beside it).
    #[test]
    fn a_collection_activity_position_holds_one_row() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let cid = [0x04u8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_object_collection_activity(
            &cid,
            100,
            1,
            &make_activity(&[0x10; 32], 100_000, vec![AssetAction::Mint]),
        );
        let replacing = make_activity(&[0x20; 32], 100_001, vec![AssetAction::Transfer]);
        batch.put_object_collection_activity(&cid, 100, 1, &replacing);
        test_support::index_collection_activity(&mut batch, 100, 1, &replacing);
        let older = make_activity(&[0x30; 32], 99_000, vec![AssetAction::Burn]);
        batch.put_object_collection_activity(&cid, 99, 0, &older);
        test_support::index_collection_activity(&mut batch, 99, 0, &older);
        batch.commit().unwrap();

        let rows = store
            .list_object_collection_activities(&cid, 10, None, None)
            .unwrap();
        assert_eq!(
            rows.iter()
                .map(|(block, idx, entry)| (
                    *block,
                    *idx,
                    entry.tx_hash.clone(),
                    entry.actions.clone()
                ))
                .collect::<Vec<_>>(),
            vec![
                (100, 1, vec![0x20; 32], vec![AssetAction::Transfer]),
                (99, 0, vec![0x30; 32], vec![AssetAction::Burn]),
            ]
        );
        let next = store
            .list_object_collection_activities(&cid, 10, Some((100, 1)), None)
            .unwrap();
        assert_eq!(next.len(), 1);
        assert_eq!((next[0].0, next[0].1), (99, 0));
    }

    /// Review 27: completing a collection page needs the header of every
    /// row's block; a row whose block has none is an error naming it.
    #[test]
    fn a_collection_activity_whose_block_has_no_header_is_an_error() {
        let (_dir, store) = test_domain_store();
        let cid = [0x06u8; 32];
        let entry = make_activity(&[0x10; 32], 100_000, vec![AssetAction::Mint]);
        let mut batch = StoreBatch::new(&store);
        batch.put_object_collection_activity(&cid, 100, 1, &entry);
        super::test_support::index_collection_activity(&mut batch, 100, 1, &entry);
        batch.commit().unwrap();
        store
            .delete_cf(store.cf_block_headers(), &keys::encode_block_num(100))
            .unwrap();
        let err = store
            .list_object_collection_activities(&cid, 10, None, None)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(
                "object_collection_activities row at block=100, tx_idx=1 has no block header"
            ),
            "{err}"
        );
    }

    /// Review 16: a collection page comes back with the headers its
    /// completion read, one per distinct block, for the chain time.
    #[test]
    fn a_collection_activity_page_carries_the_headers_it_read() {
        let (_dir, store) = test_domain_store();
        let cid = [0x07u8; 32];
        let mut batch = StoreBatch::new(&store);
        for (block, tx_idx, tx) in [(100, 1, 0x10u8), (100, 2, 0x11), (99, 0, 0x12)] {
            let entry = make_activity(&[tx; 32], 100_000 + block, vec![AssetAction::Mint]);
            batch.put_object_collection_activity(&cid, block, tx_idx, &entry);
            super::test_support::index_collection_activity(&mut batch, block, tx_idx, &entry);
        }
        batch.commit().unwrap();
        store.reset_read_call_counters();
        let (rows, headers, entries) = store
            .list_object_collection_activity_page(&cid, 10, None, None)
            .unwrap();
        assert_eq!(store.read_call_counts(), (0, 2), "tx_index + block_headers");
        assert_eq!(rows.len(), 3);
        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.tx_hash)
                .collect::<Vec<_>>(),
            vec![[0x11; 32], [0x10; 32], [0x12; 32]],
            "the page's tx_index entries, in row order"
        );
        let mut blocks: Vec<i64> = headers.keys().copied().collect();
        blocks.sort_unstable();
        assert_eq!(blocks, vec![99, 100]);
        assert_eq!(headers[&100].chain_time_ms, 100_100);
    }

    #[test]
    fn a_collection_activity_at_a_position_without_a_transaction_is_an_error() {
        let (_dir, store) = test_domain_store();
        let cid = [0x05u8; 32];
        let mut batch = StoreBatch::new(&store);
        batch.put_object_collection_activity(
            &cid,
            100,
            1,
            &make_activity(&[0x10; 32], 100_000, vec![AssetAction::Mint]),
        );
        batch.commit().unwrap();
        let err = store
            .list_object_collection_activities(&cid, 10, None, None)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(
                "object_collection_activities points at block=100, tx_idx=1, which has no tx_index row"
            ),
            "{err}"
        );
    }

    #[test]
    fn test_list_object_collection_activities_isolation_between_collections() {
        let (_dir, store) = test_domain_store();
        let cid_a = [0x0Au8; 32];
        let cid_b = [0x0Bu8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_object_collection_activity(
            &cid_a,
            100,
            0,
            &make_activity(&[1u8; 32], 100000, vec![AssetAction::Mint]),
        );
        test_support::index_collection_activity(
            &mut batch,
            100,
            0,
            &make_activity(&[1u8; 32], 100000, vec![AssetAction::Mint]),
        );
        batch.put_object_collection_activity(
            &cid_b,
            200,
            0,
            &make_activity(&[2u8; 32], 200000, vec![AssetAction::Mint]),
        );
        test_support::index_collection_activity(
            &mut batch,
            200,
            0,
            &make_activity(&[2u8; 32], 200000, vec![AssetAction::Mint]),
        );
        batch.commit().unwrap();

        let results_a = store
            .list_object_collection_activities(&cid_a, 10, None, None)
            .unwrap();
        assert_eq!(results_a.len(), 1);
        assert_eq!(results_a[0].0, 100);

        let results_b = store
            .list_object_collection_activities(&cid_b, 10, None, None)
            .unwrap();
        assert_eq!(results_b.len(), 1);
        assert_eq!(results_b[0].0, 200);
    }

    #[test]
    fn test_count_object_collection_activities() {
        let (_dir, store) = test_domain_store();
        let cid = [0x0Cu8; 32];
        let cid_empty = [0x0Du8; 32];

        let mut batch = StoreBatch::new(&store);
        for block in 100..105 {
            batch.put_object_collection_activity(
                &cid,
                block,
                0,
                &make_activity(&[block as u8; 32], block * 1000, vec![AssetAction::Mint]),
            );
            test_support::index_collection_activity(
                &mut batch,
                block,
                0,
                &make_activity(&[block as u8; 32], block * 1000, vec![AssetAction::Mint]),
            );
        }
        batch.commit().unwrap();

        assert_eq!(store.count_object_collection_activities(&cid).unwrap(), 5);
        assert_eq!(
            store
                .count_object_collection_activities(&cid_empty)
                .unwrap(),
            0
        );
    }
}
