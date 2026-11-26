use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::Serialize;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub(crate) struct InternId(u32);

impl InternId {
    pub(crate) fn new(index: usize) -> Self {
        Self(
            u32::try_from(index)
                .unwrap_or_else(|_| panic!("intern id overflow: index {index} exceeds u32::MAX")),
        )
    }

    pub(crate) const fn as_usize(self) -> usize {
        self.0 as usize
    }
}

// ── Sync / Reorg action enums ──────────────────────────────────────────

pub(crate) enum ReorgAction {
    Handled,
    DeepForkPaused,
}

/// Per-tx identity collection activity data of one item-cell standard
/// (`.bit`, did:ckb, `.bit Cell`) for direct collection activity writes: the
/// item cells the transaction consumed and created, each created one with
/// the action the writer recorded on its out point; for `.bit`, the
/// transaction's DAS action name (logged when no catalogue names it).
pub(crate) struct IdentityTxActivityData {
    pub(crate) das_action: Option<String>,
    pub(crate) items: crate::db::writer::dotbit::IdentityTxItems,
    pub(crate) block_number: i64,
    pub(crate) block_hash: Vec<u8>,
    pub(crate) tx_idx: i32,
    pub(crate) timestamp_ms: i64,
}

// ── XUDT extension ─────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub(crate) struct XudtExtensionScript {
    pub(crate) args: Vec<u8>,
}

// ── Cell caches ────────────────────────────────────────────────────────

/// The parser's input-cell cache entry: the `cells` payload and the block
/// that created it, exactly as the writer holds a resolved input cell.
pub(crate) type CachedCellInfo = ckbadger_store::PositionedCellInfo;

/// Lock and (if typed) type script hash of each input cell of a live batch,
/// keyed by its outpoint. The `cells` payload stores no script hashes: the
/// parser's pass 3 derives each input's once and ships them with the batch, and
/// every writer site reads them from here instead of deriving them again.
pub(crate) type InputScriptHashes = HashMap<(Vec<u8>, i16), ([u8; 32], Option<[u8; 32]>)>;

/// What pass 3 ships, for writer tests that build a batch by hand: the script
/// hashes of every input of `txs` whose cell is in `cell_info` or
/// `batch_cell_info` (an input without one is left out; the writer reports it).
#[cfg(test)]
pub(crate) fn derive_input_script_hashes<'t>(
    txs: impl IntoIterator<Item = &'t TxData>,
    cell_info: &HashMap<(Vec<u8>, i16), ckbadger_store::PositionedCellInfo>,
    batch_cell_info: &HashMap<(Vec<u8>, i16), ckbadger_store::PositionedCellInfo>,
) -> InputScriptHashes {
    let mut hashes = InputScriptHashes::new();
    for tx in txs {
        if tx.is_cellbase {
            continue;
        }
        for input in &tx.inputs {
            let Ok(output_index) = i16::try_from(input.previous_output_index) else {
                continue;
            };
            let key = (input.previous_tx_hash.to_vec(), output_index);
            if let Some(info) = cell_info.get(&key).or_else(|| batch_cell_info.get(&key)) {
                let derived = (info.lock_script_hash(), info.type_script_hash());
                hashes.insert(key, derived);
            }
        }
    }
    hashes
}

#[derive(Clone)]
pub(crate) struct CachedUdtCellInfo {
    pub(crate) type_script_hash: Vec<u8>,
    pub(crate) type_code_hash: Vec<u8>,
    pub(crate) type_hash_type: i16,
    pub(crate) type_args: Vec<u8>,
    pub(crate) lock_script_hash: Vec<u8>,
    pub(crate) amount: u128,
    pub(crate) standard: String,
}

// ── Transaction data ───────────────────────────────────────────────────

pub(crate) struct TxData {
    pub(crate) hash: [u8; 32],
    pub(crate) block_number: i64,
    pub(crate) tx_index: i32,
    pub(crate) inputs_count: i16,
    pub(crate) outputs_count: i16,
    pub(crate) is_cellbase: bool,
    pub(crate) inputs: Vec<crate::parser::transaction::ParsedInput>,
    pub(crate) cells: Vec<crate::parser::cell::ParsedCell>,
    pub(crate) witnesses: Vec<String>,
    pub(crate) total_input_capacity: i64,
    pub(crate) total_output_capacity: i64,
    pub(crate) fee: i64,
    pub(crate) tx_size: i32,
    pub(crate) cycles: Option<i64>,
    pub(crate) timestamp: DateTime<Utc>,
    pub(crate) semantic_tags: u16,
}

// ── Address balance delta (accumulated per-batch) ─────────────────────

/// Per-address accumulated changes within a single pipeline batch.
///
/// Tracks both first-seen and last-activity tx references so that new
/// addresses get correct `first_seen_*` values even when the batch
/// contains multiple transactions touching the same address.
#[derive(Debug, Clone)]
pub struct AddressBalanceDelta {
    pub balance_delta: i128,
    pub live_delta: i32,
    pub total_delta: i32,
    pub tx_delta: i64,
    /// Of `tx_delta`, the cellbase transactions (`AddressBalance::cellbase_txs_count`).
    pub cellbase_tx_delta: i64,
    pub used_delta: i128,
    /// Block number of the first transaction touching this address in the batch.
    pub first_seen_block: i64,
    /// Index (in `first_seen_block`) of the first transaction touching this
    /// address in the batch.
    pub first_seen_tx_idx: i32,
    /// Block number of the last transaction touching this address in the batch.
    pub last_activity_block: i64,
    /// Index (in `last_activity_block`) of the last transaction touching this
    /// address in the batch.
    pub last_activity_tx_idx: i32,
}

/// One transaction's per-lock effects, as the parser stage accumulates them
/// over the transaction's resolved inputs and its outputs.
pub(crate) struct TxAddressEffects<'a> {
    pub(crate) balance: &'a HashMap<Vec<u8>, i128>,
    pub(crate) cells_created: &'a HashMap<Vec<u8>, i32>,
    pub(crate) cells_consumed: &'a HashMap<Vec<u8>, i32>,
    pub(crate) occupied: &'a HashMap<Vec<u8>, i128>,
}

/// Fold ONE transaction into the batch's per-address deltas: every lock it
/// touches gets one `tx_delta` (the `addr_txs` row the writer emits for it),
/// and a cellbase one `cellbase_tx_delta` through
/// `AddressBalance::cellbase_tx_increment` — the rule the bulk address reducer
/// applies too. The parser stage and its test mirror both call this, so the
/// two cannot drift.
pub(crate) fn fold_tx_address_deltas(
    changes: &mut HashMap<Vec<u8>, AddressBalanceDelta>,
    block_number: i64,
    tx_idx: i32,
    is_cellbase: bool,
    effects: TxAddressEffects<'_>,
) {
    let cellbase_increment = ckbadger_store::AddressBalance::cellbase_tx_increment(is_cellbase);
    let locks: HashSet<&Vec<u8>> = effects
        .balance
        .keys()
        .chain(effects.cells_created.keys())
        .chain(effects.cells_consumed.keys())
        .chain(effects.occupied.keys())
        .collect();
    for lock_hash in locks {
        // A lock missing from one map had no effect of that kind in this tx.
        let balance_change = effects.balance.get(lock_hash).copied().unwrap_or(0);
        let cells_created = effects.cells_created.get(lock_hash).copied().unwrap_or(0);
        let cells_consumed = effects.cells_consumed.get(lock_hash).copied().unwrap_or(0);
        let occupied_change = effects.occupied.get(lock_hash).copied().unwrap_or(0);
        let entry = changes
            .entry(lock_hash.clone())
            .or_insert_with(|| AddressBalanceDelta {
                balance_delta: 0,
                live_delta: 0,
                total_delta: 0,
                tx_delta: 0,
                cellbase_tx_delta: 0,
                used_delta: 0,
                first_seen_block: block_number,
                first_seen_tx_idx: tx_idx,
                last_activity_block: block_number,
                last_activity_tx_idx: tx_idx,
            });
        entry.balance_delta += balance_change;
        entry.live_delta += cells_created - cells_consumed;
        entry.total_delta += cells_created;
        entry.tx_delta += 1;
        entry.cellbase_tx_delta += cellbase_increment;
        entry.last_activity_block = block_number;
        entry.last_activity_tx_idx = tx_idx;
        entry.used_delta += occupied_change;
    }
}

// ── Batch write metrics ────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct BatchWriteMetrics {
    pub(crate) write_ms: f64,
    /// The writer's own pre-batch CPU phase (`t_precompute`). Feeds the health
    /// monitor's `precompute_ms`; before P3.2 that slot was fed a field that
    /// was always 0.
    pub(crate) precompute_ms: f64,
    pub(crate) finalize_ms: f64,
    // ── commit window, split into five non-overlapping parts ────────────
    /// Batch merge + address-balance prefetch + HODL and cell-distribution
    /// tracker preparation (each block stages the tracker rows it moved).
    pub(crate) commit_prepare_ms: f64,
    /// `materialize_script_versions_and_families`.
    pub(crate) script_rollup_ms: f64,
    /// Append-only cell payload commit **including** its WAL fsync.
    pub(crate) append_only_commit_synced_ms: f64,
    /// The atomic domain batch commit.
    pub(crate) domain_commit_ms: f64,
    /// The whole window, from the first merge to the domain commit returning.
    pub(crate) commit_phase_total_ms: f64,
    /// Value bytes of the HODL and cell-distribution tracker rows this batch
    /// staged: per block, the creation-day / cohort-month rows the block
    /// moved and the two cursor rows (store refactor lane B, B-4).
    pub(crate) tracker_state_bytes: usize,
    pub(crate) txs: u64,
    pub(crate) cells: u64,
    pub(crate) inputs: u64,
}

impl BatchWriteMetrics {
    /// The wide commit window under its historical name. Exactly
    /// [`Self::commit_phase_total_ms`] — one stored value, so `db_commit_ms` in
    /// logs and CSVs cannot drift from the split that explains it.
    pub(crate) fn commit_ms(&self) -> f64 {
        self.commit_phase_total_ms
    }
}

// ── Unresolved outpoint probe summaries ────────────────────────────────

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct UnresolvedLocalProbeSummary {
    pub(crate) sampled: usize,
    pub(crate) live_hits: usize,
    pub(crate) consumed_hits: usize,
    pub(crate) tx_location_hits: usize,
    pub(crate) missing_everywhere: usize,
    pub(crate) store_errors: usize,
    pub(crate) sample_details: Vec<String>,
}

impl UnresolvedLocalProbeSummary {
    pub(crate) fn format_for_log(&self) -> String {
        format!(
            "sampled={} live_hits={} consumed_hits={} tx_location_hits={} missing_everywhere={} store_errors={} sample=[{}]",
            self.sampled,
            self.live_hits,
            self.consumed_hits,
            self.tx_location_hits,
            self.missing_everywhere,
            self.store_errors,
            self.sample_details.join(", ")
        )
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct UnresolvedRpcProbeSummary {
    pub(crate) sampled_tx_hashes: usize,
    pub(crate) committed: usize,
    pub(crate) pending: usize,
    pub(crate) proposed: usize,
    pub(crate) rejected: usize,
    pub(crate) unknown_status: usize,
    pub(crate) rpc_null: usize,
    pub(crate) rpc_errors: usize,
    pub(crate) sample_details: Vec<String>,
}

impl UnresolvedRpcProbeSummary {
    pub(crate) fn format_for_log(&self) -> String {
        format!(
            "sampled_tx_hashes={} committed={} pending={} proposed={} rejected={} unknown_status={} rpc_null={} rpc_errors={} sample=[{}]",
            self.sampled_tx_hashes,
            self.committed,
            self.pending,
            self.proposed,
            self.rejected,
            self.unknown_status,
            self.rpc_null,
            self.rpc_errors,
            self.sample_details.join(", ")
        )
    }
}

// ── Per-block entity daily deltas ──────────────────────────────────────

/// `SCRIPT_DAILY` identity: `(code_hash, hash_type, is_type, date_yyyymmdd)`.
pub type ScriptDailyKey = (Vec<u8>, u8, bool, u32);
/// Parser-side script identity before the writer assigns a canonical chain day.
pub type UndatedScriptKey = (Vec<u8>, u8, bool);
/// `TOKEN_DAILY` / `CLUSTER_DAILY` / `SPORE_DAILY` / `OBJECT_DAILY` identity:
/// `(entity_id, date_yyyymmdd)`.
pub type EntityDateKey = (Vec<u8>, u32);
/// Parser-side entity identity before the writer assigns a canonical chain day.
pub type UndatedEntityKey = Vec<u8>;

/// Entity daily deltas accumulated **per block**, in ascending block order.
///
/// A committed batch can span thousands of blocks. Flattening every block's
/// contribution into one map destroys block identity, and with it any
/// possibility of recording a key's end-of-block-N value. A shallow fork
/// landing inside a batch would then have nothing to restore. Parser keys
/// contain only entity identity; the writer assigns each block's canonical
/// chain-time day before persisting a dated key.
///
/// Fail fast on out-of-order blocks: the parser walks `all_tx_data`, which is
/// built block by block in ascending order. A block going backwards means that
/// invariant broke upstream, and silently re-opening an earlier block's map
/// would attribute its deltas to the wrong journal entry.
/// One block's contributions: entity key → `(capacity_delta, knowledge_delta)`.
pub type EntityDailyBlockMap<K> = std::collections::HashMap<K, (i128, i128)>;

/// A live batch's per-key changes, one map per block, blocks ascending.
///
/// A live batch spans many blocks and a shallow fork can land on any of them,
/// so a writer applies these block by block (each block scoped in the block
/// overlay) instead of one batch-flattened total.
#[derive(Debug, Clone)]
pub struct PerBlock<K: Eq + std::hash::Hash, V> {
    by_block: Vec<(i64, HashMap<K, V>)>,
}

impl<K: Eq + std::hash::Hash, V> Default for PerBlock<K, V> {
    fn default() -> Self {
        Self {
            by_block: Vec::new(),
        }
    }
}

impl<K: Eq + std::hash::Hash, V> PerBlock<K, V> {
    pub fn new() -> Self {
        Self::default()
    }

    /// The map of `block`, which must not be below the last block added.
    pub fn block_mut(&mut self, block: i64) -> anyhow::Result<&mut HashMap<K, V>> {
        match self.by_block.last() {
            Some((last, _)) if *last == block => {}
            Some((last, _)) if *last > block => anyhow::bail!(
                "per-block changes must arrive in ascending block order: last_block={last}, block={block}"
            ),
            _ => self.by_block.push((block, HashMap::new())),
        }
        Ok(&mut self.by_block.last_mut().expect("just pushed").1)
    }

    pub fn by_block(&self) -> &[(i64, HashMap<K, V>)] {
        &self.by_block
    }

    pub fn is_empty(&self) -> bool {
        self.by_block.iter().all(|(_, changes)| changes.is_empty())
    }

    /// Every key any block changes, once.
    pub fn keys(&self) -> Vec<&K> {
        let mut seen = HashSet::new();
        self.by_block
            .iter()
            .flat_map(|(_, changes)| changes.keys())
            .filter(|key| seen.insert(*key))
            .collect()
    }

    /// A batch whose changes all belong to `block`.
    pub fn single_block(block: i64, changes: HashMap<K, V>) -> Self {
        Self {
            by_block: vec![(block, changes)],
        }
    }
}

/// A live batch's per-block address deltas.
pub type AddressBalanceChanges = PerBlock<Vec<u8>, AddressBalanceDelta>;

/// Per-block script reference usage by `(reference_hash, hash_type, is_type)`.
pub type ScriptReferenceUsageChanges =
    PerBlock<(Vec<u8>, u8, bool), (i64, i64, i128, i128, i128, i128)>;

/// Per-block index rows a live batch writes (a type script hash's protocol
/// index), so each row is written at the block whose output carried it.
pub type BlockIndexChanges<V> =
    std::collections::BTreeMap<i64, std::collections::HashMap<Vec<u8>, V>>;

#[derive(Debug, Clone)]
pub struct EntityDailyChanges<K: Eq + std::hash::Hash> {
    by_block: Vec<(i64, EntityDailyBlockMap<K>)>,
}

impl<K: Eq + std::hash::Hash> Default for EntityDailyChanges<K> {
    fn default() -> Self {
        Self {
            by_block: Vec::new(),
        }
    }
}

impl<K: Eq + std::hash::Hash + Clone> EntityDailyChanges<K> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add one contribution to `key` within `block`.
    pub fn add(
        &mut self,
        block: i64,
        key: K,
        capacity_delta: i128,
        knowledge_delta: i128,
    ) -> anyhow::Result<()> {
        match self.by_block.last() {
            Some((last, _)) if *last > block => {
                anyhow::bail!(
                    "entity daily changes must accumulate in ascending block order: \
                     last_block={last}, block={block}"
                );
            }
            Some((last, _)) if *last == block => {}
            _ => self.by_block.push((block, EntityDailyBlockMap::new())),
        }
        let entry = self
            .by_block
            .last_mut()
            .expect("by_block is non-empty after the push above")
            .1
            .entry(key)
            .or_insert((0, 0));
        entry.0 = entry.0.checked_add(capacity_delta).ok_or_else(|| {
            anyhow::anyhow!(
                "entity daily capacity delta overflow in block {block}: current={}, delta={capacity_delta}",
                entry.0
            )
        })?;
        entry.1 = entry.1.checked_add(knowledge_delta).ok_or_else(|| {
            anyhow::anyhow!(
                "entity daily knowledge delta overflow in block {block}: current={}, delta={knowledge_delta}",
                entry.1
            )
        })?;
        Ok(())
    }

    /// These contributions and `other`'s, block by block in ascending order
    /// (both are in ascending order: each was accumulated so).
    pub fn merged(self, other: Self) -> anyhow::Result<Self> {
        let mut blocks: std::collections::BTreeMap<i64, Vec<EntityDailyBlockMap<K>>> =
            std::collections::BTreeMap::new();
        for (block, map) in self.by_block.into_iter().chain(other.by_block) {
            blocks.entry(block).or_default().push(map);
        }
        let mut merged = Self::new();
        for (block, maps) in blocks {
            for map in maps {
                for (key, (capacity, knowledge)) in map {
                    merged.add(block, key, capacity, knowledge)?;
                }
            }
        }
        Ok(merged)
    }

    /// Blocks in ascending order with their per-block contributions.
    pub fn by_block(&self) -> &[(i64, EntityDailyBlockMap<K>)] {
        &self.by_block
    }

    /// Reassign every per-block contribution to its canonical stats key.
    /// Preserve block boundaries so the block journal can restore
    /// exact pre-images across a mid-batch reorg.
    pub fn remap_keys<M: Eq + std::hash::Hash + Clone>(
        self,
        mut map_key: impl FnMut(i64, K) -> anyhow::Result<M>,
    ) -> anyhow::Result<EntityDailyChanges<M>> {
        let mut remapped = EntityDailyChanges::<M>::new();
        for (block, keys) in self.by_block {
            for (key, (capacity, knowledge)) in keys {
                remapped.add(block, map_key(block, key)?, capacity, knowledge)?;
            }
        }
        Ok(remapped)
    }

    /// Whole-batch totals, for downstream aggregates (cluster capacity, …)
    /// that are batch-scoped. Folded from the same per-block collection — never
    /// a second, independently accumulated copy.
    pub fn fold_total(&self) -> anyhow::Result<EntityDailyBlockMap<K>> {
        let mut total: EntityDailyBlockMap<K> = std::collections::HashMap::new();
        for (block, map) in &self.by_block {
            for (key, (cap, know)) in map {
                let entry = total.entry(key.clone()).or_insert((0, 0));
                entry.0 = entry.0.checked_add(*cap).ok_or_else(|| {
                    anyhow::anyhow!(
                        "entity daily capacity total overflow folding block {block}: current={}, delta={cap}",
                        entry.0
                    )
                })?;
                entry.1 = entry.1.checked_add(*know).ok_or_else(|| {
                    anyhow::anyhow!(
                        "entity daily knowledge total overflow folding block {block}: current={}, delta={know}",
                        entry.1
                    )
                })?;
            }
        }
        Ok(total)
    }

    pub fn is_empty(&self) -> bool {
        self.by_block.iter().all(|(_, map)| map.is_empty())
    }
}

/// One block's contribution to one token day: the net capacity / knowledge
/// change of the token's cells, the number of transactions that touched
/// them, and the mint / burn transfer records among those transactions — the
/// stored row's own shape, so a contribution and a row add up through one
/// `TokenDailyDelta::merge`.
pub type TokenDayContribution = ckbadger_store::TokenDailyDelta;

/// `TOKEN_DAILY` changes accumulated **per block**, like
/// [`EntityDailyChanges`], with a transaction count beside the
/// capacity/knowledge deltas.
///
/// The only way in is [`TokenDailyChanges::add_tx`], one call per transaction
/// and token, so a capacity change can never be recorded without the
/// transaction that made it.
#[derive(Debug, Clone)]
pub struct TokenDailyChanges<K: Eq + std::hash::Hash> {
    by_block: Vec<(i64, std::collections::HashMap<K, TokenDayContribution>)>,
}

impl<K: Eq + std::hash::Hash> Default for TokenDailyChanges<K> {
    fn default() -> Self {
        Self {
            by_block: Vec::new(),
        }
    }
}

impl<K: Eq + std::hash::Hash + Clone> TokenDailyChanges<K> {
    pub fn new() -> Self {
        Self::default()
    }

    /// One transaction in `block` touched the cells of token `key`, changing
    /// their capacity / knowledge and their live cell count (created minus
    /// consumed member cells) by the given net amounts.
    pub fn add_tx(
        &mut self,
        block: i64,
        key: K,
        capacity_delta: i128,
        knowledge_delta: i128,
        live_cells_delta: i64,
    ) -> anyhow::Result<()> {
        self.add(
            block,
            key,
            TokenDayContribution {
                owned_capacity_delta: capacity_delta,
                owned_knowledge_delta: knowledge_delta,
                tx_count: 1,
                live_cells_delta,
                ..Default::default()
            },
        )
    }

    fn add(
        &mut self,
        block: i64,
        key: K,
        contribution: TokenDayContribution,
    ) -> anyhow::Result<()> {
        match self.by_block.last() {
            Some((last, _)) if *last > block => anyhow::bail!(
                "token daily changes must accumulate in ascending block order: \
                 last_block={last}, block={block}"
            ),
            Some((last, _)) if *last == block => {}
            _ => self
                .by_block
                .push((block, std::collections::HashMap::new())),
        }
        let entry = self
            .by_block
            .last_mut()
            .expect("by_block is non-empty after the push above")
            .1
            .entry(key)
            .or_default();
        entry
            .merge(&contribution)
            .map_err(|e| anyhow::anyhow!("token daily changes in block {block}: {e}"))
    }

    /// Fold one transaction's transfer records of `block` into the token day
    /// `key` whose transaction this block already counted ([`Self::add_tx`])
    /// (`TokenDailyDelta::add_transfer_tx`): a transfer always moves a member
    /// cell of the token, so records without their counted transaction are an
    /// error, never a new row.
    pub fn add_transfer_tx(
        &mut self,
        block: i64,
        key: &K,
        records: &[ckbadger_store::TokenTransferFact],
    ) -> anyhow::Result<()> {
        let position = self
            .by_block
            .binary_search_by_key(&block, |(b, _)| *b)
            .map_err(|_| {
                anyhow::anyhow!(
                    "token transfer transaction in block {block} has no token daily contribution in that block"
                )
            })?;
        let entry = self.by_block[position].1.get_mut(key).ok_or_else(|| {
            anyhow::anyhow!(
                "token transfer transaction in block {block} names a token day no transaction of that block counted"
            )
        })?;
        entry
            .add_transfer_tx(records)
            .map_err(|e| anyhow::anyhow!("block {block}: {e}"))
    }

    /// Blocks in ascending order with their per-block contributions.
    pub fn by_block(&self) -> &[(i64, std::collections::HashMap<K, TokenDayContribution>)] {
        &self.by_block
    }

    /// Reassign every per-block contribution to its canonical stats key,
    /// keeping block boundaries for the block journal.
    pub fn remap_keys<M: Eq + std::hash::Hash + Clone>(
        self,
        mut map_key: impl FnMut(i64, K) -> anyhow::Result<M>,
    ) -> anyhow::Result<TokenDailyChanges<M>> {
        let mut remapped = TokenDailyChanges::<M>::new();
        for (block, keys) in self.by_block {
            for (key, contribution) in keys {
                remapped.add(block, map_key(block, key)?, contribution)?;
            }
        }
        Ok(remapped)
    }
}

#[cfg(test)]
mod token_daily_changes_tests {
    use super::*;

    #[test]
    fn add_tx_counts_one_transaction_per_call_and_keeps_blocks_apart() {
        let mut changes = TokenDailyChanges::<UndatedEntityKey>::new();
        changes.add_tx(10, vec![0x22; 32], 100, 5, 1).unwrap();
        changes.add_tx(10, vec![0x22; 32], -100, -5, -1).unwrap();
        changes.add_tx(11, vec![0x22; 32], 7, 1, 1).unwrap();
        let remapped = changes
            .remap_keys(|block, id| Ok((id, if block == 10 { 20_260_922 } else { 20_260_923 })))
            .unwrap();
        let blocks = remapped.by_block();
        assert_eq!(blocks.len(), 2);
        assert_eq!(
            blocks[0].1[&(vec![0x22; 32], 20_260_922)],
            TokenDayContribution {
                owned_capacity_delta: 0,
                owned_knowledge_delta: 0,
                tx_count: 2,
                ..Default::default()
            },
            "a net-zero block still counts its two transactions"
        );
        assert_eq!(blocks[1].1[&(vec![0x22; 32], 20_260_923)].tx_count, 1);
        let mut backwards = TokenDailyChanges::<UndatedEntityKey>::new();
        backwards.add_tx(10, vec![1], 1, 1, 1).unwrap();
        let err = backwards.add_tx(9, vec![1], 1, 1, 1).unwrap_err();
        assert!(err.to_string().contains("ascending block order"), "{err}");
    }
}

#[cfg(test)]
mod entity_daily_changes_tests {
    use super::*;

    fn key(byte: u8) -> EntityDateKey {
        (vec![byte; 32], 20_260_922)
    }

    #[test]
    fn remap_undated_identity_assigns_each_blocks_canonical_day() {
        let mut changes = EntityDailyChanges::<UndatedEntityKey>::new();
        changes.add(10, vec![0x22; 32], 100, 5).unwrap();
        changes.add(11, vec![0x22; 32], -20, -1).unwrap();
        let remapped = changes
            .remap_keys(|block, id| Ok((id, if block == 10 { 20_260_922 } else { 20_260_923 })))
            .unwrap();
        assert_eq!(remapped.by_block().len(), 2);
        assert_eq!(
            remapped.by_block()[0].1.get(&(vec![0x22; 32], 20_260_922)),
            Some(&(100, 5))
        );
        assert_eq!(
            remapped.by_block()[1].1.get(&(vec![0x22; 32], 20_260_923)),
            Some(&(-20, -1))
        );
    }

    #[test]
    fn add_keeps_one_map_per_block_in_ascending_order() {
        let mut changes = EntityDailyChanges::<EntityDateKey>::new();
        changes.add(10, key(0x22), 100, 10).unwrap();
        changes.add(10, key(0x22), 50, 5).unwrap();
        changes.add(10, key(0x23), 7, 1).unwrap();
        changes.add(12, key(0x22), -30, -3).unwrap();

        let blocks = changes.by_block();
        assert_eq!(blocks.len(), 2, "one entry per block that contributed");
        assert_eq!(blocks[0].0, 10);
        assert_eq!(blocks[1].0, 12);
        assert_eq!(blocks[0].1.get(&key(0x22)), Some(&(150i128, 15i128)));
        assert_eq!(blocks[0].1.get(&key(0x23)), Some(&(7i128, 1i128)));
        assert_eq!(
            blocks[1].1.get(&key(0x22)),
            Some(&(-30i128, -3i128)),
            "block 12 holds only its own contribution, not a running total"
        );
    }

    #[test]
    fn add_rejects_a_block_going_backwards() {
        let mut changes = EntityDailyChanges::<EntityDateKey>::new();
        changes.add(10, key(0x22), 1, 1).unwrap();
        let err = changes.add(9, key(0x22), 1, 1).unwrap_err();
        assert!(
            err.to_string().contains("ascending block order"),
            "got: {err}"
        );
    }

    #[test]
    fn add_detects_overflow_on_both_fields() {
        let mut changes = EntityDailyChanges::<EntityDateKey>::new();
        changes.add(1, key(0x22), i128::MAX, 0).unwrap();
        let err = changes.add(1, key(0x22), 1, 0).unwrap_err();
        assert!(
            err.to_string().contains("capacity delta overflow"),
            "got: {err}"
        );

        let mut changes = EntityDailyChanges::<EntityDateKey>::new();
        changes.add(1, key(0x22), 0, i128::MIN).unwrap();
        let err = changes.add(1, key(0x22), 0, -1).unwrap_err();
        assert!(
            err.to_string().contains("knowledge delta overflow"),
            "got: {err}"
        );
    }

    #[test]
    fn fold_total_sums_every_block() {
        let mut changes = EntityDailyChanges::<EntityDateKey>::new();
        changes.add(1, key(0x22), 100, 10).unwrap();
        changes.add(2, key(0x22), -30, -3).unwrap();
        changes.add(2, key(0x23), 5, 1).unwrap();
        let total = changes.fold_total().unwrap();
        assert_eq!(total.get(&key(0x22)), Some(&(70i128, 7i128)));
        assert_eq!(total.get(&key(0x23)), Some(&(5i128, 1i128)));
        assert_eq!(total.len(), 2);
    }

    #[test]
    fn is_empty_only_when_nothing_was_added() {
        let mut changes = EntityDailyChanges::<ScriptDailyKey>::new();
        assert!(changes.is_empty());
        changes
            .add(1, (vec![0x11; 32], 1, false, 20_260_922), 1, 1)
            .unwrap();
        assert!(!changes.is_empty());
    }
}
