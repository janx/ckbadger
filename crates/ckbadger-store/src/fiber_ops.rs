//! Fiber channel query operations.

use crate::keys;
use crate::store::*;
use crate::types::*;

impl CkbadgerStore {
    /// Get a Fiber channel by its channel_id (32-byte blake2b hash).
    pub fn get_fiber_channel(&self, channel_id: &[u8]) -> anyhow::Result<Option<FiberChannel>> {
        match self.get_cf(self.cf_fiber_channels(), channel_id)? {
            Some(value) => {
                let channel: FiberChannel = bincode::deserialize(&value).map_err(|e| {
                    anyhow::anyhow!(
                        "failed to deserialize FiberChannel: channel_id=0x{}, error={}",
                        crate::bytes_to_hex(channel_id),
                        e
                    )
                })?;
                Ok(Some(channel))
            }
            None => Ok(None),
        }
    }

    /// The channel that tracked the commitment cell at
    /// `commitment_tx_hash:commitment_index` (`None`: the cell was never
    /// tracked — an ordinary cell). A spend does not remove the row.
    pub fn get_fiber_channel_id_by_commitment(
        &self,
        commitment_tx_hash: &[u8],
        commitment_index: u32,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        self.get_cf(
            self.cf_fiber_channel_by_commitment(),
            &keys::encode_fiber_outpoint(commitment_tx_hash, commitment_index),
        )
    }

    /// Every commitment cell of the transaction `tx_hash` a channel tracked,
    /// as `(output index, channel id)` in output order: one prefix seek of the
    /// commitment index (its key is the cell's out point, the transaction hash
    /// first). A transaction makes at most one tracked commitment cell (its
    /// first commitment output, when its first tracked Fiber input is a
    /// channel's), so this is empty or one row on a store the indexer wrote.
    pub fn fiber_commitments_tracked_in_tx(
        &self,
        tx_hash: &[u8],
    ) -> anyhow::Result<Vec<(u32, Vec<u8>)>> {
        anyhow::ensure!(
            tx_hash.len() == 32,
            "fiber_channel_by_commitment: a transaction hash of {} bytes",
            tx_hash.len()
        );
        self.prefix_iterator_cf(self.cf_fiber_channel_by_commitment(), tx_hash)
            .map(|row| {
                let (key, value) = row?;
                anyhow::ensure!(
                    key.len() == keys::FIBER_OUTPOINT_SIZE,
                    "fiber_channel_by_commitment: a key of {} bytes (expected {})",
                    key.len(),
                    keys::FIBER_OUTPOINT_SIZE
                );
                Ok((keys::decode_fiber_outpoint(&key).1, value.to_vec()))
            })
            .collect()
    }

    /// List Fiber channels with optional state filter, ordered by channel_id.
    ///
    /// `cursor` is the last channel_id seen (exclusive start for next page).
    pub fn list_fiber_channels(
        &self,
        limit: usize,
        cursor: Option<&[u8]>,
        state_filter: Option<FiberChannelState>,
    ) -> anyhow::Result<Vec<(Vec<u8>, FiberChannel)>> {
        if limit == 0 {
            return Ok(Vec::new());
        }

        let cf = self.cf_fiber_channels();
        let iter = match cursor {
            Some(last_key) => {
                // Start after the cursor key by appending 0xFF
                let mut seek_key = last_key.to_vec();
                seek_key.push(0xFF);
                self.iterator_cf(
                    cf,
                    rocksdb::IteratorMode::From(&seek_key, rocksdb::Direction::Forward),
                )
            }
            None => self.iterator_cf(cf, rocksdb::IteratorMode::Start),
        };

        let mut results = Vec::new();
        for item in iter {
            let (key, value) =
                item.map_err(|e| anyhow::anyhow!("failed to iterate fiber_channels: {}", e))?;
            if key.len() != keys::FIBER_CHANNEL_KEY_SIZE {
                continue;
            }

            let channel: FiberChannel = bincode::deserialize(&value).map_err(|e| {
                anyhow::anyhow!(
                    "failed to deserialize FiberChannel in list: key=0x{}, error={}",
                    crate::bytes_to_hex(&key),
                    e
                )
            })?;

            if let Some(filter) = state_filter {
                if channel.state != filter {
                    continue;
                }
            }

            results.push((key.to_vec(), channel));
            if results.len() >= limit {
                break;
            }
        }

        Ok(results)
    }

    /// List Fiber channels for a given address (lock_hash).
    ///
    /// Scans CF_ADDR_FIBER_CHANNELS by lock_hash prefix, then fetches
    /// each channel from CF_FIBER_CHANNELS.
    pub fn list_addr_fiber_channels(
        &self,
        lock_hash: &[u8],
        limit: usize,
    ) -> anyhow::Result<Vec<(Vec<u8>, FiberChannel)>> {
        if limit == 0 || lock_hash.len() < 32 {
            return Ok(Vec::new());
        }

        let prefix = &lock_hash[..32];
        let iter = self.prefix_iterator_cf(self.cf_addr_fiber_channels(), prefix);

        let mut results = Vec::new();
        for item in iter {
            let (key, _value) = item.map_err(|e| {
                anyhow::anyhow!(
                    "failed to iterate addr_fiber_channels: lock_hash=0x{}, error={}",
                    crate::bytes_to_hex(lock_hash),
                    e
                )
            })?;
            if key.len() < keys::ADDR_FIBER_CHANNEL_KEY_SIZE {
                continue;
            }

            let (_lock, channel_id) = keys::decode_addr_fiber_channel_key(&key);

            match self.get_fiber_channel(channel_id)? {
                Some(channel) => {
                    results.push((channel_id.to_vec(), channel));
                    if results.len() >= limit {
                        break;
                    }
                }
                None => {
                    // Index entry without corresponding channel data — skip.
                    continue;
                }
            }
        }

        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::StoreBatch;
    use tempfile::TempDir;

    fn make_channel(
        funding_tx_hash: &[u8],
        output_index: u32,
        state: FiberChannelState,
        capacity: u64,
    ) -> FiberChannel {
        FiberChannel {
            funding_tx_hash: funding_tx_hash.to_vec(),
            funding_output_index: output_index,
            state,
            capacity,
            udt_type_hash: None,
            udt_amount: None,
            open_block: 100,
            open_timestamp: 1_700_000_000,
            close_tx_hash: None,
            close_block: None,
            close_timestamp: None,
            commitment_tx_hash: None,
            commitment_output_index: None,
            delay_epoch: None,
            settlement_tx_hash: None,
            settlement_block: None,
            settlement_timestamp: None,
            participants: vec![vec![0xAA; 32], vec![0xBB; 32]],
            funding_lock_args: vec![0xCC; 20],
        }
    }

    #[test]
    fn test_get_fiber_channel_not_found() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let result = store.get_fiber_channel(&[0x11; 32]).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_put_and_get_fiber_channel() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let tx_hash = [0x10; 32];
        let channel_id = crate::keys::encode_fiber_channel_id(&tx_hash, 0);
        let channel = make_channel(&tx_hash, 0, FiberChannelState::Open, 500_00000000);

        let mut batch = StoreBatch::new(&store);
        batch.put_fiber_channel(&channel_id, &channel);
        batch.commit().unwrap();

        let loaded = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(loaded.state, FiberChannelState::Open);
        assert_eq!(loaded.capacity, 500_00000000);
        assert_eq!(loaded.funding_tx_hash, tx_hash.to_vec());
    }

    #[test]
    fn test_list_fiber_channels_with_state_filter() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let mut batch = StoreBatch::new(&store);

        let tx1 = [0x01; 32];
        let id1 = crate::keys::encode_fiber_channel_id(&tx1, 0);
        let ch1 = make_channel(&tx1, 0, FiberChannelState::Open, 100_00000000);
        batch.put_fiber_channel(&id1, &ch1);

        let tx2 = [0x02; 32];
        let id2 = crate::keys::encode_fiber_channel_id(&tx2, 0);
        let ch2 = make_channel(
            &tx2,
            0,
            FiberChannelState::CooperativelyClosed,
            200_00000000,
        );
        batch.put_fiber_channel(&id2, &ch2);

        batch.commit().unwrap();

        // No filter: should return both
        let all = store.list_fiber_channels(10, None, None).unwrap();
        assert_eq!(all.len(), 2);

        // Filter Open
        let open = store
            .list_fiber_channels(10, None, Some(FiberChannelState::Open))
            .unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].1.state, FiberChannelState::Open);

        // Filter CooperativelyClosed
        let closed = store
            .list_fiber_channels(10, None, Some(FiberChannelState::CooperativelyClosed))
            .unwrap();
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].1.state, FiberChannelState::CooperativelyClosed);
    }

    #[test]
    fn test_list_addr_fiber_channels() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let lock_hash = [0xAA; 32];
        let tx_hash = [0x10; 32];
        let channel_id = crate::keys::encode_fiber_channel_id(&tx_hash, 0);
        let channel = make_channel(&tx_hash, 0, FiberChannelState::Open, 300_00000000);

        let mut batch = StoreBatch::new(&store);
        batch.put_fiber_channel(&channel_id, &channel);
        batch.put_addr_fiber_channel(&lock_hash, &channel_id);
        batch.commit().unwrap();

        let results = store.list_addr_fiber_channels(&lock_hash, 10).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0, channel_id);
        assert_eq!(results[0].1.capacity, 300_00000000);

        // Different lock_hash should return empty
        let other = [0xBB; 32];
        let empty = store.list_addr_fiber_channels(&other, 10).unwrap();
        assert!(empty.is_empty());
    }

    /// The commitment index is keyed by the commitment cell's out point
    /// (36 bytes), not by its args: two cells with equal args are two rows
    /// (re-pinned in re-sync round B: it was keyed by a 32-byte hash).
    #[test]
    fn test_fiber_channel_by_commitment_lookup() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let commitment_tx = [0xDD; 32];
        let channel_id = [0xEE; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_fiber_channel_by_commitment(&commitment_tx, 1, &channel_id);
        batch.commit().unwrap();

        let result = store
            .get_fiber_channel_id_by_commitment(&commitment_tx, 1)
            .unwrap()
            .unwrap();
        assert_eq!(result, channel_id.to_vec());
        let rows: Vec<_> = store
            .iterator_cf(
                store.cf_fiber_channel_by_commitment(),
                rocksdb::IteratorMode::Start,
            )
            .map(|row| row.unwrap().0.to_vec())
            .collect();
        assert_eq!(
            rows,
            vec![crate::keys::encode_fiber_outpoint(&commitment_tx, 1)]
        );

        // Another output of the same transaction, and another transaction.
        assert!(store
            .get_fiber_channel_id_by_commitment(&commitment_tx, 0)
            .unwrap()
            .is_none());
        assert!(store
            .get_fiber_channel_id_by_commitment(&[0xFF; 32], 1)
            .unwrap()
            .is_none());
    }

    /// Re-sync round B, round 2 (R6): a transaction's tracked commitment
    /// cells, by one prefix seek of the index, and no other transaction's
    /// (the neighbours on either side of its hash are not read).
    #[test]
    fn a_transactions_tracked_commitment_cells_are_read_by_its_hash() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let mut batch = StoreBatch::new(&store);
        batch.put_fiber_channel_by_commitment(&[0xDC; 32], 0, &[0x01; 32]);
        batch.put_fiber_channel_by_commitment(&[0xDD; 32], 2, &[0x02; 32]);
        batch.put_fiber_channel_by_commitment(&[0xDE; 32], 0, &[0x03; 32]);
        batch.commit().unwrap();

        assert_eq!(
            store.fiber_commitments_tracked_in_tx(&[0xDD; 32]).unwrap(),
            vec![(2, vec![0x02; 32])]
        );
        assert!(store
            .fiber_commitments_tracked_in_tx(&[0xDB; 32])
            .unwrap()
            .is_empty());
        assert!(store.fiber_commitments_tracked_in_tx(&[0xDD; 31]).is_err());
    }

    #[test]
    fn test_store_batch_fiber_channel_view_reads_own_writes() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let tx_hash = [0x10; 32];
        let channel_id = crate::keys::encode_fiber_channel_id(&tx_hash, 0);
        let mut channel = make_channel(&tx_hash, 0, FiberChannelState::Open, 100_00000000);

        let mut batch = StoreBatch::new(&store);
        assert!(batch.get_fiber_channel(&channel_id).unwrap().is_none());

        batch.put_fiber_channel(&channel_id, &channel);
        assert_eq!(
            batch.get_fiber_channel(&channel_id).unwrap().unwrap().state,
            FiberChannelState::Open
        );

        channel.state = FiberChannelState::CooperativelyClosed;
        batch.put_fiber_channel(&channel_id, &channel);
        assert_eq!(
            batch.get_fiber_channel(&channel_id).unwrap().unwrap().state,
            FiberChannelState::CooperativelyClosed
        );
        batch.commit().unwrap();
        assert_eq!(
            store.get_fiber_channel(&channel_id).unwrap().unwrap().state,
            FiberChannelState::CooperativelyClosed
        );
    }

    /// A rotation tracks the new commitment cell and leaves the spent one's
    /// row (re-sync round B: a cell is spent once; the row resolves the
    /// history of an activity that names it), both read back through the
    /// batch before and after the commit. Re-pinned: the rotation deleted
    /// the old row, by a helper that is gone (no writer deletes a row now).
    #[test]
    fn test_store_batch_commitment_view_reads_own_rotation() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let channel_id = [0xEE; 32];
        let old_tx = [0xD1; 32];
        let new_tx = [0xD2; 32];
        let mut batch = StoreBatch::new(&store);

        batch.put_fiber_channel_by_commitment(&old_tx, 0, &channel_id);
        assert_eq!(
            batch
                .get_fiber_channel_id_by_commitment(&old_tx, 0)
                .unwrap()
                .unwrap(),
            channel_id
        );

        batch.put_fiber_channel_by_commitment(&new_tx, 0, &channel_id);
        for tx in [old_tx, new_tx] {
            assert_eq!(
                batch
                    .get_fiber_channel_id_by_commitment(&tx, 0)
                    .unwrap()
                    .unwrap(),
                channel_id
            );
        }

        batch.commit().unwrap();
        for tx in [old_tx, new_tx] {
            assert_eq!(
                store
                    .get_fiber_channel_id_by_commitment(&tx, 0)
                    .unwrap()
                    .unwrap(),
                channel_id
            );
        }
    }

    #[test]
    fn test_list_fiber_channels_limit_zero() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let results = store.list_fiber_channels(0, None, None).unwrap();
        assert!(results.is_empty());
    }
}
