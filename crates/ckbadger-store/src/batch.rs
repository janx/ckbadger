//! WriteBatch builder for atomic multi-CF writes.

use rocksdb::{ColumnFamily, WriteBatch};
use std::collections::HashMap;

use ckbadger_common::TokenBalance;

use crate::block_overlay::{JournalStats, SharedBlockOverlay};
use crate::keys;
use crate::store::{cf_spec, CkbadgerStore, OutsideWriter, RollbackClass, StoreWriteIntent};
use crate::types::*;

/// How many keys one append-only existence probe reads at a time.
///
/// The probe materialises the existing value of every key it asks for, so an
/// unchunked probe over a replay window (14,000-17,000 cell payloads) would
/// hold all of them at once. One `multi_get` per chunk keeps the batched-read
/// win with bounded peak memory.
const APPEND_PROBE_CHUNK_KEYS: usize = 4_096;

#[derive(Debug)]
struct AppendBatchOp {
    cf_name: &'static str,
    key: Vec<u8>,
    value: Option<Vec<u8>>,
}

use crate::bytes_to_hex;

/// Accumulates writes across all CFs and commits atomically.
pub struct StoreBatch<'a> {
    store: &'a CkbadgerStore,
    batch: WriteBatch,
    append_ops: Vec<AppendBatchOp>,
    pending_dao_deposits: HashMap<Vec<u8>, DaoDepositCacheEntry>,
    /// Transaction-local Fiber channel view. Reads must consult this view
    /// before committed RocksDB so lifecycle transitions in one atomic batch
    /// observe earlier writes. A batch only ever writes a channel row; only a
    /// rollback (the block journal) removes one.
    pending_fiber_channels: HashMap<Vec<u8>, FiberChannel>,
    /// Transaction-local commitment index (commitment out point → channel),
    /// read before committed RocksDB like `pending_fiber_channels`. Rows are
    /// only ever added: a commitment cell is tracked once and never untracked
    /// (only a rollback, the block journal, removes a row).
    pending_fiber_channel_by_commitment: HashMap<Vec<u8>, Vec<u8>>,
    /// A journaled batch routes every write to a `Journal`-class domain CF into
    /// the live batch's block overlay instead of its own `WriteBatch`.
    journal: Option<Journal>,
    /// The first write of this unjournaled batch the journal discipline
    /// refused (`CkbadgerStore::check_unjournaled_write`); `commit` returns
    /// it and writes nothing.
    discipline_error: Option<anyhow::Error>,
    /// The writer of this unjournaled batch ([`Self::outside_journal`]): the
    /// journal discipline admits its writes where an `OUTSIDE_JOURNAL` entry
    /// names it.
    writer: Option<OutsideWriter>,
}

/// The journaled side of a [`StoreBatch`]: the shared overlay, which
/// sub-batch this is, and the block the current writes belong to.
struct Journal {
    overlay: SharedBlockOverlay,
    origin: u32,
    block: Option<i64>,
    /// The first error a routed write raised; `commit` and `stage_journal`
    /// return it (the typed writers cannot).
    error: Option<anyhow::Error>,
}

/// A [`StoreBatch`] whose writes belong to one block. Created by
/// [`StoreBatch::at`]; restores the previous block scope when dropped.
pub struct BlockScope<'b, 'a> {
    batch: &'b mut StoreBatch<'a>,
    previous: Option<i64>,
}

impl<'a> std::ops::Deref for BlockScope<'_, 'a> {
    type Target = StoreBatch<'a>;
    fn deref(&self) -> &Self::Target {
        self.batch
    }
}

impl std::ops::DerefMut for BlockScope<'_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.batch
    }
}

impl Drop for BlockScope<'_, '_> {
    fn drop(&mut self) {
        if let Some(journal) = self.batch.journal.as_mut() {
            journal.block = self.previous;
        }
    }
}

impl<'a> StoreBatch<'a> {
    pub fn new(store: &'a CkbadgerStore) -> Self {
        Self {
            store,
            batch: WriteBatch::default(),
            append_ops: Vec::new(),
            pending_dao_deposits: HashMap::new(),
            pending_fiber_channels: HashMap::new(),
            pending_fiber_channel_by_commitment: HashMap::new(),
            journal: None,
            discipline_error: None,
            writer: None,
        }
    }

    /// An unjournaled batch of `writer`: its writes to a whole column family
    /// that `OUTSIDE_JOURNAL` reserves for `writer` (label import's CFs, the
    /// derived aggregates) pass the journal discipline; any other batch's are
    /// refused.
    pub fn outside_journal(store: &'a CkbadgerStore, writer: OutsideWriter) -> Self {
        let mut batch = Self::new(store);
        batch.writer = Some(writer);
        batch
    }

    /// A domain batch of a live write: its writes to `Journal`-class CFs go
    /// into `overlay` (which journals them per block and stages each key once
    /// in [`Self::stage_journal`]); `origin` tells the overlay which of the
    /// live batch's sub-batches wrote a key.
    pub fn journaled(store: &'a CkbadgerStore, overlay: &SharedBlockOverlay, origin: u32) -> Self {
        let mut batch = Self::new(store);
        batch.journal = Some(Journal {
            overlay: overlay.clone(),
            origin,
            block: None,
            error: None,
        });
        batch
    }

    /// The writes made through the returned scope belong to `block`. On an
    /// unjournaled batch this is only a reborrow.
    pub fn at(&mut self, block: i64) -> BlockScope<'_, 'a> {
        let previous = self
            .journal
            .as_mut()
            .and_then(|journal| journal.block.replace(block));
        BlockScope {
            batch: self,
            previous,
        }
    }

    /// Whether this batch routes its `Journal`-class writes into an overlay.
    pub fn is_journaled(&self) -> bool {
        self.journal.is_some()
    }

    /// The current value of a stats key as this batch sees it.
    ///
    /// On a journaled batch whose stats CF is `Journal`-class this is the
    /// block overlay's value: the live batch's latest write of the key (from
    /// any of its sub-batches, as of the last block that wrote it), else the
    /// committed value. A writer that applies one block's deltas on top of
    /// the previous block's row reads it here. On an unjournaled batch it is
    /// the committed value only: such a batch must not read back a key it
    /// already wrote.
    pub fn get_stats(&self, key: &[u8]) -> anyhow::Result<Option<Vec<u8>>> {
        let Some(prefix) = key.first().copied() else {
            anyhow::bail!("empty stats key");
        };
        self.get_current(CkbadgerStore::stats_cf_name_by_prefix(prefix)?, key)
    }

    /// The current value of `key` in the domain column family `cf_name` as
    /// this batch sees it: on a journaled batch the block overlay's value
    /// (the live batch's latest write of the key from any of its sub-batches,
    /// else the committed value); on an unjournaled batch the committed value
    /// only, so such a batch must not read back a key it already wrote.
    ///
    /// A journaled batch cannot read back its writes to a column family that
    /// is not `Journal`-class (they bypass the overlay), so asking for one is
    /// an error rather than a stale committed value.
    pub fn get_current(&self, cf_name: &str, key: &[u8]) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(self
            .get_current_many(cf_name, std::slice::from_ref(&key.to_vec()))?
            .pop()
            .expect("one key in, one value out"))
    }

    /// [`Self::get_current`] for many keys of one column family, with one
    /// `multi_get` for the committed values; values in `keys` order.
    pub fn get_current_many(
        &self,
        cf_name: &str,
        keys: &[Vec<u8>],
    ) -> anyhow::Result<Vec<Option<Vec<u8>>>> {
        if !self.store.has_cf(cf_name) {
            anyhow::bail!("CF '{cf_name}' is not available in this store batch");
        }
        let Some(journal) = self.journal.as_ref() else {
            let handle = self.store.cf(cf_name);
            return self
                .store
                .multi_get_cf(keys.iter().map(|key| (handle, key.as_slice())).collect())
                .into_iter()
                .zip(keys)
                .map(|(value, key)| {
                    value.map_err(|e| {
                        anyhow::anyhow!(
                            "batch read cf={cf_name} key=0x{}: {e}",
                            crate::bytes_to_hex(key)
                        )
                    })
                })
                .collect();
        };
        if !cf_spec(cf_name).is_some_and(|spec| spec.rollback_class == RollbackClass::Journal) {
            anyhow::bail!(
                "a journaled batch reads back only Journal-class CFs through its overlay; \
                 cf={cf_name} is not one"
            );
        }
        journal.overlay.with(|overlay| {
            overlay.prefetch(self.store, cf_name, keys)?;
            keys.iter()
                .map(|key| overlay.current(self.store, cf_name, key))
                .collect()
        })
    }

    /// Stage the overlay's final values and journal entries into this batch.
    /// Call once, on the batch that commits, after every sub-batch's writes.
    pub fn stage_journal(
        &mut self,
        next_seq: &mut dyn FnMut(i64) -> anyhow::Result<u64>,
    ) -> anyhow::Result<JournalStats> {
        let Some(journal) = self.journal.as_mut() else {
            anyhow::bail!("stage_journal on a batch that is not journaled");
        };
        if let Some(error) = journal.error.take() {
            return Err(error);
        }
        let overlay = journal.overlay.clone();
        self.stage_overlay(&overlay, next_seq)
    }

    /// Stage `overlay`'s final values and journal entries into this batch.
    /// The store this batch commits to.
    pub fn store(&self) -> &'a CkbadgerStore {
        self.store
    }

    pub fn stage_overlay(
        &mut self,
        overlay: &SharedBlockOverlay,
        next_seq: &mut dyn FnMut(i64) -> anyhow::Result<u64>,
    ) -> anyhow::Result<JournalStats> {
        overlay.with(|overlay| overlay.finish(self.store, &mut self.batch, next_seq))
    }

    /// Route a write into the overlay when this batch is journaled and `cf`
    /// is a `Journal`-class CF. Returns false when the caller must write it
    /// to the `WriteBatch` itself.
    fn route_to_journal(&mut self, cf: &ColumnFamily, key: &[u8], value: Option<&[u8]>) -> bool {
        let Some(journal) = self.journal.as_mut() else {
            return false;
        };
        let name = match self.store.cf_name_for_handle(cf) {
            Ok(name) => name,
            Err(error) => {
                journal.error.get_or_insert(error);
                return true;
            }
        };
        let journaled =
            cf_spec(name).is_some_and(|spec| spec.rollback_class == RollbackClass::Journal);
        // A never-journaled whole column family admits only the writer its
        // entry names (`script_info`: label import, L N1), never a block's
        // batch: the write is refused at commit, the column family named.
        if let Some(entry) = crate::store::outside_journal_entry(name, key)
            .filter(|entry| entry.never_journaled && entry.writer.is_some())
        {
            journal.error.get_or_insert(anyhow::anyhow!(
                "a block's batch wrote {name} key=0x{}, which no batch journals: OUTSIDE_JOURNAL \
                 admits only {:?} ({}) to write it",
                bytes_to_hex(key),
                entry.writer,
                entry.owner
            ));
            return true;
        }
        // A key that is never journaled goes straight into the commit.
        if !journaled || crate::block_overlay::is_outside_journal(name, key) {
            return false;
        }
        let (block, origin) = (journal.block, journal.origin);
        let result = journal
            .overlay
            .with(|overlay| overlay.write(block, name, key, value.map(<[u8]>::to_vec), origin));
        if let Err(error) = result {
            journal.error.get_or_insert(error);
        }
        true
    }

    /// Commit all accumulated writes atomically (WAL enabled, no fsync).
    pub fn commit(self) -> anyhow::Result<()> {
        self.commit_inner(false, false)
    }

    /// Commit with WAL disabled. Use during bulk sync where crash recovery
    /// re-syncs from the last committed block header.
    pub fn commit_no_wal(self) -> anyhow::Result<()> {
        self.commit_inner(true, false)
    }

    /// Commit atomically and fsync the WAL before returning (`WriteOptions::sync`).
    ///
    /// Used on the live-sync path for the append-only cell-payload batch, which
    /// must be durable *before* the domain batch that advances the recovery-trusted
    /// sync tip commits. Without this, an unclean shutdown can persist the domain
    /// tip while losing the append-only store's unsynced WAL, leaving live-cell
    /// markers pointing at missing payloads — a cross-store inconsistency that
    /// resume-from-tip cannot detect or repair.
    pub fn commit_synced(self) -> anyhow::Result<()> {
        self.commit_inner(false, true)
    }

    /// Get the number of operations in the batch.
    pub fn len(&self) -> usize {
        self.batch.len() + self.append_ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.batch.is_empty() && self.append_ops.is_empty()
    }

    /// Get the approximate size of the batch in bytes.
    pub fn size_in_bytes(&self) -> usize {
        self.batch.size_in_bytes()
    }

    /// Extract the inner domain `WriteBatch`, consuming the `StoreBatch`.
    ///
    /// Refused, with an error, for a batch whose writes a plain `WriteBatch`
    /// cannot carry: a journaled batch (its `Journal`-class writes and
    /// journal entries live in the block overlay), a batch the journal
    /// discipline refused, and a batch with append-only operations or
    /// pending DAO deposits.
    pub fn into_write_batch(self) -> anyhow::Result<WriteBatch> {
        if self.journal.is_some() {
            anyhow::bail!(
                "StoreBatch::into_write_batch on a journaled batch: its Journal-class writes and \
                 journal entries live in the block overlay, which a plain WriteBatch would drop"
            );
        }
        if let Some(error) = self.discipline_error {
            return Err(error);
        }
        anyhow::ensure!(
            self.append_ops.is_empty(),
            "StoreBatch::into_write_batch: cannot extract WriteBatch when append_ops is non-empty"
        );
        anyhow::ensure!(
            self.pending_dao_deposits.is_empty(),
            "StoreBatch::into_write_batch: cannot extract WriteBatch when pending_dao_deposits is non-empty"
        );
        Ok(self.batch)
    }

    /// Merge another `StoreBatch` into this one.
    ///
    /// Both batches must reference the same `CkbadgerStore` instance.
    /// After merging, `other` is consumed and all its operations are
    /// appended to `self`.
    ///
    /// The domain `WriteBatch` is merged at the byte level using
    /// RocksDB's serialized representation (`data()` / `from_data()`).
    /// Append-only ops and pending DAO deposits are merged by extending
    /// the corresponding collections.
    // NOTE: This relies on the RocksDB WriteBatch internal wire format:
    // [0..8] sequence number (u64 LE), [8..12] entry count (u32 LE), [12..] operations.
    // Validated against rust-rocksdb 0.22.x / RocksDB 9.x. If upgrading RocksDB,
    // verify this format hasn't changed.
    pub fn merge_from(&mut self, other: StoreBatch<'a>) {
        assert!(
            std::ptr::eq(self.store, other.store),
            "StoreBatch::merge_from: both batches must reference the same CkbadgerStore"
        );

        // Merge domain WriteBatch via raw byte-level concatenation.
        //
        // WriteBatch wire format (little-endian):
        //   [0..8]   sequence number (u64)
        //   [8..12]  operation count (u32)
        //   [12..]   serialized operations
        //
        // We keep self's sequence, sum the counts, and concatenate ops.
        if !other.batch.is_empty() {
            let self_data = self.batch.data();
            let other_data = other.batch.data();

            let self_count = u32::from_le_bytes(
                self_data[8..12]
                    .try_into()
                    .expect("WriteBatch header must be at least 12 bytes"),
            );
            let other_count = u32::from_le_bytes(
                other_data[8..12]
                    .try_into()
                    .expect("WriteBatch header must be at least 12 bytes"),
            );
            let total_count = self_count.checked_add(other_count).expect(
                "StoreBatch::merge_from: operation count overflow merging WriteBatch entries",
            );

            let mut merged = Vec::with_capacity(self_data.len() + other_data.len() - 12);
            merged.extend_from_slice(&self_data[..8]); // sequence from self
            merged.extend_from_slice(&total_count.to_le_bytes()); // combined count
            merged.extend_from_slice(&self_data[12..]); // ops from self
            merged.extend_from_slice(&other_data[12..]); // ops from other

            self.batch = WriteBatch::from_data(&merged);
        }

        // Merge append-only ops.
        self.append_ops.extend(other.append_ops);

        // Merge pending DAO deposits (other's entries win on conflict,
        // preserving last-write-wins within a batch merge sequence).
        self.pending_dao_deposits.extend(other.pending_dao_deposits);

        // Preserve the same last-write-wins order for transaction-local Fiber
        // state when domain batches are merged before the atomic commit.
        self.pending_fiber_channels
            .extend(other.pending_fiber_channels);
        self.pending_fiber_channel_by_commitment
            .extend(other.pending_fiber_channel_by_commitment);

        if let Some(error) = other.discipline_error {
            self.discipline_error.get_or_insert(error);
        }
        if let Some(error) = other.journal.and_then(|journal| journal.error) {
            match self.journal.as_mut() {
                Some(journal) => {
                    journal.error.get_or_insert(error);
                }
                None => panic!("StoreBatch::merge_from: journaled batch merged into an unjournaled one: {error:#}"),
            }
        }
    }

    fn commit_inner(mut self, no_wal: bool, sync: bool) -> anyhow::Result<()> {
        if let Some(error) = self.discipline_error.take() {
            return Err(error);
        }
        if let Some(journal) = self.journal.as_mut() {
            if let Some(error) = journal.error.take() {
                return Err(error);
            }
            if !journal.overlay.with(|overlay| overlay.is_finished()) {
                anyhow::bail!(
                    "journaled batch committed before its block overlay was staged (stage_journal)"
                );
            }
        }
        debug_assert!(
            !(no_wal && sync),
            "commit_inner: no_wal and sync are mutually exclusive"
        );
        if self.store.is_append_only_store() {
            let intent = if self.store.is_bulk_sync_mode() {
                StoreWriteIntent::BulkSyncAppendValidated
            } else {
                StoreWriteIntent::AppendValidated
            };
            // Bulk sync is constrained to fresh-db rebuilds; skip per-key existence
            // probes to avoid read-before-write overhead on the hot append path.
            let skip_existing_probe = matches!(intent, StoreWriteIntent::BulkSyncAppendValidated);
            let mut seen_ops: HashMap<(&'static str, Vec<u8>), usize> = HashMap::new();
            for (idx, op) in self.append_ops.iter().enumerate() {
                let dedupe_key = (op.cf_name, op.key.clone());
                if let Some(first_idx) = seen_ops.insert(dedupe_key, idx) {
                    anyhow::bail!(
                        "append-only batch duplicate key blocked: cf={}, key=0x{}, first_op_index={}, second_op_index={}",
                        op.cf_name,
                        bytes_to_hex(&op.key),
                        first_idx,
                        idx
                    );
                }
            }

            // Existence probe for the replay-idempotency rule, as batched reads
            // instead of a point read per key. During the 2026-09-22 catch-up
            // this was 14,000-17,000 `get_cf` calls per batch against the 111 GB
            // append-only store, inside the commit window. The rule itself is
            // unchanged: same value skips, different value bails. Bulk sync is
            // constrained to fresh-db rebuilds and skips the probe entirely.
            //
            // Chunked so peak memory is bounded by the chunk rather than by the
            // batch: a replay window's worth of existing cell payloads would
            // otherwise all be materialised at once.
            let put_ops: Vec<&AppendBatchOp> = if skip_existing_probe {
                Vec::new()
            } else {
                self.append_ops
                    .iter()
                    .filter(|op| op.value.is_some())
                    .collect()
            };
            let mut probed: Vec<Option<Vec<u8>>> = Vec::with_capacity(put_ops.len());
            for chunk in put_ops.chunks(APPEND_PROBE_CHUNK_KEYS) {
                let probe_keys: Vec<(&ColumnFamily, &[u8])> = chunk
                    .iter()
                    .map(|op| (self.store.cf(op.cf_name), op.key.as_slice()))
                    .collect();
                for (result, op) in self.store.multi_get_cf(probe_keys).into_iter().zip(chunk) {
                    probed.push(result.map_err(|e| {
                        anyhow::anyhow!(
                            "append-only existence probe failed: cf={}, key=0x{}, error={}",
                            op.cf_name,
                            bytes_to_hex(&op.key),
                            e
                        )
                    })?);
                }
            }

            let mut filtered_batch = WriteBatch::default();
            let mut probe_index = 0usize;
            for op in self.append_ops.iter() {
                let cf = self.store.cf(op.cf_name);
                if let Some(value) = op.value.as_deref() {
                    let existing = if skip_existing_probe {
                        None
                    } else {
                        let existing = probed.get(probe_index).ok_or_else(|| {
                            anyhow::anyhow!(
                                "append-only existence probe result missing: cf={}, key=0x{}, index={}",
                                op.cf_name,
                                bytes_to_hex(&op.key),
                                probe_index
                            )
                        })?;
                        probe_index += 1;
                        existing.as_deref()
                    };
                    if let Some(existing) = existing {
                        if existing == value {
                            // Replay-safe idempotency: same key+value in append-only is already committed.
                            continue;
                        }
                        anyhow::bail!(
                            "append-only overwrite blocked: cf={}, key=0x{}, existing_len={}, new_len={}",
                            op.cf_name,
                            bytes_to_hex(&op.key),
                            existing.len(),
                            value.len()
                        );
                    }
                    filtered_batch.put_cf(cf, &op.key, value);
                } else {
                    self.store
                        .validate_append_delete_by_cf_name(op.cf_name, &op.key, intent)?;
                    filtered_batch.delete_cf(cf, &op.key);
                }
            }
            if no_wal {
                self.store
                    .write_batch_no_wal_with_intent(filtered_batch, intent)
            } else if sync {
                self.store
                    .write_batch_with_intent_synced(filtered_batch, intent)
            } else {
                self.store.write_batch_with_intent(filtered_batch, intent)
            }
        } else if no_wal {
            self.store
                .write_batch_no_wal_with_intent(self.batch, StoreWriteIntent::Normal)
        } else if sync {
            self.store
                .write_batch_with_intent_synced(self.batch, StoreWriteIntent::Normal)
        } else {
            // Every write of this batch passed the journal discipline when it
            // was staged (or went through the journal).
            self.store
                .write_batch_with_intent(self.batch, StoreWriteIntent::Normal)
        }
    }

    fn put_cf<K: AsRef<[u8]>, V: AsRef<[u8]>>(&mut self, cf: &ColumnFamily, key: K, value: V) {
        let key_ref = key.as_ref();
        let value_ref = value.as_ref();
        if self.store.is_append_only_store() {
            let cf_name = self
                .store
                .append_cf_name_for_handle(cf)
                .unwrap_or_else(|e| {
                    panic!(
                        "failed to resolve append-only CF in StoreBatch::put_cf: {}",
                        e
                    )
                });
            self.append_ops.push(AppendBatchOp {
                cf_name,
                key: key_ref.to_vec(),
                value: Some(value_ref.to_vec()),
            });
        } else if !self.route_to_journal(cf, key_ref, Some(value_ref)) {
            self.check_discipline(cf, key_ref);
            self.batch.put_cf(cf, key_ref, value_ref);
        }
    }

    /// An unjournaled batch's write to a domain CF under the journal
    /// discipline: a refusal is kept and fails the commit. (A journaled
    /// batch routes its `Journal`-class writes into the overlay instead.)
    fn check_discipline(&mut self, cf: &ColumnFamily, key: &[u8]) {
        // Bulk sync (and a store without the discipline) pays nothing per row:
        // the discipline is decided before any handle-to-name lookup.
        if self.journal.is_some()
            || self.discipline_error.is_some()
            || !self.store.journal_discipline_applies()
        {
            return;
        }
        let checked = self
            .store
            .cf_name_for_handle(cf)
            .and_then(|name| self.store.check_unjournaled_write(name, key, self.writer));
        if let Err(error) = checked {
            self.discipline_error = Some(error);
        }
    }

    /// Write a raw value into a named column family. Intended for bulk-build
    /// materialization paths that already know the encoded key/value bytes.
    pub fn put_raw_cf_by_name(
        &mut self,
        cf_name: &str,
        key: &[u8],
        value: &[u8],
    ) -> anyhow::Result<()> {
        if !self.store.has_cf(cf_name) {
            anyhow::bail!("CF '{}' is not available in this store batch", cf_name);
        }
        let cf = self.store.cf(cf_name);
        self.put_cf(cf, key, value);
        Ok(())
    }

    pub fn delete_raw_cf_by_name(&mut self, cf_name: &str, key: &[u8]) -> anyhow::Result<()> {
        if !self.store.has_cf(cf_name) {
            anyhow::bail!("CF '{}' is not available in this store batch", cf_name);
        }
        let cf = self.store.cf(cf_name);
        self.delete_cf(cf, key);
        Ok(())
    }

    /// Delete every key in `[start, end)` of one domain column family. The
    /// append-only store has no range deletes.
    pub fn delete_range_raw_cf_by_name(
        &mut self,
        cf_name: &str,
        start: &[u8],
        end: &[u8],
    ) -> anyhow::Result<()> {
        if !self.store.has_cf(cf_name) {
            anyhow::bail!("CF '{}' is not available in this store batch", cf_name);
        }
        if crate::store::is_append_only_cf_name(cf_name) || self.store.is_append_only_store() {
            anyhow::bail!("range delete refused on append-only CF '{}'", cf_name);
        }
        if self.journal.is_some()
            && cf_spec(cf_name).is_some_and(|spec| spec.rollback_class == RollbackClass::Journal)
        {
            anyhow::bail!(
                "range delete refused on Journal-class CF '{}' in a journaled batch: the journal needs every key",
                cf_name
            );
        }
        if self.journal.is_none() {
            self.store
                .check_unjournaled_range_delete(cf_name, start, end, self.writer)?;
        }
        let cf = self.store.cf(cf_name);
        self.batch.delete_range_cf(cf, start, end);
        Ok(())
    }

    fn delete_cf<K: AsRef<[u8]>>(&mut self, cf: &ColumnFamily, key: K) {
        let key_ref = key.as_ref();
        if self.store.is_append_only_store() {
            let cf_name = self
                .store
                .append_cf_name_for_handle(cf)
                .unwrap_or_else(|e| {
                    panic!(
                        "failed to resolve append-only CF in StoreBatch::delete_cf: {}",
                        e
                    )
                });
            self.append_ops.push(AppendBatchOp {
                cf_name,
                key: key_ref.to_vec(),
                value: None,
            });
        } else if !self.route_to_journal(cf, key_ref, None) {
            self.check_discipline(cf, key_ref);
            self.batch.delete_cf(cf, key_ref);
        }
    }

    // ---- Live cells ----

    /// Insert cell payload + live marker in one batch. Only valid for TestUnified stores
    /// (domain + append-only CFs coexist). Production code should use separate batches:
    /// `put_cell_payload` on append-only batch + `put_live_cell_marker` on domain batch.
    pub fn put_cell(
        &mut self,
        tx_hash: &[u8],
        output_index: i16,
        info: &LiveCellInfo,
        created_at_block: i64,
    ) {
        let key = keys::encode_outpoint(tx_hash, output_index);
        self.put_cell_raw_key(&key, info, created_at_block);
    }

    /// Insert cell payload + live marker using pre-encoded outpoint key. Only valid for
    /// TestUnified stores (domain + append-only CFs coexist). Production code should use
    /// separate batches: `put_cell_payload` on append-only batch +
    /// `put_live_cell_marker` on domain batch.
    ///
    /// # Panics
    /// On a payload `put_cell_payload` refuses (a test-store helper; production
    /// writers call `put_cell_payload` and propagate its error).
    pub fn put_cell_raw_key(&mut self, raw_key: &[u8], info: &LiveCellInfo, created_at_block: i64) {
        // Canonical cell payload is append-only in `cells`; live_cells is a marker set.
        self.put_test_store_cell_payload(raw_key, info);
        self.put_live_cell_marker(raw_key, created_at_block);
    }

    fn put_test_store_cell_payload(&mut self, raw_key: &[u8], info: &LiveCellInfo) {
        if let Err(error) = self.put_cell_payload(raw_key, info) {
            panic!("{error:#}");
        }
    }

    // ---- Split cell methods for cross-store writes ----

    /// Write cell payload to CF_CELLS. Call on append-only store batch.
    ///
    /// A payload the store could not read back (see `LiveCellInfo::decode`)
    /// is refused with its outpoint and nothing is staged: the append-only CF
    /// can only be repaired by a rebuild.
    pub fn put_cell_payload(&mut self, raw_key: &[u8], info: &LiveCellInfo) -> anyhow::Result<()> {
        let value = info.encode().map_err(|e| {
            anyhow::anyhow!(
                "cells payload refused: outpoint=0x{}: {e}",
                bytes_to_hex(raw_key)
            )
        })?;
        self.put_cf(self.store.cf_cells(), raw_key, value);
        Ok(())
    }

    /// Write cell payload using tx_hash + output_index. Call on append-only store batch.
    pub fn put_cell_payload_by_outpoint(
        &mut self,
        tx_hash: &[u8],
        output_index: i16,
        info: &LiveCellInfo,
    ) -> anyhow::Result<()> {
        let key = keys::encode_outpoint(tx_hash, output_index);
        self.put_cell_payload(&key, info)
    }

    /// Write live cell marker to CF_LIVE_CELLS. Call on domain store batch.
    pub fn put_live_cell_marker(&mut self, raw_key: &[u8], created_at_block: i64) {
        self.put_cf(
            self.store.cf_live_cells(),
            raw_key,
            encode_live_cell_marker(created_at_block),
        );
    }

    /// Write live cell marker using tx_hash + output_index. Call on domain store batch.
    pub fn put_live_cell_marker_by_outpoint(
        &mut self,
        tx_hash: &[u8],
        output_index: i16,
        created_at_block: i64,
    ) {
        let key = keys::encode_outpoint(tx_hash, output_index);
        self.put_live_cell_marker(&key, created_at_block);
    }

    pub fn delete_cell(&mut self, tx_hash: &[u8], output_index: i16) {
        let key = keys::encode_outpoint(tx_hash, output_index);
        self.delete_cell_raw_key(&key);
    }

    /// Delete a live cell marker using pre-encoded outpoint key.
    pub fn delete_cell_raw_key(&mut self, raw_key: &[u8]) {
        self.delete_cf(self.store.cf_live_cells(), raw_key);
    }

    /// Write consumed cell (payload + metadata) in one batch. Only valid for TestUnified
    /// stores (domain + append-only CFs coexist). Production code should use separate batches:
    /// `put_cell_payload` on append-only batch + `put_consumed_cell_meta` on domain batch.
    /// `(consumed_at_block, consumed_tx_idx)` is the consuming transaction's canonical
    /// position; readers resolve its hash through `tx_index`.
    pub fn put_consumed_cell(
        &mut self,
        tx_hash: &[u8],
        output_index: i16,
        info: &LiveCellInfo,
        created_at_block: i64,
        consumed_at_block: i64,
        consumed_tx_idx: i32,
    ) {
        let key = keys::encode_outpoint(tx_hash, output_index);
        self.put_consumed_cell_raw_key(
            &key,
            info,
            created_at_block,
            consumed_at_block,
            consumed_tx_idx,
        );
    }

    /// [`Self::put_consumed_cell`] with a pre-encoded outpoint key. Only valid for TestUnified
    /// stores.
    pub fn put_consumed_cell_raw_key(
        &mut self,
        raw_key: &[u8],
        info: &LiveCellInfo,
        created_at_block: i64,
        consumed_at_block: i64,
        consumed_tx_idx: i32,
    ) {
        // Ensure canonical payload exists even when callers only write consumed entries.
        self.put_test_store_cell_payload(raw_key, info);
        self.put_consumed_cell_meta_raw_key(
            raw_key,
            created_at_block,
            consumed_at_block,
            consumed_tx_idx,
        );
    }

    /// Write consumed cell metadata to CF_CONSUMED_CELLS. Call on domain store batch.
    /// Does NOT write the cell payload — caller must separately write `put_cell_payload`
    /// on the append-only store batch.
    pub fn put_consumed_cell_meta(
        &mut self,
        tx_hash: &[u8],
        output_index: i16,
        created_at_block: i64,
        consumed_at_block: i64,
        consumed_tx_idx: i32,
    ) {
        let key = keys::encode_outpoint(tx_hash, output_index);
        self.put_consumed_cell_meta_raw_key(
            &key,
            created_at_block,
            consumed_at_block,
            consumed_tx_idx,
        );
    }

    /// Write consumed cell metadata using pre-encoded outpoint key to CF_CONSUMED_CELLS.
    /// Call on domain store batch.
    pub fn put_consumed_cell_meta_raw_key(
        &mut self,
        raw_key: &[u8],
        created_at_block: i64,
        consumed_at_block: i64,
        consumed_tx_idx: i32,
    ) {
        let consumed = ConsumedCellMeta {
            created_at_block,
            consumed_at_block,
            consumed_tx_idx,
        };
        let value = bincode::serialize(&consumed).expect("serialize ConsumedCellMeta");
        self.put_cf(self.store.cf_consumed_cells(), raw_key, &value);
    }

    // ---- Lock script mapping ----

    /// Write lock_hash -> script components mapping. Idempotent (same key always maps to same value).
    pub fn put_lock_script(&mut self, lock_hash: &[u8], entry: &crate::types::LockScriptEntry) {
        let value = bincode::serialize(entry).expect("serialize LockScriptEntry");
        self.put_cf(self.store.cf_lock_scripts(), lock_hash, &value);
    }

    // ---- Cell indexes ----

    pub fn put_cell_by_lock(
        &mut self,
        lock_hash: &[u8],
        block_num: i64,
        tx_hash: &[u8],
        output_index: i16,
    ) {
        let key = keys::encode_cell_index_key(lock_hash, block_num, tx_hash, output_index);
        self.put_cf(self.store.cf_cell_by_lock(), key, []);
    }

    pub fn delete_cell_by_lock(
        &mut self,
        lock_hash: &[u8],
        block_num: i64,
        tx_hash: &[u8],
        output_index: i16,
    ) {
        let key = keys::encode_cell_index_key(lock_hash, block_num, tx_hash, output_index);
        self.delete_cf(self.store.cf_cell_by_lock(), &key);
    }

    pub fn put_cell_by_type(
        &mut self,
        type_hash: &[u8],
        block_num: i64,
        tx_hash: &[u8],
        output_index: i16,
    ) {
        let key = keys::encode_cell_index_key(type_hash, block_num, tx_hash, output_index);
        self.put_cf(self.store.cf_cell_by_type(), key, []);
    }

    pub fn delete_cell_by_type(
        &mut self,
        type_hash: &[u8],
        block_num: i64,
        tx_hash: &[u8],
        output_index: i16,
    ) {
        let key = keys::encode_cell_index_key(type_hash, block_num, tx_hash, output_index);
        self.delete_cf(self.store.cf_cell_by_type(), &key);
    }

    pub fn put_cell_by_lock_code(
        &mut self,
        lock_code_hash: &[u8],
        hash_type: u8,
        block_num: i64,
        tx_hash: &[u8],
        output_index: i16,
    ) {
        let key = keys::encode_cell_code_index_key(
            lock_code_hash,
            hash_type,
            block_num,
            tx_hash,
            output_index,
        );
        self.put_cf(self.store.cf_cell_by_lock_code(), key, []);
    }

    pub fn delete_cell_by_lock_code(
        &mut self,
        lock_code_hash: &[u8],
        hash_type: u8,
        block_num: i64,
        tx_hash: &[u8],
        output_index: i16,
    ) {
        let key = keys::encode_cell_code_index_key(
            lock_code_hash,
            hash_type,
            block_num,
            tx_hash,
            output_index,
        );
        self.delete_cf(self.store.cf_cell_by_lock_code(), &key);
    }

    pub fn put_cell_by_type_code(
        &mut self,
        type_code_hash: &[u8],
        hash_type: u8,
        block_num: i64,
        tx_hash: &[u8],
        output_index: i16,
    ) {
        let key = keys::encode_cell_code_index_key(
            type_code_hash,
            hash_type,
            block_num,
            tx_hash,
            output_index,
        );
        self.put_cf(self.store.cf_cell_by_type_code(), key, []);
    }

    pub fn delete_cell_by_type_code(
        &mut self,
        type_code_hash: &[u8],
        hash_type: u8,
        block_num: i64,
        tx_hash: &[u8],
        output_index: i16,
    ) {
        let key = keys::encode_cell_code_index_key(
            type_code_hash,
            hash_type,
            block_num,
            tx_hash,
            output_index,
        );
        self.delete_cf(self.store.cf_cell_by_type_code(), &key);
    }

    /// File a code cell in the code index (`cell_by_data_hash`): its binary,
    /// block and out point in the key, its place and time
    /// ([`crate::CodeCellPlace`]) as the value (lane "scripts list").
    pub fn put_cell_by_data_hash(
        &mut self,
        data_hash: &[u8],
        block_num: i64,
        tx_hash: &[u8],
        output_index: i16,
        place: crate::CodeCellPlace,
    ) {
        let key = keys::encode_cell_index_key(data_hash, block_num, tx_hash, output_index);
        self.put_cf(self.store.cf_cell_by_data_hash(), key, place.encode());
    }

    pub fn delete_cell_by_data_hash(
        &mut self,
        data_hash: &[u8],
        block_num: i64,
        tx_hash: &[u8],
        output_index: i16,
    ) {
        let key = keys::encode_cell_index_key(data_hash, block_num, tx_hash, output_index);
        self.delete_cf(self.store.cf_cell_by_data_hash(), key);
    }

    /// Index a live code cell under its type script (`live_code_cells_by_type`,
    /// resync fix round S3; Type ID included, lane "scripts list"): its
    /// binary, whether the type script is Type ID, and its lock, in the one
    /// encoding ([`crate::LiveCodeCellValue`]). Written by the live rollup
    /// step in the creating block's scope.
    pub fn put_live_code_cell(
        &mut self,
        type_hash: &[u8],
        tx_hash: &[u8],
        output_index: i16,
        value: &crate::LiveCodeCellValue,
    ) {
        let key = keys::encode_live_code_cell_key(type_hash, tx_hash, output_index);
        self.put_cf(self.store.cf_live_code_cells_by_type(), key, value.encode());
    }

    /// Drop a consumed code cell from `live_code_cells_by_type`, in the
    /// consuming block's scope.
    pub fn delete_live_code_cell(&mut self, type_hash: &[u8], tx_hash: &[u8], output_index: i16) {
        let key = keys::encode_live_code_cell_key(type_hash, tx_hash, output_index);
        self.delete_cf(self.store.cf_live_code_cells_by_type(), key);
    }

    // ---- Cell index (raw pre-computed key) ----

    pub fn put_cell_by_lock_raw(&mut self, key: &[u8]) {
        self.put_cf(self.store.cf_cell_by_lock(), key, []);
    }

    pub fn delete_cell_by_lock_raw(&mut self, key: &[u8]) {
        self.delete_cf(self.store.cf_cell_by_lock(), key);
    }

    pub fn put_cell_by_type_raw(&mut self, key: &[u8]) {
        self.put_cf(self.store.cf_cell_by_type(), key, []);
    }

    pub fn delete_cell_by_type_raw(&mut self, key: &[u8]) {
        self.delete_cf(self.store.cf_cell_by_type(), key);
    }

    // NOTE: no raw-key helpers for the cell-by-code CFs. Their keys carry a
    // hash_type dimension after the code hash; all writers must go through
    // put/delete_cell_by_{lock,type}_code so the key shape stays enforced.

    // ---- Block headers ----

    pub fn put_block_header(&mut self, block_number: i64, header: &CachedBlockHeader) {
        let key = keys::encode_block_num(block_number);
        let value = bincode::serialize(header).expect("serialize CachedBlockHeader");
        self.put_cf(self.store.cf_block_headers(), key, &value);

        // Also update hash -> number index
        self.put_cf(
            self.store.cf_block_hash_index(),
            &header.hash,
            block_number.to_le_bytes(),
        );
    }

    // ---- Transaction index ----

    pub fn put_tx_index(&mut self, block_num: i64, tx_idx: i32, entry: &TxIndexEntry) {
        let key = keys::encode_composite(&[
            &keys::encode_block_num(block_num),
            &keys::encode_tx_idx(tx_idx),
        ]);
        let value = bincode::serialize(entry).expect("serialize TxIndexEntry");
        self.put_cf(self.store.cf_tx_index(), &key, &value);
    }

    pub fn put_tx_hash_map(&mut self, tx_hash: &[u8], block_num: i64, tx_idx: i32) {
        let value = keys::encode_composite(&[
            &keys::encode_block_num(block_num),
            &keys::encode_tx_idx(tx_idx),
        ]);
        self.put_cf(self.store.cf_tx_hash_map(), tx_hash, &value);
    }

    // ---- Address balance ----

    pub fn put_addr_balance(&mut self, lock_hash: &[u8], balance: &AddressBalance) {
        let value = bincode::serialize(balance).expect("serialize AddressBalance");
        self.put_cf(self.store.cf_addr_balance(), lock_hash, &value);
    }

    /// The `addr_txs` row of `lock_hash` at the transaction position
    /// `(block_num, tx_idx)` (the key holds no tx hash: readers resolve it
    /// through `tx_index`).
    pub fn put_addr_tx(
        &mut self,
        lock_hash: &[u8],
        block_num: i64,
        tx_idx: i32,
        value: &AddrTxValue,
    ) {
        let key = keys::encode_addr_tx_key(lock_hash, block_num, tx_idx);
        let encoded = bincode::serialize(value).expect("serialize AddrTxValue");
        self.put_cf(self.store.cf_addr_txs(), &key, &encoded);
    }

    /// Address-tx row for a party the protocol named by a 20-byte lock-hash prefix.
    ///
    /// Same append-only semantics as [`Self::put_addr_tx`]; rollback deletes the
    /// row rather than restoring a pre-image.
    pub fn put_addr_tx_by_prefix(
        &mut self,
        prefix: &[u8],
        block_num: i64,
        tx_idx: i32,
        value: &AddrTxValue,
    ) {
        let key = keys::encode_addr_tx_by_prefix_key(prefix, block_num, tx_idx);
        let encoded = bincode::serialize(value).expect("serialize AddrTxValue");
        self.put_cf(self.store.cf_addr_txs_by_prefix(), &key, &encoded);
    }

    pub fn put_addr_prefix_stats(&mut self, prefix: &[u8], stats: &AddrPrefixStats) {
        assert_eq!(
            prefix.len(),
            20,
            "put_addr_prefix_stats expects a 20-byte prefix"
        );
        let encoded = bincode::serialize(stats).expect("serialize AddrPrefixStats");
        self.put_cf(self.store.cf_addr_prefix_stats(), prefix, &encoded);
    }

    /// Index one `.cell` name under its 20-byte owner prefix. The value is
    /// empty: the row IS the fact.
    pub fn put_dotcell_name_by_owner(&mut self, owner20: &[u8], name_id: &[u8]) {
        let key = keys::encode_dotcell_name_by_owner_key(owner20, name_id);
        self.put_cf(self.store.cf_dotcell_name_by_owner(), key, []);
    }

    pub fn delete_dotcell_name_by_owner(&mut self, owner20: &[u8], name_id: &[u8]) {
        let key = keys::encode_dotcell_name_by_owner_key(owner20, name_id);
        self.delete_cf(self.store.cf_dotcell_name_by_owner(), key);
    }

    /// Record a `.cell` namespace's uniqueness-ring root cell.
    pub fn put_dotcell_ring(&mut self, namespace_args: &[u8], root: &DotCellRingRoot) {
        assert_eq!(
            namespace_args.len(),
            20,
            "put_dotcell_ring expects 20-byte namespace args"
        );
        let encoded = bincode::serialize(root).expect("serialize DotCellRingRoot");
        self.put_cf(self.store.cf_dotcell_ring(), namespace_args, &encoded);
    }

    /// Remove one undo-log entry by its full `block + seq` key.
    pub fn delete_reorg_undo_log_key(&mut self, key: &[u8]) {
        self.delete_cf(self.store.cf_reorg_undo_log_by_block(), key);
    }

    /// Write one reorg event (`reorg_events`, rollback class `Never`): `key`
    /// is its `reorg:<ms>:<uuid>` history key, `value` the bincode
    /// `ReorgEvent`.
    pub fn put_reorg_event(&mut self, key: &[u8], value: &[u8]) {
        self.put_cf(self.store.cf_reorg_events(), key, value);
    }

    /// Persist the UTC+8 activity hour the activity address rows are pruned to
    /// (`sync_meta_keys::ACTIVITY_ADDR_ROW_FLOOR`) in the same atomic batch,
    /// and the same block scope, as the deletions it describes.
    pub fn put_activity_addr_row_floor(&mut self, hour_label: &str) {
        assert!(
            hour_label.len() == 10 && hour_label.bytes().all(|b| b.is_ascii_digit()),
            "activity address row floor must be a UTC+8 hour label, got {hour_label:?}"
        );
        self.put_sync_meta(
            keys::sync_meta_keys::ACTIVITY_ADDR_ROW_FLOOR,
            hour_label.as_bytes(),
        );
    }

    /// Persist one hourly family's retention state in the same atomic batch as
    /// the deletions it describes.
    pub fn put_hourly_retention_state(&mut self, state: &crate::types::HourlyRetentionState) {
        let key = keys::encode_hourly_retention_state_key(state.family.as_str());
        let value = bincode::serialize(state).expect("serialize HourlyRetentionState");
        self.put_sync_meta(&key, &value);
    }

    /// Persist the rollback coverage contract in the same atomic batch as the
    /// journal prune it describes, OUTSIDE the block journal: on a journaled
    /// batch it goes straight into this batch's `WriteBatch` instead of the
    /// block overlay, so no journal entry records it and no rollback restores
    /// an older floor over journal rows the prune already deleted (the
    /// overlay refuses the key, see `block_overlay::is_outside_journal`).
    /// Write a sync status: the chain part (`sync_status`) through this
    /// batch's routing — in the current block's scope on a journaled batch —
    /// and the runtime part (`sync_runtime`) outside the journal.
    pub fn put_sync_status(&mut self, status: &crate::types::SyncStatus) -> anyhow::Result<()> {
        let chain = bincode::serialize(&status.chain())?;
        self.put_sync_meta(keys::sync_meta_keys::SYNC_STATUS, &chain);
        self.put_sync_runtime(&status.runtime())
    }

    /// Write the runtime part of the sync status straight into the commit,
    /// outside the journal, on any batch: it is not chain state, so a
    /// rollback must not restore an older one.
    pub fn put_sync_runtime(
        &mut self,
        runtime: &crate::types::SyncRuntimeStatus,
    ) -> anyhow::Result<()> {
        let value = bincode::serialize(runtime)?;
        self.batch.put_cf(
            self.store.cf_sync_meta(),
            keys::sync_meta_keys::SYNC_RUNTIME,
            &value,
        );
        Ok(())
    }

    pub fn put_entity_stats_undo_contract(
        &mut self,
        contract: &crate::types::EntityStatsUndoContract,
    ) {
        let value = bincode::serialize(contract).expect("serialize EntityStatsUndoContract");
        self.batch.put_cf(
            self.store.cf_sync_meta(),
            keys::sync_meta_keys::ENTITY_STATS_UNDO_CONTRACT,
            &value,
        );
    }

    // ---- DAO ----

    fn delete_dao_secondary_indexes(&mut self, outpoint_key: &[u8], entry: &DaoDepositCacheEntry) {
        let by_block_key = keys::encode_dao_by_block_key(entry.deposit_block_number, outpoint_key);
        let by_lock_key = keys::encode_dao_by_lock_block_key(
            &entry.lock_script_hash,
            entry.deposit_block_number,
            outpoint_key,
        );
        let by_status_key = keys::encode_dao_by_status_block_key(
            entry.status,
            entry.deposit_block_number,
            outpoint_key,
        );

        self.delete_cf(self.store.cf_dao_by_block(), by_block_key);
        self.delete_cf(self.store.cf_dao_by_lock_block(), by_lock_key);
        self.delete_cf(self.store.cf_dao_by_status_block(), by_status_key);
    }

    fn put_dao_secondary_indexes(&mut self, outpoint_key: &[u8], entry: &DaoDepositCacheEntry) {
        let by_block_key = keys::encode_dao_by_block_key(entry.deposit_block_number, outpoint_key);
        let by_lock_key = keys::encode_dao_by_lock_block_key(
            &entry.lock_script_hash,
            entry.deposit_block_number,
            outpoint_key,
        );
        let by_status_key = keys::encode_dao_by_status_block_key(
            entry.status,
            entry.deposit_block_number,
            outpoint_key,
        );

        self.put_cf(self.store.cf_dao_by_block(), by_block_key, []);
        self.put_cf(self.store.cf_dao_by_lock_block(), by_lock_key, []);
        self.put_cf(self.store.cf_dao_by_status_block(), by_status_key, []);
    }

    pub fn put_dao_deposit(&mut self, outpoint_key: &[u8], entry: &DaoDepositCacheEntry) {
        let existing_entry = if let Some(entry) = self.pending_dao_deposits.get(outpoint_key) {
            Some(entry.clone())
        } else {
            self.store
                .get_cf(self.store.cf_dao_deposits(), outpoint_key)
                .unwrap_or_else(|e| {
                    panic!(
                        "failed to read existing dao_deposit before overwrite: outpoint=0x{}, error={}",
                        bytes_to_hex(outpoint_key),
                        e
                    )
                })
                .map(|existing| {
                    bincode::deserialize(&existing).unwrap_or_else(|e| {
                        panic!(
                            "failed to deserialize existing dao_deposit before overwrite: outpoint=0x{}, error={}",
                            bytes_to_hex(outpoint_key),
                            e
                        )
                    })
                })
        };

        if let Some(existing_entry) = existing_entry {
            self.delete_dao_secondary_indexes(outpoint_key, &existing_entry);
        }

        let value = bincode::serialize(entry).expect("serialize DaoDepositCacheEntry");
        self.put_cf(self.store.cf_dao_deposits(), outpoint_key, &value);
        self.put_dao_secondary_indexes(outpoint_key, entry);
        self.pending_dao_deposits
            .insert(outpoint_key.to_vec(), entry.clone());
    }

    pub fn put_dao_by_withdraw_tx(
        &mut self,
        withdraw_tx_hash: &[u8],
        withdraw_output_index: i16,
        deposit_outpoint_key: &[u8],
    ) {
        let key = keys::encode_outpoint(withdraw_tx_hash, withdraw_output_index);
        self.put_cf(
            self.store.cf_dao_by_withdraw_tx(),
            key,
            deposit_outpoint_key,
        );
    }

    // ---- Tokens ----

    pub fn put_token(&mut self, type_hash: &[u8], info: &TokenInfo) {
        let value = bincode::serialize(info).expect("serialize TokenInfo");
        self.put_cf(self.store.cf_tokens(), type_hash, &value);
    }

    pub fn put_token_holder(
        &mut self,
        type_hash: &[u8],
        lock_hash: &[u8],
        balance: impl Into<TokenBalance>,
    ) {
        let balance = balance.into();
        let key = keys::encode_token_holder_key(type_hash, lock_hash);
        self.put_cf(self.store.cf_token_holders(), key, balance.to_be_bytes());
    }

    pub fn put_token_holder_by_balance(
        &mut self,
        type_hash: &[u8],
        lock_hash: &[u8],
        balance: impl Into<TokenBalance>,
    ) {
        let balance = balance.into();
        assert!(
            !balance.is_zero(),
            "put_token_holder_by_balance expects positive balance, got {}",
            balance
        );
        let key = keys::encode_token_holder_balance_key(type_hash, &balance, lock_hash);
        self.put_cf(self.store.cf_token_holders_by_balance(), key, []);
    }

    pub fn put_addr_token_by_balance(
        &mut self,
        lock_hash: &[u8],
        type_hash: &[u8],
        balance: impl Into<TokenBalance>,
    ) {
        let balance = balance.into();
        assert!(
            !balance.is_zero(),
            "put_addr_token_by_balance expects positive balance, got {}",
            balance
        );
        let key = keys::encode_addr_token_balance_key(lock_hash, &balance, type_hash);
        self.put_cf(self.store.cf_addr_tokens_by_balance(), key, []);
    }

    pub fn put_token_transfers_count(&mut self, type_hash: &[u8], count: i64) {
        let key = keys::encode_token_transfers_key(type_hash);
        self.put_cf(self.store.cf_stats_token(), key, count.to_le_bytes());
    }

    pub fn put_token_hourly_transfer(&mut self, type_hash: &[u8], hour_bucket: i64, count: i64) {
        let key = keys::encode_token_hourly_key(type_hash, hour_bucket);
        self.put_cf(self.store.cf_stats_token(), key, count.to_le_bytes());
    }

    pub fn put_spore_hourly_transfer(&mut self, cluster_id: &[u8], hour_bucket: i64, count: i64) {
        let key = keys::encode_spore_hourly_key(cluster_id, hour_bucket);
        self.put_cf(self.store.cf_stats_spore(), key, count.to_le_bytes());
    }

    pub fn put_mnft_hourly_transfer(&mut self, collection_id: &[u8], hour_bucket: i64, count: i64) {
        let key = keys::encode_object_hourly_key(collection_id, hour_bucket);
        self.put_cf(self.store.cf_stats_mnft(), key, count.to_le_bytes());
    }

    pub fn put_mnft_daily_delta(
        &mut self,
        collection_id: &[u8],
        date_yyyymmdd: u32,
        delta: &MnftDailyDelta,
    ) {
        let key = keys::encode_object_daily_key(collection_id, date_yyyymmdd);
        let value = bincode::serialize(delta).expect("serialize MnftDailyDelta");
        self.put_cf(self.store.cf_stats_mnft(), key, &value);
    }

    pub fn put_mnft_type_index(&mut self, type_script_hash: &[u8], index: &MnftTypeIndex) {
        let key = keys::encode_object_type_index_key(type_script_hash);
        let value = bincode::serialize(index).expect("serialize MnftTypeIndex");
        self.put_cf(self.store.cf_stats_mnft(), key, &value);
    }

    pub fn put_cluster_daily_delta(
        &mut self,
        cluster_id: &[u8],
        date_yyyymmdd: u32,
        delta: &ClusterDailyDelta,
    ) {
        let key = keys::encode_cluster_daily_key(cluster_id, date_yyyymmdd);
        let value = bincode::serialize(delta).expect("serialize ClusterDailyDelta");
        self.put_cf(self.store.cf_stats_spore(), key, &value);
    }

    pub fn put_spore_daily_delta(
        &mut self,
        spore_id: &[u8],
        date_yyyymmdd: u32,
        delta: &SporeDailyDelta,
    ) {
        let key = keys::encode_spore_daily_key(spore_id, date_yyyymmdd);
        let value = bincode::serialize(delta).expect("serialize SporeDailyDelta");
        self.put_cf(self.store.cf_stats_spore(), key, &value);
    }

    pub fn put_spore_type_index(&mut self, type_script_hash: &[u8], index: &SporeTypeIndex) {
        let key = keys::encode_spore_type_index_key(type_script_hash);
        let value = bincode::serialize(index).expect("serialize SporeTypeIndex");
        self.put_cf(self.store.cf_stats_spore(), key, &value);
    }

    /// An item's out point (`object_outpoints`, kind `SPORE_ITEM`: a reader by
    /// out point knows the standard from the cell's type script) and its
    /// reverse-index row (`object_outpoint_by_id`, under the item's own kind,
    /// value empty; an identity's action is [`Self::put_item_action`]).
    pub fn put_item_outpoint(
        &mut self,
        item: keys::ItemById,
        tx_hash: &[u8],
        output_index: i16,
        id: &[u8],
    ) {
        let key = keys::encode_spore_outpoint_key(tx_hash, output_index);
        self.put_cf(self.store.cf_object_outpoints(), key, id);
        let rev_key = keys::encode_item_outpoint_by_id_key(item, id, tx_hash, output_index);
        self.put_cf(self.store.cf_object_outpoint_by_id(), rev_key, &[] as &[u8]);
    }

    /// An identity item's (did:ckb, `.bit Cell`) output action on its
    /// reverse-index row (`object_outpoint_by_id`, under the item's kind).
    pub fn put_item_action(
        &mut self,
        item: keys::ItemById,
        id: &[u8],
        tx_hash: &[u8],
        output_index: i16,
        action: AssetAction,
    ) {
        let key = keys::encode_item_outpoint_by_id_key(item, id, tx_hash, output_index);
        self.put_cf(
            self.store.cf_object_outpoint_by_id(),
            key,
            [action.compact()],
        );
    }

    pub fn put_mnft_class_outpoint(&mut self, tx_hash: &[u8], output_index: i16, class_id: &[u8]) {
        let key = keys::encode_mnft_class_outpoint_key(tx_hash, output_index);
        self.put_cf(self.store.cf_object_outpoints(), key, class_id);
    }

    pub fn put_mnft_token_outpoint(&mut self, tx_hash: &[u8], output_index: i16, token_id: &[u8]) {
        let key = keys::encode_mnft_token_outpoint_key(tx_hash, output_index);
        self.put_cf(self.store.cf_object_outpoints(), key, token_id);
    }

    pub fn put_dotbit_account_outpoint(
        &mut self,
        tx_hash: &[u8],
        output_index: i16,
        account_id: &[u8],
    ) {
        let key = keys::encode_dotbit_account_outpoint_key(tx_hash, output_index);
        self.put_cf(self.store.cf_object_outpoints(), key, account_id);
    }

    /// Record that this output, under an item protocol's type script, is no
    /// item: its protocol's one read cannot read it, and why. Domain store
    /// (`object_outpoints`, kind `UNINDEXED_PROTOCOL_OUTPUT`); the value is
    /// the marker's one encoding.
    pub fn put_unreadable_protocol_outpoint(
        &mut self,
        tx_hash: &[u8],
        output_index: i16,
        marker: &crate::unread::UnreadableProtocolMarker,
    ) {
        let key = keys::encode_unindexed_protocol_outpoint_key(tx_hash, output_index);
        self.put_cf(self.store.cf_object_outpoints(), key, marker.encode());
    }

    /// Record that this output, under an item protocol's type script, is the
    /// protocol's own infrastructure, never an item (the DAS root
    /// AccountCell). Domain store (`object_outpoints`, kind
    /// `PROTOCOL_INFRASTRUCTURE_OUTPUT`); value empty.
    pub fn put_protocol_infrastructure_outpoint(&mut self, tx_hash: &[u8], output_index: i16) {
        let key = keys::encode_protocol_infrastructure_outpoint_key(tx_hash, output_index);
        self.put_cf(self.store.cf_object_outpoints(), key, []);
    }

    pub fn put_dotbit_outpoint_by_account_id(
        &mut self,
        account_id: &[u8],
        tx_hash: &[u8],
        output_index: i16,
        action: AssetAction,
    ) {
        let key = keys::encode_dotbit_outpoint_by_account_id_key(account_id, tx_hash, output_index);
        self.put_cf(
            self.store.cf_object_outpoint_by_id(),
            key,
            [action.compact()],
        );
    }

    pub fn delete_token_holder(&mut self, type_hash: &[u8], lock_hash: &[u8]) {
        let key = keys::encode_token_holder_key(type_hash, lock_hash);
        self.delete_cf(self.store.cf_token_holders(), key);
    }

    pub fn delete_token_holder_by_balance(
        &mut self,
        type_hash: &[u8],
        lock_hash: &[u8],
        balance: impl Into<TokenBalance>,
    ) {
        let balance = balance.into();
        let key = keys::encode_token_holder_balance_key(type_hash, &balance, lock_hash);
        self.delete_cf(self.store.cf_token_holders_by_balance(), key);
    }

    pub fn delete_addr_token_by_balance(
        &mut self,
        lock_hash: &[u8],
        type_hash: &[u8],
        balance: impl Into<TokenBalance>,
    ) {
        let balance = balance.into();
        let key = keys::encode_addr_token_balance_key(lock_hash, &balance, type_hash);
        self.delete_cf(self.store.cf_addr_tokens_by_balance(), key);
    }

    pub fn put_token_transfer(
        &mut self,
        type_hash: &[u8],
        block_num: i64,
        tx_idx: i32,
        record: &TokenTransferRecord,
    ) {
        let key = keys::encode_token_transfer_key(type_hash, block_num, tx_idx);
        let value = bincode::serialize(record).expect("serialize TokenTransferRecord");
        self.put_cf(self.store.cf_token_transfers(), key, &value);
    }

    // ---- Spore/Object ----

    pub fn put_spore(&mut self, id: &[u8], entry: &ObjectEntry) {
        let value = bincode::serialize(entry).expect("serialize ObjectEntry");
        self.put_cf(self.store.cf_spore_data(), id, &value);
    }

    pub fn put_spore_by_cluster(&mut self, cluster_id: &[u8], spore_id: &[u8]) {
        let key = keys::encode_spore_by_cluster_key(cluster_id, spore_id);
        self.put_cf(self.store.cf_spore_by_cluster(), key, []);
    }

    pub fn delete_spore_by_cluster(&mut self, cluster_id: &[u8], spore_id: &[u8]) {
        let key = keys::encode_spore_by_cluster_key(cluster_id, spore_id);
        self.delete_cf(self.store.cf_spore_by_cluster(), key);
    }

    pub fn put_mnft(&mut self, id: &[u8], entry: &ObjectEntry) {
        let value = bincode::serialize(entry).expect("serialize ObjectEntry");
        self.put_cf(self.store.cf_mnft_data(), id, &value);
    }

    pub fn put_mnft_by_collection(&mut self, collection_id: &[u8], object_id: &[u8]) {
        let key = keys::encode_object_by_collection_key(collection_id, object_id);
        self.put_cf(self.store.cf_mnft_by_collection(), key, []);
    }

    // ---- DOB decoded cache ----

    pub fn put_dob_decoded(&mut self, spore_id: &[u8], entry: &crate::types::DobDecodedEntry) {
        let outcome = crate::types::DecodeOutcome::Decoded(entry.clone());
        let value = bincode::serialize(&outcome).expect("serialize DecodeOutcome::Decoded");
        self.put_cf(self.store.cf_dob_decoded(), spore_id, &value);
    }

    pub fn put_dob_decode_failure(
        &mut self,
        spore_id: &[u8],
        failure: &crate::types::DobDecodeFailure,
    ) {
        let outcome = crate::types::DecodeOutcome::Failed(failure.clone());
        let value = bincode::serialize(&outcome).expect("serialize DecodeOutcome::Failed");
        self.put_cf(self.store.cf_dob_decoded(), spore_id, &value);
    }

    pub fn delete_dob_decoded(&mut self, spore_id: &[u8]) {
        self.delete_cf(self.store.cf_dob_decoded(), spore_id);
    }

    // ---- Identity ----

    /// Write identity item `id`'s row under the entry's own standard
    /// (`identity_data` key `standard ‖ id`,
    /// [`keys::encode_identity_data_key`]), so a row is never written under
    /// another standard's key. The live path writes every identity row here;
    /// the bulk sync's object reducer keys its rows with the same encoder.
    pub fn put_identity(&mut self, id: &[u8], entry: &IdentityEntry) {
        let key = keys::encode_identity_data_key(entry.standard, id);
        let value = bincode::serialize(entry).expect("serialize IdentityEntry");
        self.put_cf(self.store.cf_identity_data(), key, &value);
    }

    pub fn put_identity_by_collection(&mut self, collection_id: &[u8], identity_id: &[u8]) {
        let key = keys::encode_identity_by_collection_key(collection_id, identity_id);
        self.put_cf(self.store.cf_identity_by_collection(), key, []);
    }

    pub fn put_identity_owner_count(&mut self, collection_id: &[u8], lock_hash: &[u8], count: i64) {
        let key = keys::encode_identity_owner_key(collection_id, lock_hash);
        self.put_cf(self.store.cf_stats_identity(), key, count.to_le_bytes());
    }

    /// Per-owner live count for a collection whose chain-level owner is a
    /// 20-byte lock-hash prefix (`.cell`). Same CF and same 64-byte key width
    /// as `put_identity_owner_count`, but the owner segment is explicitly
    /// `owner20 ‖ 0^12` rather than a lock hash.
    pub fn put_identity_owner20_count(&mut self, collection_id: &[u8], owner20: &[u8], count: i64) {
        let key = keys::encode_identity_owner20_key(collection_id, owner20);
        self.put_cf(self.store.cf_stats_identity(), key, count.to_le_bytes());
    }

    pub fn delete_identity_owner20(&mut self, collection_id: &[u8], owner20: &[u8]) {
        let key = keys::encode_identity_owner20_key(collection_id, owner20);
        self.delete_cf(self.store.cf_stats_identity(), key);
    }

    pub fn delete_identity_owner(&mut self, collection_id: &[u8], lock_hash: &[u8]) {
        let key = keys::encode_identity_owner_key(collection_id, lock_hash);
        self.delete_cf(self.store.cf_stats_identity(), key);
    }

    // ---- Cluster aggregates ----

    pub fn put_cluster_aggregate(&mut self, cluster_id: &[u8], agg: &ClusterAggregate) {
        let value = bincode::serialize(agg).expect("serialize ClusterAggregate");
        self.put_cf(self.store.cf_cluster_agg(), cluster_id, &value);
    }

    pub fn put_cluster_owner_count(&mut self, cluster_id: &[u8], lock_hash: &[u8], count: i64) {
        let key = keys::encode_cluster_owner_key(cluster_id, lock_hash);
        self.put_cf(self.store.cf_stats_spore(), key, count.to_le_bytes());
    }

    pub fn delete_cluster_owner(&mut self, cluster_id: &[u8], lock_hash: &[u8]) {
        let key = keys::encode_cluster_owner_key(cluster_id, lock_hash);
        self.delete_cf(self.store.cf_stats_spore(), key);
    }

    // ---- mNFT collection aggregates ----

    pub fn put_mnft_collection_aggregate(
        &mut self,
        collection_id: &[u8],
        agg: &MnftCollectionAggregate,
    ) {
        let value = bincode::serialize(agg).expect("serialize MnftCollectionAggregate");
        self.put_cf(self.store.cf_mnft_collection_agg(), collection_id, &value);
    }

    pub fn put_mnft_collection_owner_count(
        &mut self,
        collection_id: &[u8],
        lock_hash: &[u8],
        count: i64,
    ) {
        let key = keys::encode_object_collection_owner_key(collection_id, lock_hash);
        self.put_cf(self.store.cf_stats_mnft(), key, count.to_le_bytes());
    }

    pub fn delete_mnft_collection_owner(&mut self, collection_id: &[u8], lock_hash: &[u8]) {
        let key = keys::encode_object_collection_owner_key(collection_id, lock_hash);
        self.delete_cf(self.store.cf_stats_mnft(), key);
    }

    // ---- Identity collection aggregates ----

    pub fn put_identity_collection_aggregate(
        &mut self,
        collection_id: &[u8],
        agg: &IdentityCollectionAggregate,
    ) {
        let value = bincode::serialize(agg).expect("serialize IdentityCollectionAggregate");
        self.put_cf(self.store.cf_identity_agg(), collection_id, &value);
    }

    // ---- Activities ----

    /// The transaction's `TxActions` row and, for a non-cellbase transaction,
    /// its `CF_TX_ACTIONS_BY_BUCKET` row — always together, in this batch, so
    /// the index can never be durable without the row it points at.
    /// The `activities` row of `actions` (keyed by its position, valued by
    /// what it did: `TxActions::encode_stored`) and its global bucket row,
    /// from the bucket the transaction was classified into
    /// ([`crate::ClassifiedTxActions`]): live sync passes the classification
    /// it already made; a bare `&TxActions` is classified here.
    pub fn put_tx_actions<'t>(
        &mut self,
        actions: impl Into<crate::ClassifiedTxActions<&'t TxActions>>,
    ) {
        let classified = actions.into();
        let actions = classified.actions();
        let key = keys::encode_tx_actions_key(actions.block_number, actions.tx_index);
        self.put_cf(self.store.cf_tx_actions(), key, actions.encode_stored());
        if let Some(bucket_key) = classified.bucket_key() {
            self.put_cf(self.store.cf_tx_actions_by_bucket(), bucket_key, b"");
        }
    }

    // ---- Object collection activities ----

    pub fn put_object_collection_activity(
        &mut self,
        collection_id: &[u8],
        block_num: i64,
        tx_idx: i32,
        entry: &ObjectCollectionActivityEntry,
    ) {
        // Keyed by the transaction's position; only the actions are stored.
        let key = keys::encode_object_collection_activity_key(collection_id, block_num, tx_idx);
        self.put_cf(
            self.store.cf_object_collection_activities(),
            key,
            entry.encode_stored(),
        );
    }

    // ---- Identity collection activities ----

    /// Write one `collection_activity_daily` row (a collection's final
    /// counts for one UTC+8 day).
    pub fn put_collection_activity_daily(
        &mut self,
        collection_id: &[u8],
        day_yyyymmdd: u32,
        counts: &crate::types::CollectionActivityDailyCounts,
    ) {
        let key = keys::encode_collection_activity_daily_key(collection_id, day_yyyymmdd);
        let value = bincode::serialize(counts).expect("serialize CollectionActivityDailyCounts");
        self.put_cf(self.store.cf_collection_activity_daily(), key, &value);
    }

    /// Delete a `collection_activity_daily` row whose counts reached zero.
    pub fn delete_collection_activity_daily(&mut self, collection_id: &[u8], day_yyyymmdd: u32) {
        let key = keys::encode_collection_activity_daily_key(collection_id, day_yyyymmdd);
        self.delete_cf(self.store.cf_collection_activity_daily(), key);
    }

    pub fn put_identity_collection_activity(
        &mut self,
        collection_id: &[u8],
        block_num: i64,
        tx_idx: i32,
        entry: &ObjectCollectionActivityEntry,
    ) {
        // Keyed by the transaction's position; only the actions are stored.
        let key = keys::encode_object_collection_activity_key(collection_id, block_num, tx_idx);
        self.put_cf(
            self.store.cf_identity_collection_activities(),
            key,
            entry.encode_stored(),
        );
    }

    // ---- Statistics ----

    pub fn put_stats(&mut self, key: &[u8], value: &[u8]) {
        let cf = self.store.cf_for_stats_key(key).unwrap_or_else(|e| {
            let prefix = key.first().copied().unwrap_or(0xFF);
            panic!(
                "failed to resolve stats CF: prefix=0x{prefix:02x}, key_len={}, error={}",
                key.len(),
                e
            )
        });
        self.put_cf(cf, key, value);
    }

    pub fn delete_stats(&mut self, key: &[u8]) {
        let cf = self.store.cf_for_stats_key(key).unwrap_or_else(|e| {
            let prefix = key.first().copied().unwrap_or(0xFF);
            panic!(
                "failed to resolve stats CF: prefix=0x{prefix:02x}, key_len={}, error={}",
                key.len(),
                e
            )
        });
        self.delete_cf(cf, key);
    }

    pub fn put_script_version(&mut self, version_hash: &[u8], info: &ScriptVersionInfo) {
        let value = bincode::serialize(info).expect("serialize ScriptVersionInfo");
        self.put_cf(self.store.cf_script_versions(), version_hash, &value);
    }

    pub fn put_script_version_by_label(&mut self, label_key: &str, version_hash: &[u8]) {
        let key = keys::encode_script_version_by_label_key(label_key, version_hash);
        self.put_cf(self.store.cf_script_versions_by_label(), key, []);
    }

    pub fn delete_script_version_by_label(&mut self, label_key: &str, version_hash: &[u8]) {
        let key = keys::encode_script_version_by_label_key(label_key, version_hash);
        self.delete_cf(self.store.cf_script_versions_by_label(), key);
    }

    pub fn put_script_family(&mut self, family_id: &str, info: &ScriptFamilyInfo) {
        assert!(
            info.family_id == family_id,
            "put_script_family batch family_id mismatch: key={}, value={}",
            family_id,
            info.family_id
        );
        let value = bincode::serialize(info).expect("serialize ScriptFamilyInfo");
        self.put_cf(
            self.store.cf_script_families(),
            family_id.as_bytes(),
            &value,
        );
    }

    pub fn put_script_version_by_family(&mut self, family_id: &str, version_hash: &[u8]) {
        let key = keys::encode_script_version_by_family_key(family_id, version_hash);
        self.put_cf(self.store.cf_script_versions_by_family(), key, []);
    }

    pub fn delete_script_version_by_family(&mut self, family_id: &str, version_hash: &[u8]) {
        let key = keys::encode_script_version_by_family_key(family_id, version_hash);
        self.delete_cf(self.store.cf_script_versions_by_family(), key);
    }

    pub fn put_script_reference_info(
        &mut self,
        hash_type: u8,
        reference_hash: &[u8],
        info: &ScriptReferenceInfo,
    ) {
        assert!(
            info.hash_type == hash_type,
            "put_script_reference_info batch hash_type mismatch: key={}, value={}",
            hash_type,
            info.hash_type
        );
        assert!(
            info.reference_hash.as_slice() == reference_hash,
            "put_script_reference_info batch reference_hash mismatch: key=0x{}, value=0x{}",
            crate::bytes_to_hex(reference_hash),
            crate::bytes_to_hex(&info.reference_hash)
        );
        let key = keys::encode_script_reference_key(hash_type, reference_hash);
        let value = bincode::serialize(info).expect("serialize ScriptReferenceInfo");
        self.put_cf(self.store.cf_script_reference_info(), key, &value);
    }

    pub fn delete_script_reference_info(&mut self, hash_type: u8, reference_hash: &[u8]) {
        let key = keys::encode_script_reference_key(hash_type, reference_hash);
        self.delete_cf(self.store.cf_script_reference_info(), key);
    }

    pub fn put_script_reference_to_version(
        &mut self,
        hash_type: u8,
        reference_hash: &[u8],
        version_hash: &[u8],
    ) {
        assert!(
            version_hash.len() == 32,
            "put_script_reference_to_version expects 32-byte version_hash, got {}",
            version_hash.len()
        );
        let key = keys::encode_script_reference_key(hash_type, reference_hash);
        self.put_cf(
            self.store.cf_script_reference_to_version(),
            key,
            version_hash,
        );
    }

    pub fn delete_script_reference_to_version(&mut self, hash_type: u8, reference_hash: &[u8]) {
        let key = keys::encode_script_reference_key(hash_type, reference_hash);
        self.delete_cf(self.store.cf_script_reference_to_version(), key);
    }

    pub fn put_script_family_by_name(&mut self, family_name: &str, family_id: &str) {
        self.put_cf(
            self.store.cf_script_family_by_name(),
            family_name.as_bytes(),
            family_id.as_bytes(),
        );
    }

    pub fn delete_script_family_by_name(&mut self, family_name: &str) {
        self.delete_cf(
            self.store.cf_script_family_by_name(),
            family_name.as_bytes(),
        );
    }

    // ---- Fiber Channels ----

    /// Read a Fiber channel through this batch's transactional view.
    ///
    /// Staged writes shadow committed RocksDB state, giving every
    /// lifecycle handler one read-your-writes path for the lifetime of the
    /// batch. Committed reads are not cached because only staged mutations may
    /// participate in `StoreBatch::merge_from` last-write-wins ordering.
    pub fn get_fiber_channel(&mut self, channel_id: &[u8]) -> anyhow::Result<Option<FiberChannel>> {
        if let Some(channel) = self.pending_fiber_channels.get(channel_id) {
            return Ok(Some(channel.clone()));
        }

        self.store.get_fiber_channel(channel_id)
    }

    pub fn put_fiber_channel(&mut self, channel_id: &[u8], channel: &FiberChannel) {
        let value = bincode::serialize(channel).expect("serialize FiberChannel");
        self.put_cf(self.store.cf_fiber_channels(), channel_id, &value);
        self.pending_fiber_channels
            .insert(channel_id.to_vec(), channel.clone());
    }

    /// Read the commitment index through this batch's transactional view:
    /// the channel that tracked the commitment cell at
    /// `commitment_tx_hash:commitment_index`.
    pub fn get_fiber_channel_id_by_commitment(
        &mut self,
        commitment_tx_hash: &[u8],
        commitment_index: u32,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        let key = keys::encode_fiber_outpoint(commitment_tx_hash, commitment_index);
        if let Some(channel_id) = self.pending_fiber_channel_by_commitment.get(&key) {
            return Ok(Some(channel_id.clone()));
        }

        self.store
            .get_fiber_channel_id_by_commitment(commitment_tx_hash, commitment_index)
    }

    /// Record that `channel_id` tracks the commitment cell at
    /// `commitment_tx_hash:commitment_index`. Written once, when the cell is
    /// created; its spend leaves the row (only a reorg rollback removes it).
    pub fn put_fiber_channel_by_commitment(
        &mut self,
        commitment_tx_hash: &[u8],
        commitment_index: u32,
        channel_id: &[u8],
    ) {
        let key = keys::encode_fiber_outpoint(commitment_tx_hash, commitment_index);
        self.put_cf(
            self.store.cf_fiber_channel_by_commitment(),
            &key,
            channel_id,
        );
        self.pending_fiber_channel_by_commitment
            .insert(key, channel_id.to_vec());
    }

    pub fn put_addr_fiber_channel(&mut self, lock_hash: &[u8], channel_id: &[u8]) {
        let key = keys::encode_addr_fiber_channel_key(lock_hash, channel_id);
        self.put_cf(self.store.cf_addr_fiber_channels(), key, []);
    }

    // ---- Tracker batch methods ----

    pub fn put_hodl_wave(&mut self, date: &str, wave: &DailyHodlWave) {
        let key = keys::encode_stats_key(keys::stats_prefix::HODL_WAVE, date.as_bytes());
        let value = bincode::serialize(wave).expect("failed to serialize hodl wave");
        self.put_cf(self.store.cf_stats_hodl(), &key, &value);
    }

    /// Stage one creation day's live capacity (`hodl_capacity_by_date`).
    /// Returns the value bytes staged. A day whose capacity reached zero is
    /// deleted, never written as zero.
    pub fn put_hodl_capacity_by_date(
        &mut self,
        day: chrono::NaiveDate,
        capacity: i128,
    ) -> anyhow::Result<usize> {
        let key = crate::tracker_ops::encode_hodl_day_key(day)?;
        let value = crate::tracker_ops::encode_hodl_capacity(day, capacity)?;
        self.put_cf(self.store.cf_hodl_capacity_by_date(), key, value);
        Ok(value.len())
    }

    pub fn delete_hodl_capacity_by_date(&mut self, day: chrono::NaiveDate) -> anyhow::Result<()> {
        let key = crate::tracker_ops::encode_hodl_day_key(day)?;
        self.delete_cf(self.store.cf_hodl_capacity_by_date(), key);
        Ok(())
    }

    /// Stage the HODL tracker's cursor row. Returns the value bytes staged.
    pub fn put_hodl_cursor(&mut self, cursor: &HodlTrackerCursor) -> anyhow::Result<usize> {
        let value = crate::tracker_ops::encode_hodl_cursor(cursor)?;
        self.put_cf(
            self.store.cf_sync_meta(),
            keys::sync_meta_keys::HODL_CURSOR,
            &value,
        );
        Ok(value.len())
    }

    pub fn put_cell_distribution(&mut self, date: &str, snapshot: &DailyCellDistribution) {
        let key = keys::encode_stats_key(keys::stats_prefix::CELL_DISTRIBUTION, date.as_bytes());
        let value = bincode::serialize(snapshot).expect("failed to serialize cell distribution");
        self.put_cf(self.store.cf_stats_hodl(), &key, &value);
    }

    pub fn put_address_cohort(&mut self, date: &str, snapshot: &DailyAddressCohort) {
        let key = keys::encode_stats_key(keys::stats_prefix::ADDR_COHORT, date.as_bytes());
        let value = bincode::serialize(snapshot).expect("failed to serialize address cohort");
        self.put_cf(self.store.cf_stats_hodl(), &key, &value);
    }

    /// Stage one cohort month's `(used_capacity, balance)`
    /// (`cell_dist_cohort_by_month`). Returns the value bytes staged.
    pub fn put_cell_dist_cohort(
        &mut self,
        month: &str,
        used: i128,
        balance: i128,
    ) -> anyhow::Result<usize> {
        let value = crate::tracker_ops::encode_cohort(month, used, balance)?;
        self.put_cf(self.store.cf_cell_dist_cohort_by_month(), month, value);
        Ok(value.len())
    }

    /// Stage the cell-distribution tracker's cursor row. Returns the value
    /// bytes staged.
    pub fn put_cell_dist_cursor(
        &mut self,
        cursor: &CellDistTrackerCursor,
    ) -> anyhow::Result<usize> {
        let value = crate::tracker_ops::encode_cell_dist_cursor(cursor)?;
        self.put_cf(
            self.store.cf_sync_meta(),
            keys::sync_meta_keys::CELL_DIST_CURSOR,
            &value,
        );
        Ok(value.len())
    }

    // ---- Sync meta ----

    /// Publish block-end live-cell summaries as the API-visible current value,
    /// each in its own block's scope (on a live batch the block journal then
    /// holds the current value as of the end of every block, which is how a
    /// rollback restores it); the last one stays current.
    ///
    /// This is a domain-store mutation. It intentionally has no append-only
    /// equivalent: `CF_CELLS` remains immutable cell payload history.
    pub fn put_live_cell_summary_snapshots(
        &mut self,
        summaries: &[LiveCellSummary],
    ) -> anyhow::Result<()> {
        if !self.store.has_cf(crate::CF_SYNC_META) {
            anyhow::bail!(
                "live-cell summaries belong to the domain store; sync_meta is unavailable in this store class"
            );
        }
        if summaries.is_empty() {
            anyhow::bail!("cannot publish an empty live-cell summary snapshot sequence");
        }

        let mut previous_block: Option<i64> = None;
        for summary in summaries {
            summary.validate()?;
            if let Some(previous_block) = previous_block {
                let expected = previous_block.checked_add(1).ok_or_else(|| {
                    anyhow::anyhow!(
                        "live-cell summary block sequence overflow after block {}",
                        previous_block
                    )
                })?;
                if summary.tip_block_number != expected {
                    anyhow::bail!(
                        "non-consecutive live-cell summary sequence: previous_block={} expected_block={} actual_block={}",
                        previous_block,
                        expected,
                        summary.tip_block_number,
                    );
                }
            }

            let value = bincode::serialize(summary).map_err(|error| {
                anyhow::anyhow!(
                    "failed to serialize live-cell summary: block={} error={}",
                    summary.tip_block_number,
                    error,
                )
            })?;
            let mut scope = self.at(summary.tip_block_number);
            if previous_block.is_none() {
                scope.put_sync_meta(keys::sync_meta_keys::LIVE_CELL_SUMMARY_INITIALIZED, &[1u8]);
            }
            scope.put_sync_meta(keys::sync_meta_keys::LIVE_CELL_SUMMARY_CURRENT, &value);
            previous_block = Some(summary.tip_block_number);
        }
        Ok(())
    }

    pub fn delete_live_cell_summary_current(&mut self) -> anyhow::Result<()> {
        if !self.store.has_cf(crate::CF_SYNC_META) {
            anyhow::bail!(
                "live-cell summaries belong to the domain store; sync_meta is unavailable in this store class"
            );
        }
        self.delete_sync_meta(keys::sync_meta_keys::LIVE_CELL_SUMMARY_CURRENT);
        Ok(())
    }

    pub fn put_sync_meta(&mut self, key: &[u8], value: &[u8]) {
        self.put_cf(self.store.cf_sync_meta(), key, value);
    }

    pub fn delete_sync_meta(&mut self, key: &[u8]) {
        self.delete_cf(self.store.cf_sync_meta(), key);
    }
}

/// Merge `source` WriteBatch into `target` using byte-level concatenation.
///
/// Uses the RocksDB WriteBatch wire format:
///   [0..8]  sequence number (u64 LE) — target's preserved
///   [8..12] operation count (u32 LE) — summed
///   [12..]  serialized operations  — concatenated
///
/// This is the same technique as `StoreBatch::merge_from` but operates on
/// raw `WriteBatch` without requiring a store reference.
pub fn merge_write_batches(target: &mut WriteBatch, source: WriteBatch) {
    if source.is_empty() {
        return;
    }
    if target.is_empty() {
        *target = source;
        return;
    }
    let target_data = target.data();
    let source_data = source.data();

    let target_count = u32::from_le_bytes(
        target_data[8..12]
            .try_into()
            .expect("WriteBatch header must be at least 12 bytes"),
    );
    let source_count = u32::from_le_bytes(
        source_data[8..12]
            .try_into()
            .expect("WriteBatch header must be at least 12 bytes"),
    );
    let total_count = target_count
        .checked_add(source_count)
        .expect("WriteBatch merge: operation count overflow");

    let mut merged = Vec::with_capacity(target_data.len() + source_data.len() - 12);
    merged.extend_from_slice(&target_data[..8]);
    merged.extend_from_slice(&total_count.to_le_bytes());
    merged.extend_from_slice(&target_data[12..]);
    merged.extend_from_slice(&source_data[12..]);

    *target = WriteBatch::from_data(&merged);
}

/// Pack multiple WriteBatch fragments into one batch with a single linear pass.
///
/// Empty batches are ignored. Operation order is preserved exactly as provided.
/// The resulting batch preserves the header sequence bytes from the first
/// non-empty batch and recomputes the total entry count once.
pub fn pack_write_batches_in_order(batches: Vec<WriteBatch>) -> WriteBatch {
    let mut non_empty_batches = batches
        .into_iter()
        .filter(|batch| !batch.is_empty())
        .collect::<Vec<_>>();

    if non_empty_batches.is_empty() {
        return WriteBatch::default();
    }

    if non_empty_batches.len() == 1 {
        return non_empty_batches
            .pop()
            .expect("non-empty batch collection must contain one batch");
    }

    let first_data = non_empty_batches[0].data();
    let mut total_count = u32::from_le_bytes(
        first_data[8..12]
            .try_into()
            .expect("WriteBatch header must be at least 12 bytes"),
    );
    let mut total_len = first_data.len();

    for batch in non_empty_batches.iter().skip(1) {
        let data = batch.data();
        let batch_count = u32::from_le_bytes(
            data[8..12]
                .try_into()
                .expect("WriteBatch header must be at least 12 bytes"),
        );
        total_count = total_count
            .checked_add(batch_count)
            .expect("WriteBatch pack: operation count overflow");
        total_len = total_len
            .checked_add(data.len() - 12)
            .expect("WriteBatch pack: serialized byte length overflow");
    }

    let mut packed = Vec::with_capacity(total_len);
    packed.extend_from_slice(&first_data[..8]);
    packed.extend_from_slice(&total_count.to_le_bytes());
    packed.extend_from_slice(&first_data[12..]);

    for batch in non_empty_batches.iter().skip(1) {
        packed.extend_from_slice(&batch.data()[12..]);
    }

    WriteBatch::from_data(&packed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CF_CELLS;
    use tempfile::TempDir;

    /// A journaled batch's `Journal`-class writes live in its block overlay:
    /// extracting a plain `WriteBatch` would drop them and their journal
    /// entries, so it is refused.
    #[test]
    fn into_write_batch_refuses_a_journaled_batch() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let overlay = crate::block_overlay::SharedBlockOverlay::new(&store).unwrap();
        let mut batch = StoreBatch::journaled(&store, &overlay, 0);
        batch.at(4).put_sync_meta(b"key", b"value");
        let Err(error) = batch.into_write_batch() else {
            panic!("a journaled batch must not become a plain WriteBatch");
        };
        assert!(error.to_string().contains("journaled batch"), "{error}");

        let mut plain = StoreBatch::new(&store);
        plain.put_sync_meta(b"key", b"value");
        assert_eq!(plain.into_write_batch().unwrap().len(), 1);
    }

    #[test]
    fn test_batch_commit() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let mut batch = StoreBatch::new(&store);
        let header = CachedBlockHeader {
            hash: vec![1u8; 32],
            timestamp: 1000,
            epoch_number: 1,
            epoch_index: 0,
            epoch_length: 1800,
            dao: vec![0u8; 32],
            transactions_count: 5,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1000,
        };
        batch.put_block_header(0, &header);
        assert!(!batch.is_empty());
        batch.commit().unwrap();

        let cf = store.cf_block_headers();
        let key = keys::encode_block_num(0);
        let val = store.get_cf(cf, &key).unwrap();
        assert!(val.is_some());

        let decoded: CachedBlockHeader = bincode::deserialize(&val.unwrap()).unwrap();
        assert_eq!(decoded.timestamp, 1000);
        assert_eq!(decoded.transactions_count, 5);
    }

    #[test]
    fn test_batch_atomicity() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        // Write some data
        let mut batch = StoreBatch::new(&store);
        batch.put_sync_meta(b"key1", b"val1");
        batch.put_sync_meta(b"key2", b"val2");
        batch.commit().unwrap();

        // Verify both written
        let cf = store.cf_sync_meta();
        assert!(store.get_cf(cf, b"key1").unwrap().is_some());
        assert!(store.get_cf(cf, b"key2").unwrap().is_some());
    }

    #[test]
    fn test_commit_synced_persists_batch() {
        // Fix A (cross-store durability ordering): the live-sync finalize commits the
        // append-only cell-payload batch with commit_synced() (WAL fsync) *before* the
        // domain batch that advances the recovery-trusted sync tip. That guarantees a
        // durable domain tip always implies durable append-only payloads, so resume
        // from tip is crash-safe. Here we assert the synced commit round-trips; the
        // fsync durability itself is enforced by WriteOptions::set_sync and cannot be
        // observed in-process.
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let mut batch = StoreBatch::new(&store);
        batch.put_sync_meta(b"synced_key", b"synced_val");
        batch.commit_synced().unwrap();

        let cf = store.cf_sync_meta();
        assert_eq!(
            store.get_cf(cf, b"synced_key").unwrap().as_deref(),
            Some(b"synced_val".as_slice())
        );
    }

    #[test]
    fn test_cell_write_and_delete() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let tx_hash = [42u8; 32];
        let info = LiveCellInfo {
            capacity: 10000,
            lock_code_hash: [2u8; 32],
            lock_hash_type: 1,
            lock_args: vec![3u8; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        };

        let mut batch = StoreBatch::new(&store);
        batch.put_cell(&tx_hash, 0, &info, 1);
        batch.commit().unwrap();

        let key = keys::encode_outpoint(&tx_hash, 0);
        assert!(store.get_cf(store.cf_live_cells(), &key).unwrap().is_some());

        let mut batch = StoreBatch::new(&store);
        batch.delete_cell(&tx_hash, 0);
        batch.commit().unwrap();

        assert!(store.get_cf(store.cf_live_cells(), &key).unwrap().is_none());
    }

    #[test]
    fn test_consumed_cell_writes_metadata() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let tx_hash = [0x33u8; 32];
        let info = LiveCellInfo {
            capacity: 10000,
            lock_code_hash: [2u8; 32],
            lock_hash_type: 1,
            lock_args: vec![3u8; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        };

        let mut batch = StoreBatch::new(&store);
        batch.put_consumed_cell(&tx_hash, 0, &info, 1, 22, 4);
        batch.commit().unwrap();

        let outpoint_key = keys::encode_outpoint(&tx_hash, 0);
        let meta = store
            .get_cf(store.cf_consumed_cells(), &outpoint_key)
            .unwrap()
            .unwrap();
        let decoded = crate::types::decode_consumed_cell_meta(&meta).unwrap();
        assert_eq!(decoded.created_at_block, 1);
        assert_eq!(decoded.consumed_at_block, 22);
        assert_eq!(decoded.consumed_tx_idx, 4);
    }

    #[test]
    fn test_token_transfers_count_batch_write() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let type_hash = [0xAAu8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_token_transfers_count(&type_hash, 123);
        batch.commit().unwrap();

        let key = keys::encode_token_transfers_key(&type_hash);
        let val = store.get_cf(store.cf_stats_token(), &key).unwrap().unwrap();
        assert_eq!(i64::from_le_bytes(val[..8].try_into().unwrap()), 123);
    }

    #[test]
    fn test_token_hourly_transfer_batch_write() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let type_hash = [0xBBu8; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_token_hourly_transfer(&type_hash, 500_000, 7);
        batch.commit().unwrap();

        let key = keys::encode_token_hourly_key(&type_hash, 500_000);
        let val = store.get_cf(store.cf_stats_token(), &key).unwrap().unwrap();
        assert_eq!(i64::from_le_bytes(val[..8].try_into().unwrap()), 7);
    }

    #[test]
    fn test_put_addr_tx_stores_serialized_value() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let lock = [0xAD; 32];
        let addr_tx_value = AddrTxValue::new(500, false, true, 0);

        let mut batch = StoreBatch::new(&store);
        batch.put_addr_tx(&lock, 100, 0, &addr_tx_value);
        batch.commit().unwrap();

        let key = keys::encode_addr_tx_key(&lock, 100, 0);
        let raw = store.get_cf(store.cf_addr_txs(), &key).unwrap().unwrap();
        let decoded: AddrTxValue = bincode::deserialize(&raw).unwrap();
        assert_eq!(decoded, addr_tx_value);
    }

    // Activity list tests moved to activity_ops.rs tests module.

    #[test]
    fn test_append_only_batch_rejects_duplicate_key_in_same_commit() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_append_only(dir.path()).unwrap();

        let info = LiveCellInfo {
            capacity: 10000,
            lock_code_hash: [2u8; 32],
            lock_hash_type: 1,
            lock_args: vec![3u8; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        };

        let mut batch = StoreBatch::new(&store);
        batch
            .put_cell_payload_by_outpoint(&[0xA1; 32], 0, &info)
            .unwrap();
        batch
            .put_cell_payload_by_outpoint(&[0xA1; 32], 0, &info)
            .unwrap();
        let err = batch.commit().unwrap_err();
        assert!(err
            .to_string()
            .contains("append-only batch duplicate key blocked"));
    }

    #[test]
    fn test_script_family_and_reference_delete_helpers_batch_roundtrip() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let family = ScriptFamilyInfo {
            family_id: "family/default-lock".to_string(),
            name: "Default Lock".to_string(),
            ..Default::default()
        };
        let reference = ScriptReferenceInfo {
            reference_hash: vec![0x33; 32],
            hash_type: 1,
            ..Default::default()
        };

        let mut batch = StoreBatch::new(&store);
        batch.put_script_family(&family.family_id, &family);
        batch.put_script_version_by_family(&family.family_id, &[0x11; 32]);
        batch.put_script_family_by_name(&family.name, &family.family_id);
        batch.put_script_reference_info(reference.hash_type, &reference.reference_hash, &reference);
        batch.put_script_reference_to_version(
            reference.hash_type,
            &reference.reference_hash,
            &[0x55; 32],
        );
        batch.commit().unwrap();

        let mut delete_batch = StoreBatch::new(&store);
        delete_batch.delete_script_version_by_family(&family.family_id, &[0x11; 32]);
        delete_batch.delete_script_family_by_name(&family.name);
        delete_batch.delete_script_reference_info(reference.hash_type, &reference.reference_hash);
        delete_batch
            .delete_script_reference_to_version(reference.hash_type, &reference.reference_hash);
        delete_batch.commit().unwrap();

        assert!(store
            .list_script_version_hashes_by_family(&family.family_id)
            .unwrap()
            .is_empty());
        assert!(store
            .get_script_family_id_by_name(&family.name)
            .unwrap()
            .is_none());
        assert!(store
            .get_script_reference_info(reference.hash_type, &reference.reference_hash)
            .unwrap()
            .is_none());
        assert!(store
            .get_script_reference_version_hash(reference.hash_type, &reference.reference_hash)
            .unwrap()
            .is_none());
    }

    #[test]
    #[should_panic(expected = "put_script_family batch family_id mismatch")]
    fn test_put_script_family_batch_rejects_mismatched_family_id() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let family = ScriptFamilyInfo {
            family_id: "family/actual".to_string(),
            name: "Default Lock".to_string(),
            ..Default::default()
        };

        let mut batch = StoreBatch::new(&store);
        batch.put_script_family("family/requested", &family);
    }

    #[test]
    #[should_panic(expected = "put_script_reference_info batch hash_type mismatch")]
    fn test_put_script_reference_info_batch_rejects_hash_type_mismatch() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let reference = ScriptReferenceInfo {
            reference_hash: vec![0x33; 32],
            hash_type: 2,
            ..Default::default()
        };

        let mut batch = StoreBatch::new(&store);
        batch.put_script_reference_info(1, &reference.reference_hash, &reference);
    }

    #[test]
    #[should_panic(expected = "put_script_reference_info batch reference_hash mismatch")]
    fn test_put_script_reference_info_batch_rejects_reference_hash_mismatch() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let reference = ScriptReferenceInfo {
            reference_hash: vec![0x33; 32],
            hash_type: 1,
            ..Default::default()
        };

        let mut batch = StoreBatch::new(&store);
        batch.put_script_reference_info(1, &[0x44; 32], &reference);
    }

    #[test]
    fn test_append_only_cell_rejects_overwrite() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_append_only(dir.path()).unwrap();

        let info = LiveCellInfo {
            capacity: 10000,
            lock_code_hash: [2u8; 32],
            lock_hash_type: 1,
            lock_args: vec![3u8; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        };

        let mut batch = StoreBatch::new(&store);
        batch
            .put_cell_payload_by_outpoint(&[0x11; 32], 0, &info)
            .unwrap();
        batch.commit().unwrap();

        // Overwrite with a DIFFERENT value should be rejected
        let mut different_info = info.clone();
        different_info.capacity = 99999;
        let mut overwrite_batch = StoreBatch::new(&store);
        overwrite_batch
            .put_cell_payload_by_outpoint(&[0x11; 32], 0, &different_info)
            .unwrap();
        let err = overwrite_batch.commit().unwrap_err();
        assert!(err.to_string().contains("append-only overwrite blocked"));
    }

    /// A collection activity row is keyed by its transaction's position and
    /// stores only the actions; a second write at the position replaces the
    /// first (a block hash is the header's, never a competing row's).
    #[test]
    fn a_collection_activity_row_stores_only_its_actions_at_its_position() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let collection_id = [0x12u8; 32];
        let entry = |block_hash: u8, action| ObjectCollectionActivityEntry {
            tx_hash: vec![0x44; 32],
            block_hash: vec![block_hash; 32],
            timestamp_ms: 1_700_000_000_100,
            actions: vec![action],
        };

        let mut batch = StoreBatch::new(&store);
        batch.put_object_collection_activity(
            &collection_id,
            100,
            0,
            &entry(0x31, AssetAction::Mint),
        );
        batch.put_object_collection_activity(
            &collection_id,
            100,
            0,
            &entry(0x32, AssetAction::Transfer),
        );
        crate::object_ops::test_support::index_collection_activity(
            &mut batch,
            100,
            0,
            &entry(0x32, AssetAction::Transfer),
        );
        batch.commit().unwrap();

        let key = keys::encode_object_collection_activity_key(&collection_id, 100, 0);
        assert_eq!(
            store
                .get_cf(store.cf_object_collection_activities(), &key)
                .unwrap()
                .unwrap(),
            bincode::serialize(&vec![AssetAction::Transfer]).unwrap()
        );
        let rows = store
            .list_object_collection_activities(&collection_id, 10, None, None)
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].2.block_hash, vec![0x32; 32]);
        assert_eq!(rows[0].2.actions, vec![AssetAction::Transfer]);
    }

    /// P3.4: the append-only replay probe costs ONE `multi_get_cf`, not one
    /// `get_cf` per key.
    ///
    /// During the 2026-09-22 catch-up each live batch probed 14,000-17,000
    /// keys one at a time against the 111 GB append-only store, inside the
    /// commit window. The semantics are unchanged (same value skips, different
    /// value bails, duplicate key in one batch bails) — only the number of
    /// round trips is.
    #[test]
    fn commit_inner_probe_uses_single_multi_get() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_append_only(dir.path()).unwrap();
        let info = LiveCellInfo {
            capacity: 10_000,
            lock_code_hash: [2u8; 32],
            lock_hash_type: 1,
            lock_args: vec![3u8; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        };

        const CELLS: u8 = 64;
        let mut batch = StoreBatch::new(&store);
        for index in 0..CELLS {
            batch
                .put_cell_payload_by_outpoint(&[index; 32], 0, &info)
                .unwrap();
        }
        store.reset_read_call_counters();
        batch.commit().unwrap();

        let (get_cf_calls, multi_get_cf_calls) = store.read_call_counts();
        assert_eq!(
            get_cf_calls, 0,
            "the probe must not point-read one key at a time"
        );
        assert_eq!(
            multi_get_cf_calls, 1,
            "the probe must be a single multi_get for the whole batch"
        );

        // Same batch replayed: identical values are still skipped, still with
        // one probe.
        let mut replay = StoreBatch::new(&store);
        for index in 0..CELLS {
            replay
                .put_cell_payload_by_outpoint(&[index; 32], 0, &info)
                .unwrap();
        }
        store.reset_read_call_counters();
        replay.commit().unwrap();
        let (get_cf_calls, multi_get_cf_calls) = store.read_call_counts();
        assert_eq!(get_cf_calls, 0);
        assert_eq!(multi_get_cf_calls, 1);

        for index in 0..CELLS {
            let key = keys::encode_outpoint(&[index; 32], 0);
            assert!(store.get_cf(store.cf_cells(), &key).unwrap().is_some());
        }
    }

    /// A replay window can carry 14,000-17,000 cell payloads. Probing them in
    /// one `multi_get` materialises every existing value at once; the probe is
    /// chunked so peak memory is bounded by the chunk, not by the batch.
    #[test]
    fn commit_inner_probe_chunks_a_batch_larger_than_the_probe_chunk() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_append_only(dir.path()).unwrap();
        let info = LiveCellInfo {
            capacity: 10_000,
            lock_code_hash: [2u8; 32],
            lock_hash_type: 1,
            lock_args: vec![3u8; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        };

        // One and a bit chunks' worth of distinct outpoints.
        let cells = APPEND_PROBE_CHUNK_KEYS + 17;
        let mut batch = StoreBatch::new(&store);
        for index in 0..cells {
            let mut tx_hash = [0u8; 32];
            tx_hash[..4].copy_from_slice(&(index as u32).to_le_bytes());
            batch
                .put_cell_payload_by_outpoint(&tx_hash, 0, &info)
                .unwrap();
        }
        store.reset_read_call_counters();
        batch.commit().unwrap();

        let (get_cf_calls, multi_get_cf_calls) = store.read_call_counts();
        assert_eq!(get_cf_calls, 0);
        assert_eq!(
            multi_get_cf_calls, 2,
            "{cells} keys must be probed in ceil({cells}/{APPEND_PROBE_CHUNK_KEYS}) batched reads"
        );

        // Replay is still idempotent across the chunk boundary.
        let mut replay = StoreBatch::new(&store);
        for index in 0..cells {
            let mut tx_hash = [0u8; 32];
            tx_hash[..4].copy_from_slice(&(index as u32).to_le_bytes());
            replay
                .put_cell_payload_by_outpoint(&tx_hash, 0, &info)
                .unwrap();
        }
        replay.commit().unwrap();

        // A changed value on the far side of the chunk boundary still bails.
        let mut overwrite = StoreBatch::new(&store);
        let mut tx_hash = [0u8; 32];
        tx_hash[..4].copy_from_slice(&((cells - 1) as u32).to_le_bytes());
        let mut changed = info.clone();
        changed.capacity = 20_000;
        overwrite
            .put_cell_payload_by_outpoint(&tx_hash, 0, &changed)
            .unwrap();
        let err = overwrite.commit().unwrap_err();
        assert!(err.to_string().contains("append-only overwrite blocked"));
    }

    #[test]
    fn test_append_only_batch_allows_idempotent_replay_existing_value() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_append_only(dir.path()).unwrap();

        let info = LiveCellInfo {
            capacity: 10000,
            lock_code_hash: [2u8; 32],
            lock_hash_type: 1,
            lock_args: vec![3u8; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        };

        let mut first_batch = StoreBatch::new(&store);
        first_batch
            .put_cell_payload_by_outpoint(&[0xA1; 32], 0, &info)
            .unwrap();
        first_batch.commit().unwrap();

        // Replay with identical value should succeed (idempotent)
        let mut replay_batch = StoreBatch::new(&store);
        replay_batch
            .put_cell_payload_by_outpoint(&[0xA1; 32], 0, &info)
            .unwrap();
        replay_batch.commit().unwrap();

        // Cell should still be readable
        let key = keys::encode_outpoint(&[0xA1; 32], 0);
        let val = store.get_cf(store.cf_cells(), &key).unwrap();
        assert!(val.is_some());
    }

    #[test]
    fn test_append_only_cell_payload_ignores_created_at_block_differences() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_append_only(dir.path()).unwrap();

        let info = LiveCellInfo {
            capacity: 10000,
            lock_code_hash: [2u8; 32],
            lock_hash_type: 1,
            lock_args: vec![3u8; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        };

        let mut first_batch = StoreBatch::new(&store);
        first_batch
            .put_cell_payload_by_outpoint(&[0xB1; 32], 0, &info)
            .unwrap();
        first_batch.commit().unwrap();

        let replay = info.clone();
        let mut replay_batch = StoreBatch::new(&store);
        replay_batch
            .put_cell_payload_by_outpoint(&[0xB1; 32], 0, &replay)
            .unwrap();
        replay_batch.commit().unwrap();

        let key = keys::encode_outpoint(&[0xB1; 32], 0);
        let stored = store.get_cf(store.cf_cells(), &key).unwrap().unwrap();
        let payload = LiveCellInfo::decode(&stored).unwrap();
        assert_eq!(payload, info);
    }

    #[test]
    fn test_put_cell_raw_key_produces_same_result() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let tx_hash = [0x33u8; 32];
        let output_index: i16 = 2;
        let raw_key = keys::encode_outpoint(&tx_hash, output_index);

        let info = LiveCellInfo {
            capacity: 50000,
            lock_code_hash: [2u8; 32],
            lock_hash_type: 1,
            lock_args: vec![3u8; 20],
            type_code_hash: Some([5u8; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![6u8; 32]),
            data_size: 64,
            udt_amount: Some(999),
            data_hash: None,
        };

        let mut batch = StoreBatch::new(&store);
        batch.put_cell_raw_key(&raw_key, &info, 7);
        batch.commit().unwrap();

        // Verify readable via standard get_cell (which encodes the key internally)
        let cell = store.get_cell(&tx_hash, output_index, &store).unwrap();
        assert!(cell.is_some());
        let cell = cell.unwrap();
        assert_eq!(cell.capacity, 50000);
        assert_eq!(cell.created_at_block, 7);
        assert_eq!(cell.udt_amount, Some(999));
        assert_eq!(cell.data_size, 64);

        // Verify live marker exists
        assert!(store
            .get_cf(store.cf_live_cells(), &raw_key)
            .unwrap()
            .is_some());
    }

    #[test]
    fn test_put_cell_raw_key_matches_put_cell() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let tx_hash_a = [0xAAu8; 32];
        let tx_hash_b = [0xBBu8; 32];
        let output_index: i16 = 1;

        let info = LiveCellInfo {
            capacity: 10000,
            lock_code_hash: [2u8; 32],
            lock_hash_type: 1,
            lock_args: vec![3u8; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        };

        // Write cell A via put_cell (original method)
        let mut batch_a = StoreBatch::new(&store);
        batch_a.put_cell(&tx_hash_a, output_index, &info, 3);
        batch_a.commit().unwrap();

        // Write cell B via put_cell_raw_key
        let raw_key_b = keys::encode_outpoint(&tx_hash_b, output_index);
        let mut batch_b = StoreBatch::new(&store);
        batch_b.put_cell_raw_key(&raw_key_b, &info, 3);
        batch_b.commit().unwrap();

        // Both should be readable and produce identical cell info
        let cell_a = store
            .get_cell(&tx_hash_a, output_index, &store)
            .unwrap()
            .unwrap();
        let cell_b = store
            .get_cell(&tx_hash_b, output_index, &store)
            .unwrap()
            .unwrap();
        assert_eq!(cell_a.capacity, cell_b.capacity);
        assert_eq!(cell_a.created_at_block, cell_b.created_at_block);
        assert_eq!(cell_a.lock_script_hash(), cell_b.lock_script_hash());

        // Both should have live markers
        let key_a = keys::encode_outpoint(&tx_hash_a, output_index);
        assert!(store
            .get_cf(store.cf_live_cells(), &key_a)
            .unwrap()
            .is_some());
        assert!(store
            .get_cf(store.cf_live_cells(), &raw_key_b)
            .unwrap()
            .is_some());
    }

    #[test]
    fn test_consume_cell_raw_key_matches_consume_cell() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let tx_hash = [0xCCu8; 32];
        let output_index: i16 = 0;
        let consumed_tx_idx = 3;

        let info = LiveCellInfo {
            capacity: 20000,
            lock_code_hash: [2u8; 32],
            lock_hash_type: 1,
            lock_args: vec![3u8; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        };

        // First, insert the cell as live
        let raw_key = keys::encode_outpoint(&tx_hash, output_index);
        let mut batch = StoreBatch::new(&store);
        batch.put_cell_raw_key(&raw_key, &info, 5);
        batch.commit().unwrap();

        // Verify live marker exists
        assert!(store
            .get_cf(store.cf_live_cells(), &raw_key)
            .unwrap()
            .is_some());

        // Consume via raw-key methods
        let mut batch = StoreBatch::new(&store);
        batch.put_consumed_cell_raw_key(&raw_key, &info, 5, 10, consumed_tx_idx);
        batch.delete_cell_raw_key(&raw_key);
        batch.commit().unwrap();

        // Verify live marker is gone
        assert!(store
            .get_cf(store.cf_live_cells(), &raw_key)
            .unwrap()
            .is_none());

        // Verify consumed cell metadata is written correctly
        let meta_bytes = store
            .get_cf(store.cf_consumed_cells(), &raw_key)
            .unwrap()
            .unwrap();
        let meta = crate::types::decode_consumed_cell_meta(&meta_bytes).unwrap();
        assert_eq!(meta.created_at_block, 5);
        assert_eq!(meta.consumed_at_block, 10);
        assert_eq!(meta.consumed_tx_idx, consumed_tx_idx);

        // Verify canonical cell payload is still present in CF_CELLS
        let cell_bytes = store.get_cf(store.cf_cells(), &raw_key).unwrap().unwrap();
        let cell = LiveCellInfo::decode(&cell_bytes).unwrap();
        assert_eq!(cell.capacity, 20000);
        assert_eq!(cell.lock_script_hash(), info.lock_script_hash());
    }

    #[test]
    fn test_delete_cell_raw_key_removes_live_marker() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let tx_hash = [0xEEu8; 32];
        let output_index: i16 = 3;
        let raw_key = keys::encode_outpoint(&tx_hash, output_index);

        let info = LiveCellInfo {
            capacity: 30000,
            lock_code_hash: [2u8; 32],
            lock_hash_type: 1,
            lock_args: vec![3u8; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        };

        let mut batch = StoreBatch::new(&store);
        batch.put_cell_raw_key(&raw_key, &info, 1);
        batch.commit().unwrap();

        assert!(store
            .get_cf(store.cf_live_cells(), &raw_key)
            .unwrap()
            .is_some());

        let mut batch = StoreBatch::new(&store);
        batch.delete_cell_raw_key(&raw_key);
        batch.commit().unwrap();

        assert!(store
            .get_cf(store.cf_live_cells(), &raw_key)
            .unwrap()
            .is_none());
    }

    // ---- merge_from tests ----

    #[test]
    fn test_merge_domain_batches() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let mut a = StoreBatch::new(&store);
        let mut b = StoreBatch::new(&store);

        a.put_tx_hash_map(&[0x11; 32], 1, 0);
        b.put_tx_hash_map(&[0x22; 32], 2, 0);

        assert_eq!(a.len(), 1);
        assert_eq!(b.len(), 1);

        a.merge_from(b);
        assert_eq!(a.len(), 2);

        // Commit and verify both writes landed
        a.commit().unwrap();
        assert!(store.get_tx_location(&[0x11; 32]).unwrap().is_some());
        assert!(store.get_tx_location(&[0x22; 32]).unwrap().is_some());

        let (block1, idx1) = store.get_tx_location(&[0x11; 32]).unwrap().unwrap();
        assert_eq!(block1, 1);
        assert_eq!(idx1, 0);

        let (block2, idx2) = store.get_tx_location(&[0x22; 32]).unwrap().unwrap();
        assert_eq!(block2, 2);
        assert_eq!(idx2, 0);
    }

    #[test]
    fn test_merge_into_empty_batch() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let mut a = StoreBatch::new(&store);
        let mut b = StoreBatch::new(&store);

        b.put_tx_hash_map(&[0x33; 32], 3, 1);
        assert_eq!(a.len(), 0);
        assert_eq!(b.len(), 1);

        a.merge_from(b);
        assert_eq!(a.len(), 1);

        a.commit().unwrap();
        let (block, idx) = store.get_tx_location(&[0x33; 32]).unwrap().unwrap();
        assert_eq!(block, 3);
        assert_eq!(idx, 1);
    }

    #[test]
    fn test_merge_empty_into_nonempty() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let mut a = StoreBatch::new(&store);
        let b = StoreBatch::new(&store);

        a.put_tx_hash_map(&[0x44; 32], 4, 2);
        assert_eq!(a.len(), 1);
        assert_eq!(b.len(), 0);

        a.merge_from(b);
        assert_eq!(a.len(), 1);

        a.commit().unwrap();
        let (block, idx) = store.get_tx_location(&[0x44; 32]).unwrap().unwrap();
        assert_eq!(block, 4);
        assert_eq!(idx, 2);
    }

    #[test]
    fn test_merge_multiple_batches() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let mut a = StoreBatch::new(&store);
        let mut b = StoreBatch::new(&store);
        let mut c = StoreBatch::new(&store);

        a.put_tx_hash_map(&[0x01; 32], 10, 0);
        b.put_tx_hash_map(&[0x02; 32], 20, 0);
        b.put_tx_hash_map(&[0x03; 32], 30, 0);
        c.put_tx_hash_map(&[0x04; 32], 40, 0);

        a.merge_from(b);
        a.merge_from(c);
        assert_eq!(a.len(), 4);

        a.commit().unwrap();
        for (hash_byte, expected_block) in [(0x01, 10), (0x02, 20), (0x03, 30), (0x04, 40)] {
            let (block, _) = store
                .get_tx_location(&[hash_byte; 32])
                .unwrap()
                .unwrap_or_else(|| panic!("tx 0x{hash_byte:02x} not found"));
            assert_eq!(block, expected_block);
        }
    }

    #[test]
    fn test_merge_cross_cf_operations() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();

        let mut a = StoreBatch::new(&store);
        let mut b = StoreBatch::new(&store);

        // Batch a: block header
        let header = CachedBlockHeader {
            hash: vec![0xAA; 32],
            timestamp: 9999,
            epoch_number: 1,
            epoch_index: 0,
            epoch_length: 1800,
            dao: vec![0u8; 32],
            transactions_count: 2,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 9999,
        };
        a.put_block_header(42, &header);

        // Batch b: tx hash map + sync meta
        b.put_tx_hash_map(&[0xBB; 32], 42, 0);
        b.put_sync_meta(b"tip", b"42");

        a.merge_from(b);
        a.commit().unwrap();

        // Verify block header
        let key = keys::encode_block_num(42);
        let val = store
            .get_cf(store.cf_block_headers(), &key)
            .unwrap()
            .unwrap();
        let decoded: CachedBlockHeader = bincode::deserialize(&val).unwrap();
        assert_eq!(decoded.timestamp, 9999);

        // Verify tx hash map
        let (block, idx) = store.get_tx_location(&[0xBB; 32]).unwrap().unwrap();
        assert_eq!(block, 42);
        assert_eq!(idx, 0);

        // Verify sync meta
        let val = store.get_cf(store.cf_sync_meta(), b"tip").unwrap().unwrap();
        assert_eq!(&val[..], b"42");
    }

    #[test]
    #[should_panic(expected = "both batches must reference the same CkbadgerStore")]
    fn test_merge_different_stores_panics() {
        let dir_a = TempDir::new().unwrap();
        let dir_b = TempDir::new().unwrap();
        let store_a = CkbadgerStore::open_test_unified(dir_a.path()).unwrap();
        let store_b = CkbadgerStore::open_test_unified(dir_b.path()).unwrap();

        let mut a = StoreBatch::new(&store_a);
        let b = StoreBatch::new(&store_b);
        a.merge_from(b);
    }

    #[test]
    fn test_append_only_batch_len_no_double_counting() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_append_only(dir.path()).unwrap();

        let info = LiveCellInfo {
            capacity: 10000,
            lock_code_hash: [2u8; 32],
            lock_hash_type: 1,
            lock_args: vec![3u8; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        };

        let mut batch = StoreBatch::new(&store);
        assert_eq!(batch.len(), 0);
        assert!(batch.is_empty());

        batch
            .put_cell_payload_by_outpoint(&[0xA1; 32], 0, &info)
            .unwrap();
        assert_eq!(batch.len(), 1);
        assert!(!batch.is_empty());

        batch
            .put_cell_payload_by_outpoint(&[0xA2; 32], 0, &info)
            .unwrap();
        assert_eq!(batch.len(), 2);

        batch
            .put_cell_payload_by_outpoint(&[0xA3; 32], 0, &info)
            .unwrap();
        assert_eq!(batch.len(), 3);
    }

    #[test]
    fn test_append_only_raw_cf_name_put_rejects_overwrite() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_append_only(dir.path()).unwrap();

        let mut first_batch = StoreBatch::new(&store);
        first_batch
            .put_raw_cf_by_name(CF_CELLS, b"k1", b"v1")
            .expect("first append-only put");
        first_batch.commit().unwrap();

        let mut overwrite_batch = StoreBatch::new(&store);
        overwrite_batch
            .put_raw_cf_by_name(CF_CELLS, b"k1", b"v2")
            .expect("overwrite append-only put");
        let err = overwrite_batch.commit().unwrap_err();
        assert!(err.to_string().contains("append-only overwrite blocked"));
    }

    #[test]
    fn merge_write_batches_concatenates_entries() {
        let mut a = rocksdb::WriteBatch::default();
        a.put(b"k1", b"v1");
        a.put(b"k2", b"v2");
        let mut b = rocksdb::WriteBatch::default();
        b.put(b"k3", b"v3");

        merge_write_batches(&mut a, b);
        assert_eq!(a.len(), 3);
    }

    #[test]
    fn merge_write_batches_into_empty() {
        let mut a = rocksdb::WriteBatch::default();
        let mut b = rocksdb::WriteBatch::default();
        b.put(b"k1", b"v1");

        merge_write_batches(&mut a, b);
        assert_eq!(a.len(), 1);
    }

    #[test]
    fn merge_write_batches_from_empty_noop() {
        let mut a = rocksdb::WriteBatch::default();
        a.put(b"k1", b"v1");
        let b = rocksdb::WriteBatch::default();

        merge_write_batches(&mut a, b);
        assert_eq!(a.len(), 1);
    }

    #[test]
    fn pack_write_batches_in_order_preserves_entry_order() {
        let mut first = rocksdb::WriteBatch::default();
        first.put(b"k1", b"v1");

        let mut second = rocksdb::WriteBatch::default();
        second.delete(b"k2");

        let mut third = rocksdb::WriteBatch::default();
        third.put(b"k3", b"v3");

        let packed = pack_write_batches_in_order(vec![first, second, third]);

        let mut expected = rocksdb::WriteBatch::default();
        expected.put(b"k1", b"v1");
        expected.delete(b"k2");
        expected.put(b"k3", b"v3");

        assert_eq!(packed.len(), 3);
        assert_eq!(packed.data(), expected.data());
    }

    #[test]
    fn pack_write_batches_in_order_skips_empty_batches() {
        let empty = rocksdb::WriteBatch::default();

        let mut middle = rocksdb::WriteBatch::default();
        middle.put(b"k1", b"v1");

        let packed =
            pack_write_batches_in_order(vec![empty, middle, rocksdb::WriteBatch::default()]);

        let mut expected = rocksdb::WriteBatch::default();
        expected.put(b"k1", b"v1");

        assert_eq!(packed.len(), 1);
        assert_eq!(packed.data(), expected.data());
    }

    #[test]
    fn pack_write_batches_in_order_matches_left_fold_for_small_inputs() {
        let mut first = rocksdb::WriteBatch::default();
        first.put(b"k1", b"v1");

        let mut second = rocksdb::WriteBatch::default();
        second.put(b"k2", b"v2");

        let mut third = rocksdb::WriteBatch::default();
        third.delete(b"k3");

        let packed =
            pack_write_batches_in_order(vec![first, rocksdb::WriteBatch::default(), second, third]);

        let mut left_fold = rocksdb::WriteBatch::default();
        let mut batch_a = rocksdb::WriteBatch::default();
        batch_a.put(b"k1", b"v1");
        merge_write_batches(&mut left_fold, batch_a);
        merge_write_batches(&mut left_fold, rocksdb::WriteBatch::default());
        let mut batch_b = rocksdb::WriteBatch::default();
        batch_b.put(b"k2", b"v2");
        merge_write_batches(&mut left_fold, batch_b);
        let mut batch_c = rocksdb::WriteBatch::default();
        batch_c.delete(b"k3");
        merge_write_batches(&mut left_fold, batch_c);

        assert_eq!(packed.len(), left_fold.len());
        assert_eq!(packed.data(), left_fold.data());
    }
}
