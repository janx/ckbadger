//! mNFT-specific store operations.

use std::collections::{HashMap, HashSet};

use crate::keys;
use crate::store::CkbadgerStore;

pub(crate) type MnftLiveOutpoint = (Vec<u8>, i16);
pub(crate) type MnftLiveOutpointMap = HashMap<Vec<u8>, MnftLiveOutpoint>;
pub(crate) type MnftOutpointLookup = (Vec<u8>, i16, Vec<u8>);

use crate::bytes_to_hex;

impl CkbadgerStore {
    pub fn get_mnft_class_id_by_outpoint(
        &self,
        tx_hash: &[u8],
        output_index: i16,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        let key = keys::encode_mnft_class_outpoint_key(tx_hash, output_index);
        match self.get_cf(self.cf_object_outpoints(), &key)? {
            Some(value) if value.is_empty() => anyhow::bail!(
                "empty mnft class id for outpoint: tx_hash=0x{}, output_index={}",
                bytes_to_hex(tx_hash),
                output_index
            ),
            Some(value) => Ok(Some(value)),
            None => Ok(None),
        }
    }

    /// The mNFT class cells transaction `tx_hash` created, as
    /// `(output_index, class_id)` in output order: one prefix seek on the
    /// class-outpoint index, bounded by that transaction's outputs.
    pub fn list_mnft_class_outputs_of_tx(
        &self,
        tx_hash: &[u8],
    ) -> anyhow::Result<Vec<(i16, Vec<u8>)>> {
        let prefix = keys::encode_mnft_class_outpoint_tx_prefix(tx_hash);
        let mut outputs = Vec::new();
        for item in self.prefix_iterator_cf(self.cf_object_outpoints(), &prefix) {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate mnft class outpoints of tx 0x{}: {}",
                    bytes_to_hex(tx_hash),
                    e
                )
            })?;
            if !key.starts_with(&prefix) {
                break;
            }
            anyhow::ensure!(
                key.len() == keys::MNFT_CLASS_OUTPOINT_KEY_SIZE,
                "invalid mnft class outpoint key length: expected {}, got {} (tx 0x{})",
                keys::MNFT_CLASS_OUTPOINT_KEY_SIZE,
                key.len(),
                bytes_to_hex(tx_hash)
            );
            let (_, output_index) = keys::decode_outpoint(&key[1..35]);
            anyhow::ensure!(
                !value.is_empty(),
                "empty mnft class id for outpoint: tx_hash=0x{}, output_index={}",
                bytes_to_hex(tx_hash),
                output_index
            );
            outputs.push((output_index, value.to_vec()));
        }
        Ok(outputs)
    }

    pub fn get_mnft_token_id_by_outpoint(
        &self,
        tx_hash: &[u8],
        output_index: i16,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        let key = keys::encode_mnft_token_outpoint_key(tx_hash, output_index);
        match self.get_cf(self.cf_object_outpoints(), &key)? {
            Some(value) if value.is_empty() => anyhow::bail!(
                "empty mnft token id for outpoint: tx_hash=0x{}, output_index={}",
                bytes_to_hex(tx_hash),
                output_index
            ),
            Some(value) => Ok(Some(value)),
            None => Ok(None),
        }
    }

    pub fn get_mnft_token_ids_by_outpoints_batch(
        &self,
        outpoints: &[(&[u8], i16)],
    ) -> anyhow::Result<Vec<MnftOutpointLookup>> {
        let cf = self.cf_object_outpoints();
        let keys: Vec<[u8; keys::MNFT_TOKEN_OUTPOINT_KEY_SIZE]> = outpoints
            .iter()
            .map(|(tx_hash, idx)| keys::encode_mnft_token_outpoint_key(tx_hash, *idx))
            .collect();
        let cf_keys: Vec<(&rocksdb::ColumnFamily, &[u8])> =
            keys.iter().map(|k| (cf, k.as_slice())).collect();
        let values = self.multi_get_cf(cf_keys);

        let mut results = Vec::new();
        for (i, value_result) in values.into_iter().enumerate() {
            let (tx_hash, idx) = outpoints[i];
            match value_result {
                Ok(Some(value)) => {
                    if value.is_empty() {
                        return Err(anyhow::anyhow!(
                            "empty mnft token id in get_mnft_token_ids_by_outpoints_batch: tx_hash=0x{}, output_index={}",
                            bytes_to_hex(tx_hash),
                            idx
                        ));
                    }
                    results.push((tx_hash.to_vec(), idx, value));
                }
                Ok(None) => {}
                Err(e) => {
                    return Err(anyhow::anyhow!(
                        "rocksdb multi_get failed in get_mnft_token_ids_by_outpoints_batch: tx_hash=0x{}, output_index={}, error={}",
                        bytes_to_hex(tx_hash),
                        idx,
                        e
                    ));
                }
            }
        }
        Ok(results)
    }

    /// The live cell of each asked m-NFT token id: of the id's LIVE out
    /// points (the token rows of `object_outpoints`, liveness by
    /// `live_cells`), the one created last, by block number, then transaction
    /// index (`get_tx_location` of the creating transaction), then output
    /// index (re-sync round E, round 3, H1). An id with no live out point is
    /// absent.
    ///
    /// Why that cell: one token id can have two live cells (re-sync round C,
    /// round 2, R1) and keeps ONE row, its last event's. A live row's last
    /// event is a creation, so the row was written from the last created cell
    /// of the id, and that cell is live (its spend would be a later event):
    /// the token's detail and the class's item list state the cell the row's
    /// owner owns, one answer, one cell. (A row that is not live has no cell;
    /// its callers ask only for live rows.)
    ///
    /// The token has no by-id rows, so this reads the kind to its end (the
    /// first live out point met in key order is an accident of two hashes);
    /// the creating transaction's location is read only for an id with more
    /// than one live out point (one live cell an id costs no extra read). A
    /// live out point whose transaction has no location is the store
    /// contradicting itself: an error naming the out point and the id. During
    /// a bulk build's finalize a reader may meet that error for an id with two
    /// live cells, as it meets other final rows missing (the families land as
    /// their flushes do); a finished store has both (re-sync round E, round 6,
    /// L7).
    pub fn get_live_mnft_token_outpoints_by_token_ids(
        &self,
        token_ids: &[Vec<u8>],
        cells_store: &CkbadgerStore,
    ) -> anyhow::Result<MnftLiveOutpointMap> {
        let targets: HashSet<Vec<u8>> = token_ids.iter().cloned().collect();
        if targets.is_empty() {
            return Ok(HashMap::new());
        }

        let prefix = [keys::object_outpoint_kind::MNFT_TOKEN];
        let iter = self.prefix_iterator_cf(self.cf_object_outpoints(), &prefix);
        // Each id's first live out point, then any others: an id is in the
        // map only with one out point at least (re-sync round E, round 6, L7:
        // the type holds it).
        let mut live: HashMap<Vec<u8>, (MnftLiveOutpoint, Vec<MnftLiveOutpoint>)> =
            HashMap::with_capacity(targets.len());

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate object_outpoints in get_live_mnft_token_outpoints_by_token_ids: {}",
                    e
                )
            })?;
            if key.first() != Some(&keys::object_outpoint_kind::MNFT_TOKEN) {
                break;
            }
            if key.len() != keys::MNFT_TOKEN_OUTPOINT_KEY_SIZE {
                anyhow::bail!(
                    "invalid mnft token outpoint key length: expected {}, got {}",
                    keys::MNFT_TOKEN_OUTPOINT_KEY_SIZE,
                    key.len()
                );
            }
            if !targets.contains(value.as_ref()) {
                continue;
            }

            let (tx_hash, output_index) = keys::decode_outpoint(&key[1..35]);
            if self
                .get_cell(&tx_hash, output_index, cells_store)?
                .is_none()
            {
                continue;
            }
            let outpoint = (tx_hash, output_index);
            match live.entry(value.to_vec()) {
                std::collections::hash_map::Entry::Occupied(mut found) => {
                    found.get_mut().1.push(outpoint)
                }
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert((outpoint, Vec::new()));
                }
            }
        }

        let mut resolved: MnftLiveOutpointMap = HashMap::with_capacity(live.len());
        for (token_id, (first, others)) in live {
            if others.is_empty() {
                resolved.insert(token_id, first);
                continue;
            }
            let at = |(tx_hash, output_index): &MnftLiveOutpoint| {
                let (block, tx_index) = self.get_tx_location(tx_hash)?.ok_or_else(|| {
                    anyhow::anyhow!(
                        "live mnft token out point 0x{}:{} of token_id=0x{} has no transaction location: the store contradicts itself",
                        bytes_to_hex(tx_hash),
                        output_index,
                        bytes_to_hex(&token_id)
                    )
                })?;
                anyhow::Ok((block, tx_index, *output_index))
            };
            let mut last = (at(&first)?, first);
            for outpoint in others {
                let place = at(&outpoint)?;
                if place > last.0 {
                    last = (place, outpoint);
                }
            }
            resolved.insert(token_id, last.1);
        }

        Ok(resolved)
    }

    /// List all historical mNFT token outpoints recorded for a token ID.
    pub fn list_mnft_token_outpoints_by_token_id(
        &self,
        token_id: &[u8],
    ) -> anyhow::Result<Vec<(Vec<u8>, i16)>> {
        let prefix = [keys::object_outpoint_kind::MNFT_TOKEN];
        let iter = self.prefix_iterator_cf(self.cf_object_outpoints(), &prefix);
        let mut outpoints = Vec::new();

        for item in iter {
            let (key, value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate object_outpoints in list_mnft_token_outpoints_by_token_id: {}",
                    e
                )
            })?;
            if key.first() != Some(&keys::object_outpoint_kind::MNFT_TOKEN) {
                break;
            }
            if key.len() != keys::MNFT_TOKEN_OUTPOINT_KEY_SIZE {
                anyhow::bail!(
                    "invalid mnft token outpoint key length: expected {}, got {}",
                    keys::MNFT_TOKEN_OUTPOINT_KEY_SIZE,
                    key.len()
                );
            }
            if value.as_ref() != token_id {
                continue;
            }

            outpoints.push(keys::decode_outpoint(&key[1..35]));
        }

        Ok(outpoints)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::StoreBatch;
    use tempfile::TempDir;

    fn test_store() -> (TempDir, CkbadgerStore) {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        (dir, store)
    }

    #[test]
    fn test_mnft_outpoint_roundtrip_and_batch_lookup() {
        let (_dir, store) = test_store();
        let tx_a = [0xC1u8; 32];
        let mnft_class_id = [0x31u8; 24];
        let mnft_token_id = [0x41u8; 28];

        let mut batch = StoreBatch::new(&store);
        batch.put_mnft_class_outpoint(&tx_a, 3, &mnft_class_id);
        batch.put_mnft_token_outpoint(&tx_a, 4, &mnft_token_id);
        batch.commit().unwrap();

        let class_id = store
            .get_mnft_class_id_by_outpoint(&tx_a, 3)
            .unwrap()
            .unwrap();
        let token_id = store
            .get_mnft_token_id_by_outpoint(&tx_a, 4)
            .unwrap()
            .unwrap();
        assert_eq!(class_id, mnft_class_id.to_vec());
        assert_eq!(token_id, mnft_token_id.to_vec());

        let mnft_outpoints: Vec<(&[u8], i16)> = vec![(&tx_a, 4), (&tx_a, 9)];
        let mnft_results = store
            .get_mnft_token_ids_by_outpoints_batch(&mnft_outpoints)
            .unwrap();
        assert_eq!(mnft_results.len(), 1);
        assert_eq!(mnft_results[0].0, tx_a.to_vec());
        assert_eq!(mnft_results[0].1, 4);
        assert_eq!(mnft_results[0].2, mnft_token_id.to_vec());
    }

    /// R-4: one transaction's class outputs come from one prefix seek on the
    /// class-outpoint index, in output order; another transaction's class
    /// cells (a lexicographic neighbour included) are never listed.
    #[test]
    fn test_mnft_class_outputs_of_tx_lists_only_that_transaction() {
        let (_dir, store) = test_store();
        let tx = [0xC1u8; 32];
        let mut next = tx;
        next[31] = 0xC2;
        let mut batch = StoreBatch::new(&store);
        batch.put_mnft_class_outpoint(&tx, 7, &[0x31u8; 24]);
        batch.put_mnft_class_outpoint(&tx, 2, &[0x32u8; 24]);
        batch.put_mnft_class_outpoint(&next, 0, &[0x33u8; 24]);
        batch.put_mnft_token_outpoint(&tx, 1, &[0x41u8; 28]);
        batch.commit().unwrap();

        assert_eq!(
            store.list_mnft_class_outputs_of_tx(&tx).unwrap(),
            vec![(2, vec![0x32u8; 24]), (7, vec![0x31u8; 24])]
        );
        assert!(store
            .list_mnft_class_outputs_of_tx(&[0xC0u8; 32])
            .unwrap()
            .is_empty());

        let key = keys::encode_mnft_class_outpoint_key(&next, 3);
        store
            .put_cf(store.cf_object_outpoints(), &key, b"")
            .unwrap();
        let err = store.list_mnft_class_outputs_of_tx(&next).unwrap_err();
        assert!(err.to_string().contains("empty mnft class id"), "{err}");
    }

    #[test]
    fn test_get_mnft_token_ids_by_outpoints_batch_fails_on_empty_value() {
        let (_dir, store) = test_store();
        let tx_a = [0xC1u8; 32];
        let key = keys::encode_mnft_token_outpoint_key(&tx_a, 4);
        store
            .put_cf(store.cf_object_outpoints(), &key, b"")
            .unwrap();

        let mnft_outpoints: Vec<(&[u8], i16)> = vec![(&tx_a, 4)];
        let err = store
            .get_mnft_token_ids_by_outpoints_batch(&mnft_outpoints)
            .unwrap_err();
        assert!(err
            .to_string()
            .contains("empty mnft token id in get_mnft_token_ids_by_outpoints_batch"));
    }

    #[test]
    fn test_get_live_mnft_token_outpoints_by_token_ids_prefers_live_cells() {
        let (_dir, store) = test_store();
        let token_id = vec![0x71u8; 28];
        let old_tx = vec![0x81u8; 32];
        let live_tx = vec![0x82u8; 32];
        let old_idx = 1i16;
        let live_idx = 2i16;

        let mut batch = StoreBatch::new(&store);
        batch.put_mnft_token_outpoint(&old_tx, old_idx, &token_id);
        batch.put_mnft_token_outpoint(&live_tx, live_idx, &token_id);
        batch.put_cell(
            &live_tx,
            live_idx,
            &crate::types::LiveCellInfo {
                capacity: 100_00000000,
                lock_code_hash: [0x02; 32],
                lock_hash_type: 1,
                lock_args: vec![],
                type_code_hash: Some([0x04; 32]),
                type_hash_type: Some(1),
                type_args: Some(token_id.clone()),
                data_size: 0,
                udt_amount: None,
                data_hash: None,
            },
            10,
        );
        batch.commit().unwrap();

        let outpoints = store
            .get_live_mnft_token_outpoints_by_token_ids(std::slice::from_ref(&token_id), &store)
            .unwrap();
        let (tx_hash, output_index) = outpoints.get(&token_id).unwrap();
        assert_eq!(tx_hash, &live_tx);
        assert_eq!(*output_index, live_idx);
    }

    /// A live m-NFT token cell at `tx_hash:index`.
    fn put_live_token(batch: &mut StoreBatch, tx_hash: &[u8], index: i16, token_id: &[u8]) {
        batch.put_mnft_token_outpoint(tx_hash, index, token_id);
        batch.put_cell(
            tx_hash,
            index,
            &crate::types::LiveCellInfo {
                capacity: 100_00000000,
                lock_code_hash: [0x02; 32],
                lock_hash_type: 1,
                lock_args: vec![],
                type_code_hash: Some([0x04; 32]),
                type_hash_type: Some(1),
                type_args: Some(token_id.to_vec()),
                data_size: 0,
                udt_amount: None,
                data_hash: None,
            },
            10,
        );
    }

    /// Re-sync round E, round 3, H1: of an id's two live out points the read
    /// answers the one created last (block, transaction index, output index),
    /// in both key orders, and reads on past the first id's answer: the other
    /// asked id, whose out point sorts after, is answered too.
    #[test]
    fn two_live_out_points_of_one_token_id_answer_the_last_created() {
        let token_id = vec![0x71u8; 28];
        let other_id = vec![0x72u8; 28];
        for (earlier_tx, later_tx) in [([0x81u8; 32], [0x82u8; 32]), ([0x82; 32], [0x81; 32])] {
            for (earlier_at, later_at) in [((10i64, 1i32), (11i64, 0i32)), ((10, 1), (10, 2))] {
                let (_dir, store) = test_store();
                let mut batch = StoreBatch::new(&store);
                put_live_token(&mut batch, &earlier_tx, 1, &token_id);
                put_live_token(&mut batch, &later_tx, 1, &token_id);
                batch.put_tx_hash_map(&earlier_tx, earlier_at.0, earlier_at.1);
                batch.put_tx_hash_map(&later_tx, later_at.0, later_at.1);
                put_live_token(&mut batch, &[0x90; 32], 0, &other_id);
                batch.commit().unwrap();
                let answered = store
                    .get_live_mnft_token_outpoints_by_token_ids(
                        &[token_id.clone(), other_id.clone()],
                        &store,
                    )
                    .unwrap();
                assert_eq!(
                    answered.get(&token_id),
                    Some(&(later_tx.to_vec(), 1)),
                    "earlier {earlier_at:?}, later {later_at:?}"
                );
                assert_eq!(answered.get(&other_id), Some(&(vec![0x90; 32], 0)));
            }
        }
        // Two outputs of one transaction: the higher output index.
        let (_dir, store) = test_store();
        let mut batch = StoreBatch::new(&store);
        put_live_token(&mut batch, &[0x83; 32], 1, &token_id);
        put_live_token(&mut batch, &[0x83; 32], 2, &token_id);
        batch.put_tx_hash_map(&[0x83; 32], 12, 1);
        batch.commit().unwrap();
        let answered = store
            .get_live_mnft_token_outpoints_by_token_ids(std::slice::from_ref(&token_id), &store)
            .unwrap();
        assert_eq!(answered.get(&token_id), Some(&(vec![0x83; 32], 2)));
    }

    /// Re-sync round E, round 3, H1: a live out point whose transaction has
    /// no location, among two of one id, is the store contradicting itself:
    /// an error naming the out point and the id.
    #[test]
    fn a_live_token_out_point_with_no_transaction_location_is_an_error() {
        let token_id = vec![0x73u8; 28];
        let (_dir, store) = test_store();
        let mut batch = StoreBatch::new(&store);
        put_live_token(&mut batch, &[0x84; 32], 1, &token_id);
        put_live_token(&mut batch, &[0x85; 32], 1, &token_id);
        batch.put_tx_hash_map(&[0x84; 32], 10, 1);
        batch.commit().unwrap();
        let error = store
            .get_live_mnft_token_outpoints_by_token_ids(std::slice::from_ref(&token_id), &store)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!("0x{}:1", hex::encode([0x85u8; 32])))
                && error.contains(&hex::encode(&token_id))
                && error.contains("no transaction location"),
            "{error}"
        );
    }

    #[test]
    fn test_list_mnft_token_outpoints_by_token_id_returns_all_matches() {
        let (_dir, store) = test_store();
        let token_id = vec![0x91u8; 28];
        let tx_a = vec![0x81u8; 32];
        let tx_b = vec![0x82u8; 32];
        let tx_other = vec![0x83u8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_mnft_token_outpoint(&tx_a, 1, &token_id);
        batch.put_mnft_token_outpoint(&tx_b, 2, &token_id);
        batch.put_mnft_token_outpoint(&tx_other, 3, &[0x55u8; 28]);
        batch.commit().unwrap();

        let mut outpoints = store
            .list_mnft_token_outpoints_by_token_id(&token_id)
            .unwrap();
        outpoints.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

        assert_eq!(outpoints.len(), 2);
        assert_eq!(outpoints[0], (tx_a, 1));
        assert_eq!(outpoints[1], (tx_b, 2));
    }
}
