//! Identity-specific store operations (.bit, `.bit Cell`, did:ckb, `.cell`).

use crate::keys;
use crate::store::CkbadgerStore;
use crate::types::{
    AssetAction, IdentityCollectionAggregate, IdentityEntry, IdentityStandard,
    ObjectCollectionActivityEntry,
};

use crate::bytes_to_hex;

impl CkbadgerStore {
    /// Exact item action stored on the existing reverse-outpoint row by the
    /// indexer, under the item's own kind (did:ckb, `.bit Cell`).
    pub fn get_identity_item_action(
        &self,
        item: keys::ItemById,
        id: &[u8],
        tx_hash: &[u8],
        output_index: i16,
    ) -> anyhow::Result<AssetAction> {
        let key = keys::encode_item_outpoint_by_id_key(item, id, tx_hash, output_index);
        let value = self
            .get_cf(self.cf_object_outpoint_by_id(), &key)?
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "missing identity action: {} item=0x{} tx=0x{} output={output_index}",
                    item.as_str(),
                    hex::encode(id),
                    hex::encode(tx_hash)
                )
            })?;
        AssetAction::from_compact(&value).map_err(|error| {
            anyhow::anyhow!(
                "identity action {} item=0x{} tx=0x{} output={output_index}: {error}",
                item.as_str(),
                hex::encode(id),
                hex::encode(tx_hash)
            )
        })
    }
    pub fn get_dotbit_item_action(
        &self,
        id: &[u8],
        tx_hash: &[u8],
        output_index: i16,
    ) -> anyhow::Result<AssetAction> {
        let key = keys::encode_dotbit_outpoint_by_account_id_key(id, tx_hash, output_index);
        let value = self
            .get_cf(self.cf_object_outpoint_by_id(), &key)?
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "missing .bit action: item=0x{} tx=0x{} output={output_index}",
                    hex::encode(id),
                    hex::encode(tx_hash)
                )
            })?;
        AssetAction::from_compact(&value).map_err(|error| {
            anyhow::anyhow!(
                ".bit action item=0x{} tx=0x{} output={output_index}: {error}",
                hex::encode(id),
                hex::encode(tx_hash)
            )
        })
    }

    /// The `standard` item `id`'s row (`identity_data`, keyed by the standard
    /// and the id), or `None` when that standard has no item of the id.
    pub fn get_identity(
        &self,
        standard: IdentityStandard,
        id: &[u8],
    ) -> anyhow::Result<Option<IdentityEntry>> {
        let key = keys::encode_identity_data_key(standard, id);
        self.get_cf(self.cf_identity_data(), &key)?
            .map(|value| decode_identity_row(standard, id, &value, "get_identity"))
            .transpose()
    }

    /// Read many of `standard`'s identity rows with one `multi_get`, in `ids`
    /// order. A missing id is `None`; an undecodable row is an error naming
    /// the standard and the id.
    pub fn get_identities(
        &self,
        standard: IdentityStandard,
        ids: &[Vec<u8>],
    ) -> anyhow::Result<Vec<Option<IdentityEntry>>> {
        let cf = self.cf_identity_data();
        let keys: Vec<keys::IdentityDataKey> = ids
            .iter()
            .map(|id| keys::encode_identity_data_key(standard, id))
            .collect();
        let values = self.multi_get_cf(keys.iter().map(|key| (cf, key.as_slice())).collect());
        ids.iter()
            .zip(values)
            .map(|(id, value)| {
                let value = value.map_err(|e| {
                    anyhow::anyhow!(
                        "rocksdb multi_get failed in get_identities: standard={}, identity_id=0x{}, error={}",
                        standard.as_str(),
                        bytes_to_hex(id),
                        e
                    )
                })?;
                value
                    .map(|bytes| decode_identity_row(standard, id, &bytes, "get_identities"))
                    .transpose()
            })
            .collect()
    }

    /// List identities in key order (standard, then id), each with the
    /// standard and the id its key names.
    #[allow(clippy::type_complexity)]
    pub fn list_identities(
        &self,
        limit: usize,
    ) -> anyhow::Result<Vec<((IdentityStandard, Vec<u8>), IdentityEntry)>> {
        let iter = self.iterator_cf(self.cf_identity_data(), rocksdb::IteratorMode::Start);
        let mut results = Vec::new();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!("failed to iterate identity_data in list_identities: {}", e)
            })?;
            let (standard, id, entry) = decode_identity_data_row(&key, &value, "list_identities")?;
            results.push(((standard, id.to_vec()), entry));
            if results.len() >= limit {
                break;
            }
        }
        Ok(results)
    }

    pub fn get_identity_collection_aggregate(
        &self,
        collection_id: &[u8],
    ) -> anyhow::Result<Option<IdentityCollectionAggregate>> {
        match self.get_cf(self.cf_identity_agg(), collection_id)? {
            Some(value) => Ok(Some(bincode::deserialize(&value)?)),
            None => Ok(None),
        }
    }

    /// List all identity collection aggregates.
    pub fn list_identity_collection_aggregates(
        &self,
    ) -> anyhow::Result<Vec<(Vec<u8>, IdentityCollectionAggregate)>> {
        let iter = self.iterator_cf(self.cf_identity_agg(), rocksdb::IteratorMode::Start);
        let mut results = Vec::new();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate identity_agg in list_identity_collection_aggregates: {}",
                    e
                )
            })?;
            let agg: IdentityCollectionAggregate =
                bincode::deserialize(&value).map_err(|e| {
                    anyhow::anyhow!(
                        "failed to deserialize identity collection aggregate in list_identity_collection_aggregates: collection_id=0x{}, error={}",
                        bytes_to_hex(&key),
                        e
                    )
                })?;
            results.push((key.to_vec(), agg));
        }
        Ok(results)
    }

    /// List identity IDs in a collection. Used for items listing pagination.
    pub fn list_identity_ids_by_collection(
        &self,
        collection_id: &[u8],
        cursor: Option<&[u8]>,
        limit: usize,
    ) -> anyhow::Result<Vec<Vec<u8>>> {
        if limit == 0 {
            return Ok(Vec::new());
        }

        let prefix = keys::encode_identity_by_collection_prefix(collection_id);
        let start_identity_id = cursor.unwrap_or(&[]);
        let start_key = keys::encode_identity_by_collection_key(collection_id, start_identity_id);

        let iter = self.iterator_cf(
            self.cf_identity_by_collection(),
            rocksdb::IteratorMode::From(&start_key, rocksdb::Direction::Forward),
        );
        let mut results = Vec::new();

        for item in iter {
            let (key, _) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate identity_by_collection in list_identity_ids_by_collection: {}",
                    e
                )
            })?;
            if !key.starts_with(&prefix) {
                break;
            }
            let identity_id = key[32..].to_vec();
            if cursor.is_some() && identity_id == start_identity_id {
                continue;
            }
            results.push(identity_id);
            if results.len() >= limit {
                break;
            }
        }

        Ok(results)
    }

    /// Get the live identity count for a specific owner in a collection.
    pub fn get_identity_owner_count(
        &self,
        collection_id: &[u8],
        lock_hash: &[u8],
    ) -> anyhow::Result<i64> {
        let key = keys::encode_identity_owner_key(collection_id, lock_hash);
        match self.get_cf(self.cf_stats_identity(), &key)? {
            Some(value) if value.len() == 8 => {
                Ok(i64::from_le_bytes(value[..8].try_into().unwrap()))
            }
            Some(value) => anyhow::bail!(
                "invalid identity owner value length for collection {} lock_hash {}: expected 8, got {}",
                bytes_to_hex(collection_id),
                bytes_to_hex(lock_hash),
                value.len()
            ),
            None => Ok(0),
        }
    }

    /// List all owners and live identity counts for a collection.
    pub fn list_identity_owner_counts(
        &self,
        collection_id: &[u8],
    ) -> anyhow::Result<Vec<(Vec<u8>, i64)>> {
        let prefix = keys::encode_identity_owner_prefix(collection_id);
        let iter = self.prefix_iterator_cf(self.cf_stats_identity(), &prefix);
        let mut results = Vec::new();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate stats_identity in list_identity_owner_counts: {}",
                    e
                )
            })?;
            if !key.starts_with(&prefix) {
                break;
            }
            if key.len() != keys::IDENTITY_OWNER_KEY_SIZE {
                anyhow::bail!(
                    "invalid identity owner key length: expected {}, got {}",
                    keys::IDENTITY_OWNER_KEY_SIZE,
                    key.len()
                );
            }
            if value.len() != 8 {
                anyhow::bail!(
                    "invalid identity owner value length: expected 8, got {}",
                    value.len()
                );
            }

            let count = i64::from_le_bytes(value[..8].try_into().unwrap());
            if count <= 0 {
                continue;
            }
            results.push((key[32..64].to_vec(), count));
        }

        Ok(results)
    }

    /// List pre-computed activities for an identity collection, newest first:
    /// `(block_number, tx_index, entry)`. See `list_collection_activities`.
    pub fn list_identity_collection_activities(
        &self,
        collection_id: &[u8],
        limit: usize,
        cursor: Option<(i64, i32)>,
        action_filter: Option<&str>,
    ) -> anyhow::Result<Vec<(i64, i32, ObjectCollectionActivityEntry)>> {
        Ok(self
            .list_identity_collection_activity_page(collection_id, limit, cursor, action_filter)?
            .0)
    }

    /// [`Self::list_identity_collection_activities`] with the block headers
    /// the page's completion read.
    pub fn list_identity_collection_activity_page(
        &self,
        collection_id: &[u8],
        limit: usize,
        cursor: Option<(i64, i32)>,
        action_filter: Option<&str>,
    ) -> anyhow::Result<crate::object_ops::CollectionActivityPage> {
        self.list_collection_activities(
            crate::store::CF_IDENTITY_COLLECTION_ACTIVITIES,
            collection_id,
            limit,
            cursor,
            action_filter,
        )
    }
}

/// A stored `identity_data` row, decoded: the standard and the id its key
/// names ([`keys::decode_identity_data_key`]) and its entry, which must state
/// that standard ([`decode_identity_row`]). Every scan of the CF decodes here.
pub fn decode_identity_data_row<'k>(
    key: &'k [u8],
    value: &[u8],
    reader: &str,
) -> anyhow::Result<(IdentityStandard, &'k [u8], IdentityEntry)> {
    let (standard, id) = keys::decode_identity_data_key(key)?;
    let entry = decode_identity_row(standard, id, value, reader)?;
    Ok((standard, id, entry))
}

/// The one decoding of an `identity_data` row read under `(standard, id)`:
/// the value must state the standard its key names, and carry that
/// standard's extra. Every writer keys a row by its entry's own standard
/// (`StoreBatch::put_identity`, the bulk object reducer's map) and pairs the
/// entry's standard with its extra, so a row under one standard's key whose
/// value states another, or whose extra is another standard's, is the store
/// contradicting itself — no chain data reaches it: an error naming the key
/// and both standards.
pub(crate) fn decode_identity_row(
    standard: IdentityStandard,
    id: &[u8],
    value: &[u8],
    reader: &str,
) -> anyhow::Result<IdentityEntry> {
    let entry: IdentityEntry = bincode::deserialize(value).map_err(|e| {
        anyhow::anyhow!(
            "failed to deserialize identity entry in {reader}: standard={}, identity_id=0x{}, error={}",
            standard.as_str(),
            bytes_to_hex(id),
            e
        )
    })?;
    anyhow::ensure!(
        entry.standard == standard,
        "identity_data row 0x{} is keyed under standard {} but its value states {}: the store contradicts itself",
        bytes_to_hex(&keys::encode_identity_data_key(standard, id)),
        standard.as_str(),
        entry.standard.as_str()
    );
    anyhow::ensure!(
        entry.extra.standard() == standard,
        "identity_data row 0x{} of standard {} carries the {} standard's extra: the store contradicts itself",
        bytes_to_hex(&keys::encode_identity_data_key(standard, id)),
        standard.as_str(),
        entry.extra.standard().as_str()
    );
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::StoreBatch;
    use crate::types::{IdentityExtra, IdentityStandard};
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
    fn test_get_identity_missing() {
        let (_dir, store) = test_store();
        let id = [0x01u8; 20];
        assert!(store
            .get_identity(IdentityStandard::DotBit, &id)
            .unwrap()
            .is_none());
    }

    #[test]
    fn test_put_and_get_identity() {
        let (_dir, store) = test_store();
        let id = [0x01u8; 20];
        let entry = IdentityEntry {
            unread: None,
            standard: IdentityStandard::DotBit,
            owner_lock_hash: Some(vec![0x11; 32]),
            name: Some("example.bit".to_string()),
            is_live: true,
            created_at_block: 100,
            created_at_tx: vec![0x22; 32],
            extra: IdentityExtra::DotBit {
                expired_at: Some(1700000000),
                registered_at: Some(1600000000),
                status: Some(0),
            },
        };

        let mut batch = StoreBatch::new(&store);
        batch.put_identity(&id, &entry);
        batch.commit().unwrap();

        let result = store
            .get_identity(IdentityStandard::DotBit, &id)
            .unwrap()
            .unwrap();
        assert_eq!(result.standard, IdentityStandard::DotBit);
        assert_eq!(result.name.as_deref(), Some("example.bit"));
        assert!(result.is_live);
        assert_eq!(result.created_at_block, 100);
    }

    #[test]
    fn test_get_identities_reads_in_order_with_one_multi_get() {
        let (_dir, store) = test_store();
        let make = |name: &str| IdentityEntry {
            unread: None,
            standard: IdentityStandard::DotBit,
            owner_lock_hash: Some(vec![0x11; 32]),
            name: Some(name.to_string()),
            is_live: true,
            created_at_block: 100,
            created_at_tx: vec![0x22; 32],
            extra: IdentityExtra::DotBit {
                expired_at: None,
                registered_at: None,
                status: None,
            },
        };
        let mut batch = StoreBatch::new(&store);
        batch.put_identity(&[0x02; 20], &make("b.bit"));
        batch.put_identity(&[0x01; 20], &make("a.bit"));
        batch.commit().unwrap();

        store.reset_read_call_counters();
        let ids = vec![vec![0x02; 20], vec![0x03; 20], vec![0x01; 20]];
        let entries = store
            .get_identities(IdentityStandard::DotBit, &ids)
            .unwrap();
        assert_eq!(
            store.read_call_counts(),
            (0, 1),
            "one multi_get, no point reads"
        );
        let names: Vec<Option<String>> = entries
            .into_iter()
            .map(|entry| entry.and_then(|entry| entry.name))
            .collect();
        assert_eq!(
            names,
            vec![Some("b.bit".to_string()), None, Some("a.bit".to_string())]
        );
    }

    #[test]
    fn test_list_identities() {
        let (_dir, store) = test_store();
        let id_a = [0x01u8; 20];
        let id_b = [0x02u8; 20];

        // Each entry carries its own standard's extra (re-sync round D, round
        // 2, R4: the read refuses a row whose extra is another standard's; the
        // did:ckb entry here carried `.bit`'s).
        let make_entry = |name: &str, standard: IdentityStandard| IdentityEntry {
            unread: None,
            standard,
            owner_lock_hash: Some(vec![0x11; 32]),
            name: Some(name.to_string()),
            is_live: true,
            created_at_block: 100,
            created_at_tx: vec![0x22; 32],
            extra: match standard {
                IdentityStandard::DidCkb => IdentityExtra::DidCkb,
                _ => IdentityExtra::DotBit {
                    expired_at: None,
                    registered_at: None,
                    status: None,
                },
            },
        };

        let mut batch = StoreBatch::new(&store);
        batch.put_identity(&id_a, &make_entry("alice.bit", IdentityStandard::DotBit));
        batch.put_identity(
            &id_b,
            &make_entry("did:ckb:example", IdentityStandard::DidCkb),
        );
        batch.commit().unwrap();

        let results = store.list_identities(10).unwrap();
        assert_eq!(results.len(), 2);
    }

    fn dotbit_entry(name: &str) -> IdentityEntry {
        IdentityEntry {
            unread: None,
            standard: IdentityStandard::DotBit,
            owner_lock_hash: Some(vec![0x11; 32]),
            name: Some(name.to_string()),
            is_live: true,
            created_at_block: 100,
            created_at_tx: vec![0x22; 32],
            extra: IdentityExtra::DotBit {
                expired_at: None,
                registered_at: None,
                status: None,
            },
        }
    }

    /// Re-sync round D, rule 1: an item of one standard and an item of
    /// another whose ids are the same bytes (the `.bit` account `alice.bit`
    /// and the `.cell` sub-name `alice` under `bit`, whose label `alice.bit`
    /// gives it `blake2b("alice.bit")[..20]`) are two rows, each read back
    /// under its own standard and absent under the others. RED at 4535d291:
    /// the second write replaced the first (one row, the `.cell` name's).
    #[test]
    fn two_standards_under_one_id_are_two_rows() {
        let (_dir, store) = test_store();
        let id = crate::types::derive_dotcell_id("alice.bit");
        let dotbit = dotbit_entry("alice.bit");
        let dotcell = IdentityEntry {
            standard: IdentityStandard::DotCell,
            owner_lock_hash: None,
            name: Some("alice.bit.cell".to_string()),
            extra: IdentityExtra::DotCell {
                label: "alice.bit".to_string(),
                namespace_args: [0x0e; 20],
                first_byte: 3,
                expired_at: 1_900_000_000,
                owner: crate::types::ParticipantId::LockPrefix([0x44; 20]),
                manager: crate::types::ParticipantId::LockPrefix([0x44; 20]),
                next_id: [0; 20],
                records_hash: [0; 32],
                records: Vec::new(),
                parent_id: Some(crate::types::derive_dotcell_id("bit")),
            },
            ..dotbit.clone()
        };
        let mut batch = StoreBatch::new(&store);
        batch.put_identity(&id, &dotbit);
        batch.put_identity(&id, &dotcell);
        batch.commit().unwrap();

        let rows = store.list_identities(10).unwrap();
        let listed: Vec<_> = rows
            .iter()
            .map(|((standard, listed_id), entry)| (*standard, listed_id.clone(), entry.standard))
            .collect();
        assert_eq!(
            listed,
            vec![
                (
                    IdentityStandard::DotBit,
                    id.to_vec(),
                    IdentityStandard::DotBit
                ),
                (
                    IdentityStandard::DotCell,
                    id.to_vec(),
                    IdentityStandard::DotCell
                ),
            ],
            "two rows, in key order (standard byte first), each its own"
        );
        let read = |standard| store.get_identity(standard, &id).unwrap();
        assert_eq!(
            read(IdentityStandard::DotBit).unwrap().name.as_deref(),
            Some("alice.bit")
        );
        assert_eq!(
            read(IdentityStandard::DotCell).unwrap().name.as_deref(),
            Some("alice.bit.cell")
        );
        assert!(read(IdentityStandard::DidCkb).is_none());
        assert!(read(IdentityStandard::BitCell).is_none());
        let batched = store
            .get_identities(IdentityStandard::DotCell, &[id.to_vec(), vec![0x77; 20]])
            .unwrap();
        assert_eq!(
            batched[0].as_ref().map(|entry| entry.standard),
            Some(IdentityStandard::DotCell)
        );
        assert!(batched[1].is_none());
        // The keys themselves: the standard byte, then the id verbatim.
        let raw: Vec<Vec<u8>> = store
            .iterator_cf(store.cf_identity_data(), rocksdb::IteratorMode::Start)
            .map(|row| row.unwrap().0.to_vec())
            .collect();
        assert_eq!(
            raw,
            vec![
                [&[0x01u8][..], &id[..]].concat(),
                [&[0x04u8][..], &id[..]].concat()
            ]
        );
    }

    /// A 20-byte id and a 32-byte id that starts with the same 20 bytes are
    /// two rows of one standard (did:ckb ids come in both widths).
    #[test]
    fn a_20_byte_id_and_a_32_byte_id_with_its_prefix_are_two_rows() {
        let (_dir, store) = test_store();
        let short = vec![0x5a; 20];
        let mut long = short.clone();
        long.extend_from_slice(&[0x5b; 12]);
        let did = |created_at_block| IdentityEntry {
            standard: IdentityStandard::DidCkb,
            extra: IdentityExtra::DidCkb,
            created_at_block,
            ..dotbit_entry("unused")
        };
        let mut batch = StoreBatch::new(&store);
        batch.put_identity(&short, &did(1));
        batch.put_identity(&long, &did(2));
        batch.commit().unwrap();
        assert_eq!(store.list_identities(10).unwrap().len(), 2);
        for (id, block) in [(&short, 1), (&long, 2)] {
            assert_eq!(
                store
                    .get_identity(IdentityStandard::DidCkb, id)
                    .unwrap()
                    .unwrap()
                    .created_at_block,
                block
            );
        }
    }

    /// A row keyed under one standard whose value states another is the store
    /// contradicting itself: every read names the key and both standards.
    #[test]
    fn a_row_whose_value_states_another_standard_is_an_error() {
        let (_dir, store) = test_store();
        let id = [0x33u8; 20];
        let key = keys::encode_identity_data_key(IdentityStandard::DotCell, &id);
        store
            .put_cf(
                store.cf_identity_data(),
                &key,
                &bincode::serialize(&dotbit_entry("alice.bit")).unwrap(),
            )
            .unwrap();
        let expected = format!(
            "identity_data row 0x{} is keyed under standard dotcell but its value states dotbit",
            hex::encode(key.as_slice())
        );
        for error in [
            store
                .get_identity(IdentityStandard::DotCell, &id)
                .unwrap_err(),
            store
                .get_identities(IdentityStandard::DotCell, &[id.to_vec()])
                .unwrap_err(),
            store.list_identities(10).unwrap_err(),
        ] {
            assert!(error.to_string().contains(&expected), "{error:#}");
        }
        assert!(store
            .get_identity(IdentityStandard::DotBit, &id)
            .unwrap()
            .is_none());
    }

    /// Re-sync round D, round 2, R4: a row whose `extra` is another
    /// standard's than the one its key and its value state is the store
    /// contradicting itself (every writer pairs the two): every read names the
    /// key and both standards. RED at 13c0dac8: the read returned the row.
    #[test]
    fn a_row_whose_extra_is_another_standards_is_an_error() {
        let (_dir, store) = test_store();
        let id = [0x34u8; 20];
        let mut batch = StoreBatch::new(&store);
        batch.put_identity(
            &id,
            &IdentityEntry {
                extra: IdentityExtra::DidCkb,
                ..dotbit_entry("alice.bit")
            },
        );
        batch.commit().unwrap();
        let key = keys::encode_identity_data_key(IdentityStandard::DotBit, &id);
        let expected = format!(
            "identity_data row 0x{} of standard dotbit carries the did_ckb standard's extra",
            hex::encode(key.as_slice())
        );
        let errors = [
            store
                .get_identity(IdentityStandard::DotBit, &id)
                .map(|_| ())
                .unwrap_err(),
            store
                .get_identities(IdentityStandard::DotBit, &[id.to_vec()])
                .map(|_| ())
                .unwrap_err(),
            store.list_identities(10).map(|_| ()).unwrap_err(),
        ];
        for error in errors {
            assert!(error.to_string().contains(&expected), "{error:#}");
        }
    }

    /// A stored key the encoder did not write (no standard byte of a
    /// standard) is named by the scan.
    #[test]
    fn a_scan_names_a_key_without_a_standard() {
        let (_dir, store) = test_store();
        store
            .put_cf(
                store.cf_identity_data(),
                &[0x11; 20],
                &bincode::serialize(&dotbit_entry("bare.bit")).unwrap(),
            )
            .unwrap();
        let error = store.list_identities(10).unwrap_err().to_string();
        assert!(
            error.contains("starts with 0x11, which is no identity standard"),
            "{error}"
        );
    }

    #[test]
    fn test_list_identities_with_limit() {
        let (_dir, store) = test_store();

        let entry = IdentityEntry {
            unread: None,
            standard: IdentityStandard::DotBit,
            owner_lock_hash: None,
            name: None,
            is_live: true,
            created_at_block: 1,
            created_at_tx: vec![],
            extra: IdentityExtra::DotBit {
                expired_at: None,
                registered_at: None,
                status: None,
            },
        };

        let mut batch = StoreBatch::new(&store);
        for i in 0..5u8 {
            batch.put_identity(&[i; 20], &entry);
        }
        batch.commit().unwrap();

        let results = store.list_identities(3).unwrap();
        assert_eq!(results.len(), 3);
    }

    #[test]
    fn test_list_identities_fails_on_invalid_payload() {
        let (_dir, store) = test_store();
        store
            .put_cf(
                store.cf_identity_data(),
                &keys::encode_identity_data_key(IdentityStandard::DotBit, &[0x11; 20]),
                b"invalid-identity-payload",
            )
            .unwrap();

        let err = store.list_identities(10).unwrap_err();
        assert!(err
            .to_string()
            .contains("failed to deserialize identity entry in list_identities"));
    }

    #[test]
    fn test_identity_collection_aggregate_round_trip() {
        let (_dir, store) = test_store();
        let collection_id = *b"dotbit_collection_______________";

        let agg = IdentityCollectionAggregate {
            unread_count: 0,
            name: Some(".bit".to_string()),
            standard: IdentityStandard::DotBit,
            total_count: 100,
            live_count: 80,
            holders_count: 50,
            activities_count: 200,
        };

        let mut batch = StoreBatch::new(&store);
        batch.put_identity_collection_aggregate(&collection_id, &agg);
        batch.commit().unwrap();

        let loaded = store
            .get_identity_collection_aggregate(&collection_id)
            .unwrap()
            .unwrap();
        assert_eq!(loaded.name, Some(".bit".to_string()));
        assert_eq!(loaded.activities_count, 200);
        assert_eq!(loaded.total_count, 100);
        assert_eq!(loaded.live_count, 80);
        assert_eq!(loaded.holders_count, 50);
    }

    #[test]
    fn test_identity_collection_aggregate_missing_returns_none() {
        let (_dir, store) = test_store();
        let result = store
            .get_identity_collection_aggregate(&[0x99; 32])
            .unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_list_identity_collection_activities_round_trip() {
        let (_dir, store) = test_domain_store();
        let collection_id = *b"dotbit_collection_______________";

        let entry = make_activity(&[0x01; 32], 1000, vec![AssetAction::Mint]);

        let mut batch = StoreBatch::new(&store);
        batch.put_identity_collection_activity(&collection_id, 100, 0, &entry);
        crate::object_ops::test_support::index_collection_activity(&mut batch, 100, 0, &entry);
        batch.commit().unwrap();

        let results = store
            .list_identity_collection_activities(&collection_id, 10, None, None)
            .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0, 100); // block_number
        assert_eq!(results[0].1, 0); // tx_idx
        assert!(matches!(results[0].2.actions[0], AssetAction::Mint));
    }

    #[test]
    fn test_list_identity_collection_activities_empty() {
        let (_dir, store) = test_domain_store();
        let cid = [0x01u8; 32];
        let results = store
            .list_identity_collection_activities(&cid, 10, None, None)
            .unwrap();
        assert!(results.is_empty());
    }

    #[test]
    fn test_list_identity_collection_activities_pagination() {
        let (_dir, store) = test_domain_store();
        let cid = *b"dotbit_collection_______________";

        let mut batch = StoreBatch::new(&store);
        for block in 100..105 {
            batch.put_identity_collection_activity(
                &cid,
                block,
                0,
                &make_activity(&[block as u8; 32], block * 1000, vec![AssetAction::Mint]),
            );
            crate::object_ops::test_support::index_collection_activity(
                &mut batch,
                block,
                0,
                &make_activity(&[block as u8; 32], block * 1000, vec![AssetAction::Mint]),
            );
        }
        batch.commit().unwrap();

        // Request limit=3
        let page1 = store
            .list_identity_collection_activities(&cid, 3, None, None)
            .unwrap();
        assert_eq!(page1.len(), 3);
        // Should be newest first: 104, 103, 102
        assert_eq!(page1[0].0, 104);
        assert_eq!(page1[1].0, 103);
        assert_eq!(page1[2].0, 102);

        // Page 2 using cursor
        let cursor = (page1[2].0, page1[2].1);
        let page2 = store
            .list_identity_collection_activities(&cid, 3, Some(cursor), None)
            .unwrap();
        assert_eq!(page2.len(), 2);
        assert_eq!(page2[0].0, 101);
        assert_eq!(page2[1].0, 100);
    }

    #[test]
    fn test_list_identity_collection_activities_action_filter() {
        let (_dir, store) = test_domain_store();
        let cid = *b"dotbit_collection_______________";

        let mut batch = StoreBatch::new(&store);
        batch.put_identity_collection_activity(
            &cid,
            100,
            0,
            &make_activity(&[1u8; 32], 100000, vec![AssetAction::Mint]),
        );
        crate::object_ops::test_support::index_collection_activity(
            &mut batch,
            100,
            0,
            &make_activity(&[1u8; 32], 100000, vec![AssetAction::Mint]),
        );
        batch.put_identity_collection_activity(
            &cid,
            200,
            0,
            &make_activity(&[2u8; 32], 200000, vec![AssetAction::Transfer]),
        );
        crate::object_ops::test_support::index_collection_activity(
            &mut batch,
            200,
            0,
            &make_activity(&[2u8; 32], 200000, vec![AssetAction::Transfer]),
        );
        batch.put_identity_collection_activity(
            &cid,
            300,
            0,
            &make_activity(&[3u8; 32], 300000, vec![AssetAction::Burn]),
        );
        crate::object_ops::test_support::index_collection_activity(
            &mut batch,
            300,
            0,
            &make_activity(&[3u8; 32], 300000, vec![AssetAction::Burn]),
        );
        batch.commit().unwrap();

        let mints = store
            .list_identity_collection_activities(&cid, 10, None, Some("mint"))
            .unwrap();
        assert_eq!(mints.len(), 1);
        assert_eq!(mints[0].0, 100);

        let transfers = store
            .list_identity_collection_activities(&cid, 10, None, Some("transfer"))
            .unwrap();
        assert_eq!(transfers.len(), 1);
        assert_eq!(transfers[0].0, 200);
    }
}
