use anyhow::{anyhow, bail, Context, Result};
use std::collections::{HashMap, HashSet};
use tracing::warn;

use ckbadger_store::batch::StoreBatch;
use ckbadger_store::types::{
    AssetAction, IdentityCollectionAggregate, IdentityEntry, IdentityExtra, IdentityStandard,
    ObjectCollectionActivityEntry,
};
use ckbadger_store::CkbadgerStore;

use crate::parser::dotbit::ParsedDotbitAccountOutput;

use super::entity_stats::SharedEntityStatsOverlay;

use super::BatchWriter;

use ckbadger_store::types::DOTBIT_SENTINEL_COLLECTION;

/// Whether `action` is a DAS action this indexer knows. It decides nothing a
/// `.bit` collection activity row holds (the row's actions are its
/// AccountCells' own: [`IdentityTxItems`]): a transaction that created or
/// consumed an AccountCell under a name this catalogue lacks still has its
/// row, and the name is logged once ([`build_identity_tx_activity_entry`]), so
/// a new DAS action is seen.
///
/// Full DAS action catalogue sourced from:
/// - `dotbitHQ/did-contracts` libs/das-types/rust/src/constants.rs (Action enum)
/// - `dotbitHQ/das-lib` common/action.go (includes legacy actions)
pub(crate) fn is_known_das_action(action: &str) -> bool {
    matches!(
        action,
        // Registration
        "confirm_proposal"
        // Ownership and sales
        | "transfer_account"
        | "buy_account"
        | "accept_offer"
        | "fulfill_approval"
        | "bid_expired_account_dutch_auction"
        // Pre-rename spelling of the above, still present in testnet history.
        | "bid_expired_account_auction"
        | "sell_account"
        // Recycle
        | "recycle_expired_account"
        // Renew
        | "renew_account"
        // Account edits
        | "edit_records"
        | "edit_manager"
        | "start_account_sale"
        | "cancel_account_sale"
        | "edit_account_sale"
        | "force_recover_account_status"
        | "lock_account_for_cross_chain"
        | "unlock_account_for_cross_chain"
        | "create_approval"
        | "delay_approval"
        | "revoke_approval"
        | "upgrade_did"
        | "account_cell_upgrade"
        // Sub-accounts
        | "enable_sub_account"
        | "create_sub_account"
        | "edit_sub_account"
        | "renew_sub_account"
        | "recycle_sub_account"
        | "update_sub_account"
        | "config_sub_account_custom_script"
        | "config_sub_account"
        | "collect_sub_account_profit"
        | "collect_sub_account_channel_profit"
        | "lock_sub_account_for_cross_chain"
        | "unlock_sub_account_for_cross_chain"
        // Registration infrastructure
        | "apply_register"
        | "refund_apply"
        | "refund_pay"
        | "pre_register"
        | "refund_pre_register"
        | "propose"
        | "extend_proposal"
        | "recycle_proposal"
        | "config"
        | "deploy"
        | "init_account_chain"
        // Order / payment refunds
        | "order_refund"
        | "cross_refund"
        // Offers — OfferCell, not AccountCell
        | "make_offer"
        | "edit_offer"
        | "cancel_offer"
        // Income / Balance
        | "create_income"
        | "consolidate_income"
        | "transfer"
        | "transfer_balance"
        | "withdraw_from_wallet"
        // DPoint
        | "mint_dp"
        | "transfer_dp"
        | "burn_dp"
        // Reverse records
        | "retract_reverse_record"
        | "create_reverse_record_root"
        | "update_reverse_record_root"
        | "declare_reverse_record"
        | "redeclare_reverse_record"
        // Device key list
        | "create_device_key_list"
        | "update_device_key_list"
        | "destroy_device_key_list"
        // Legacy actions from testnet-only contract versions that predate the
        // catalogues above. None carries an AccountCell on any output —
        // `quote_price_for_ckb` updates the CKB price oracle (QuoteCell),
        // `create_wallet` creates the WalletCell that `withdraw_from_wallet`
        // later drains, and `balance_deposit` funds a BalanceCell.
        | "quote_price_for_ckb"
        | "create_wallet"
        | "balance_deposit"
    )
}

/// Only the pre-consumption fields needed for an item's output action. This
/// deliberately leaves the full identity (name, transaction and extra data)
/// in the owning state/undo record rather than cloning it for classification.
#[derive(Debug, Clone, Copy)]
pub(crate) struct IdentityActionState {
    owner_lock_hash: Option<[u8; 32]>,
    expired_at: Option<u64>,
    standard: IdentityStandard,
    created_at_block: i64,
}

impl IdentityActionState {
    pub(crate) fn from_entry(entry: &IdentityEntry) -> Result<Self> {
        let owner_lock_hash = entry
            .owner_lock_hash
            .as_deref()
            .map(|owner| {
                owner.try_into().map_err(|_| {
                    anyhow!(
                        "identity action invalid prior owner width: standard={} created_at_block={} expected=32 actual={}",
                        entry.standard.as_str(),
                        entry.created_at_block,
                        owner.len()
                    )
                })
            })
            .transpose()?;
        let expired_at = match entry.extra {
            IdentityExtra::DotBit { expired_at, .. } => expired_at,
            IdentityExtra::BitCell { expired_at, .. } => Some(expired_at),
            _ => None,
        };
        Ok(Self {
            owner_lock_hash,
            expired_at,
            standard: entry.standard,
            created_at_block: entry.created_at_block,
        })
    }

    /// The consumed input is authoritative for this transaction. A dead
    /// historical entry with no matching input is a new mint, not an update.
    pub(crate) fn for_output(
        consumed: Option<Self>,
        existing: Option<&IdentityEntry>,
    ) -> Result<Option<Self>> {
        match consumed {
            Some(previous) => Ok(Some(previous)),
            None => existing
                .filter(|entry| entry.is_live)
                .map(Self::from_entry)
                .transpose(),
        }
    }
}

/// The fields of a `.bit` account that only a DAS witness states (the
/// account's name, `registered_at`, `status`); `None` is unknown. The cell's
/// own data and args state the rest (the account id, `expired_at`, the next
/// account id), always from the cell at hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DotbitWitnessFields {
    pub(crate) name: Option<String>,
    pub(crate) registered_at: Option<u64>,
    pub(crate) status: Option<u8>,
}

impl DotbitWitnessFields {
    /// The witness-stated fields a `.bit` row holds. Its extra is `.bit`'s:
    /// every writer of a `.bit` row writes `.bit`'s extra, and the store's
    /// read refuses a row whose extra is another standard's (re-sync round
    /// D, round 2, R4), so any other extra here is the indexer contradicting
    /// itself: an error naming the account.
    pub(crate) fn of_row(row: &IdentityEntry, account_id: &[u8]) -> Result<Self> {
        match &row.extra {
            IdentityExtra::DotBit {
                registered_at,
                status,
                ..
            } => Ok(Self {
                name: row.name.clone(),
                registered_at: *registered_at,
                status: *status,
            }),
            other => Err(anyhow!(
                ".bit account 0x{} has a row with the {} standard's extra: the indexer \
                 contradicts itself",
                hex::encode(account_id),
                other.standard().as_str()
            )),
        }
    }
}

/// The one rule both sync paths apply to [`DotbitWitnessFields`] (re-sync
/// round D, rule 3), field by field: the value the one read takes for the
/// cell (`parser::dotbit::DotbitWitnessBundle::account_cell_data`: the
/// AccountCellData entity of the transaction's DAS witnesses whose bytes hash
/// to the cell's `data[..32]`, stating its account id under a name that
/// hashes to it, wherever it sits), else the value the account's row already
/// has, else unknown. Never a placeholder (the name of
/// an account no witness has named is none, never its id in hex), and a
/// later AccountCell whose transaction carries no entity it commits to
/// erases nothing.
///
/// `row` is what the account's own `.bit` row holds
/// ([`DotbitWitnessFields::of_row`]): both paths read it under
/// `(DotBit, account id)` (`identity_data` is keyed by the standard and the
/// id), so another identity standard's item of the same id bytes (the `.cell`
/// sub-name `alice` under `bit`, a did:ckb whose args are the account id) is
/// another row and never reaches this merge.
pub(crate) fn merge_dotbit_witness_fields(
    witness: DotbitWitnessFields,
    row: Option<DotbitWitnessFields>,
) -> DotbitWitnessFields {
    let Some(row) = row else {
        return witness;
    };
    DotbitWitnessFields {
        name: witness.name.or(row.name),
        registered_at: witness.registered_at.or(row.registered_at),
        status: witness.status.or(row.status),
    }
}

/// The one error of a consumed identity cell (did:ckb, `.bit` AccountCell,
/// `.bit Cell`, `.cell` name) that names an item `identity_data` holds no row
/// of, on both sync paths (re-sync round D, round 2, R1): on the live path by
/// its out-point row, on the bulk sync by its kept facts (re-sync round E,
/// round 2, F5: the words said "out-point row" of both). No chain reaches it
/// on a store one build wrote: the item row
/// and the out-point rows are written together where the cell is created
/// (live: in one call, in the creating block's scope; bulk: in one insert,
/// materialized together), no writer deletes an item row (a consume keeps it,
/// not live), and a rollback restores both from the same block's journal. The
/// caller names the consumed cell ([`consumed_cell`]), and the bulk sync the
/// block and the consuming transaction.
pub(crate) fn missing_identity_at_consume(standard: IdentityStandard, id: &[u8]) -> anyhow::Error {
    anyhow!(
        "missing {} identity during consume: id=0x{}: the consumed cell names it (live: its \
         out-point row; bulk: its kept facts) and identity_data holds no row of it, though the \
         two are written together where the cell is created: the store contradicts itself",
        standard.as_str(),
        hex::encode(id)
    )
}

/// The consumed cell an error of a consume names, on both sync paths.
pub(crate) fn consumed_cell(tx_hash: &[u8], index: impl std::fmt::Display) -> String {
    format!("consumed cell 0x{}:{index}", hex::encode(tx_hash))
}

/// Per-item action, shared by bulk and live. Transaction-wide ActionData
/// cannot turn an unchanged neighbour into a mint, transfer or recycle;
/// classify from owner/expiry chain facts only. The action is recorded on
/// the item's new out point, and its collection activity row (`.bit`, did:ckb,
/// `.bit Cell`) takes the action from that same call ([`IdentityTxItems`]).
pub(crate) fn classify_identity_output_action(
    previous: Option<&IdentityActionState>,
    next_owner: &[u8],
    next_expiry: Option<u64>,
) -> Result<AssetAction> {
    let Some(previous) = previous else {
        return Ok(AssetAction::Mint);
    };
    let owner = previous.owner_lock_hash.as_ref().ok_or_else(|| {
        anyhow!(
            "identity action missing prior owner: standard={} created_at_block={}",
            previous.standard.as_str(),
            previous.created_at_block
        )
    })?;
    if owner != next_owner {
        return Ok(AssetAction::Transfer);
    }
    if previous
        .expired_at
        .zip(next_expiry)
        .is_some_and(|(old, new)| new > old)
    {
        return Ok(AssetAction::Renew);
    }
    Ok(AssetAction::Update)
}

/// The identity standards whose collection activity row is made of their
/// item cells: a `.bit` AccountCell, a did:ckb item, a `.bit Cell`. (A
/// `.cell` collection row is made of what the transaction did to each name
/// its `dotcell` actions touch: `dotcell_detector::dotcell_name_changes`.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum ItemCellStandard {
    DotBit,
    DidCkb,
    BitCell,
}

impl ItemCellStandard {
    /// The identity collection the standard's rows are written under.
    pub(crate) fn collection_id(self) -> &'static [u8; 32] {
        match self {
            Self::DotBit => IdentityStandard::DotBit,
            Self::DidCkb => IdentityStandard::DidCkb,
            Self::BitCell => IdentityStandard::BitCell,
        }
        .sentinel_collection_id()
    }

    /// The action of an item a transaction consumed and did not create
    /// again, what the item feed answers for it (`nft_item_tx_meaning`): a
    /// `.bit` account is recycled, a did:ckb item or a `.bit Cell` burned.
    fn removed_action(self) -> AssetAction {
        match self {
            Self::DotBit => AssetAction::Recycle,
            Self::DidCkb | Self::BitCell => AssetAction::Burn,
        }
    }
}

/// The item cells of one standard one transaction created and consumed:
/// what its collection activity row is made of, on both sync paths. A
/// created one is recorded with the action recorded on its out point, the
/// one per-item rule the item pages and the collection feed read
/// ([`classify_identity_output_action`], decided where the out point row is
/// written: live `BatchWriter::insert_dotbit_account_with_action`,
/// `insert_did_ckb_cell`, `insert_bit_cell`; bulk `ObjectOwner::insert_dotbit`,
/// `insert_did`, `insert_bit_cell`); a consumed one by its item id.
#[derive(Debug)]
pub(crate) struct IdentityTxItems {
    standard: ItemCellStandard,
    created: Vec<(Vec<u8>, AssetAction)>,
    consumed: HashSet<Vec<u8>>,
}

impl IdentityTxItems {
    pub(crate) fn new(standard: ItemCellStandard) -> Self {
        Self {
            standard,
            created: Vec::new(),
            consumed: HashSet::new(),
        }
    }

    pub(crate) fn standard(&self) -> ItemCellStandard {
        self.standard
    }

    /// An item cell of `item_id` the transaction created, and the action
    /// recorded on its out point.
    pub(crate) fn record_created(&mut self, item_id: &[u8], action: AssetAction) {
        self.created.push((item_id.to_vec(), action));
    }

    /// An item cell of `item_id` the transaction consumed.
    pub(crate) fn record_consumed(&mut self, item_id: &[u8]) {
        self.consumed.insert(item_id.to_vec());
    }

    /// The row's actions: the action of each item cell the transaction
    /// created, and the standard's removal (`.bit` Recycle, did:ckb and `.bit
    /// Cell` Burn) for each item it consumed and did not create again, each
    /// once, in the enum's order (`AssetAction::compact`). None when the
    /// transaction created and consumed no item cell: such a transaction has
    /// no row (re-sync round E, round 7, N1).
    pub(crate) fn row_actions(&self) -> Option<Vec<AssetAction>> {
        if self.created.is_empty() && self.consumed.is_empty() {
            return None;
        }
        let mut actions: Vec<AssetAction> =
            self.created.iter().map(|(_, action)| *action).collect();
        if self
            .consumed
            .iter()
            .any(|id| !self.created.iter().any(|(created, _)| created == id))
        {
            actions.push(self.standard.removed_action());
        }
        actions.sort_by_key(|action| action.compact());
        actions.dedup();
        Some(actions)
    }
}

/// The collection activity row of one transaction in the collection of
/// `items`' standard, on both sync paths: its actions are its items'
/// ([`IdentityTxItems::row_actions`]), and there is a row exactly when it
/// created or consumed an item cell the index holds (re-sync round E, round
/// 7, N1, the only rule now).
///
/// Nothing else decides (lane "the `.bit` collection row says what its
/// items' cells did", layout 14). A `.bit` row was the transaction's DAS
/// action NAME's action (`transfer_account` a Transfer, `edit_manager` an
/// Update, …), for a sub-account action or none "the same account id on
/// both sides is a Transfer", whatever the lock, and an unknown name had no
/// row (round 1; 12,134 of 635,208 mainnet rows said transfer where the feed
/// and the item pages said update, or the other way round). A did:ckb or
/// `.bit Cell` row was "created and consumed is a Transfer", whatever the
/// lock (`object_activity_acc`'s rule; round 2: 1 of 115 did:ckb and 351 of
/// 5,981 `.bit Cell` mainnet rows said transfer where the feed said
/// updated). The DAS action name stays the transaction's `dotbit:*` protocol
/// actions; `das_action` is the `.bit` transaction's (none for the other
/// standards), an unknown one logged, naming the transaction whose row is
/// written.
pub(crate) fn build_identity_tx_activity_entry(
    das_action: Option<&str>,
    items: &IdentityTxItems,
    tx_hash: &[u8],
    block_hash: &[u8],
    timestamp_ms: i64,
) -> Option<ObjectCollectionActivityEntry> {
    let actions = items.row_actions()?;
    if let Some(action) = das_action.filter(|action| !is_known_das_action(action)) {
        warn!(
            action,
            tx_hash = %format!("0x{}", hex::encode(tx_hash)),
            "unknown DAS action on a transaction that created or consumed an AccountCell; its \
             .bit collection row holds its AccountCells' actions"
        );
    }
    Some(ObjectCollectionActivityEntry {
        tx_hash: tx_hash.to_vec(),
        block_hash: block_hash.to_vec(),
        timestamp_ms,
        actions,
    })
}

/// Write the collection activity row of one transaction in the collection
/// of `items`' standard (if it has one) and fold it into its
/// `collection_activity_daily` day `day` under its block.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_identity_tx_activity(
    das_action: Option<&str>,
    items: &IdentityTxItems,
    tx_hash: &[u8],
    block_hash: &[u8],
    block_number: i64,
    tx_idx: i32,
    timestamp_ms: i64,
    day: u32,
    batch: &mut StoreBatch,
    daily: &mut ckbadger_store::CollectionActivityDailyBlockDeltas,
) -> anyhow::Result<bool> {
    let Some(entry) =
        build_identity_tx_activity_entry(das_action, items, tx_hash, block_hash, timestamp_ms)
    else {
        return Ok(false);
    };
    let collection_id = items.standard().collection_id();
    batch.put_identity_collection_activity(collection_id, block_number, tx_idx, &entry);
    daily.add_row(block_number, collection_id, day, &entry.actions)?;
    Ok(true)
}

/// Diagnostic context for dotbit identity owner transitions.
struct OwnerTransitionContext<'a> {
    operation: &'a str,
    account_id: &'a [u8],
    block_number: i64,
    tx_hash: &'a [u8],
    existing_entry: Option<&'a IdentityEntry>,
}

/// A `.bit` account a transaction consumed, kept for the account's
/// re-creation in that transaction's outputs: the row's state before the
/// consumption (the item action reads it) and the consumed AccountCell's own
/// lock hash, the previous owner an hourly transfer is counted from. The two
/// sources the bulk sync keeps per consumed account
/// (`ConsumedIdentityAction` in `sync/bulk_build/owners/object.rs`: `state`
/// and `dotbit_input_owner`).
#[derive(Debug, Clone, Copy)]
struct ConsumedDotbitAccount {
    action: IdentityActionState,
    input_owner: [u8; 32],
}

pub(crate) struct DotbitBatchState {
    /// The batch's `.bit` rows (`identity_data` under `(DotBit, account id)`),
    /// by account id: this cache holds no other standard's row.
    accounts: HashMap<Vec<u8>, Option<IdentityEntry>>,
    /// The accounts consumed by a transaction, by (account id, tx hash),
    /// read by EVERY re-creation of the account in that transaction: each
    /// output's action is decided against the item as the transaction found
    /// it, as the bulk sync decides it (re-sync round D, round 2, R3).
    consumed_for_actions: HashMap<(Vec<u8>, Vec<u8>), ConsumedDotbitAccount>,
    stats: SharedEntityStatsOverlay,
    identity_aggs: HashMap<Vec<u8>, IdentityCollectionAggregate>,
    identity_owner_counts: HashMap<(Vec<u8>, Vec<u8>), i64>,
}

impl DotbitBatchState {
    fn get_account(
        &mut self,
        store: &CkbadgerStore,
        account_id: &[u8],
    ) -> Result<Option<IdentityEntry>> {
        if let Some(cached) = self.accounts.get(account_id) {
            return Ok(cached.clone());
        }
        let loaded = store.get_identity(IdentityStandard::DotBit, account_id)?;
        self.accounts.insert(account_id.to_vec(), loaded.clone());
        Ok(loaded)
    }

    fn put_account(&mut self, account_id: &[u8], entry: IdentityEntry) {
        self.accounts.insert(account_id.to_vec(), Some(entry));
    }

    fn get_identity_agg(
        &mut self,
        store: &CkbadgerStore,
        collection_id: &[u8],
    ) -> Result<IdentityCollectionAggregate> {
        if let Some(cached) = self.identity_aggs.get(collection_id) {
            return Ok(cached.clone());
        }
        let agg = store
            .get_identity_collection_aggregate(collection_id)?
            .unwrap_or_default();
        self.identity_aggs
            .insert(collection_id.to_vec(), agg.clone());
        Ok(agg)
    }

    fn put_identity_agg(
        &mut self,
        collection_id: &[u8],
        agg: IdentityCollectionAggregate,
        batch: &mut StoreBatch,
    ) {
        batch.put_identity_collection_aggregate(collection_id, &agg);
        self.identity_aggs.insert(collection_id.to_vec(), agg);
    }

    /// Returns `(count, from_cache)`.
    fn get_identity_owner_count(
        &mut self,
        store: &CkbadgerStore,
        collection_id: &[u8],
        lock_hash: &[u8],
    ) -> Result<(i64, bool)> {
        let key = (collection_id.to_vec(), lock_hash.to_vec());
        if let Some(cached) = self.identity_owner_counts.get(&key) {
            return Ok((*cached, true));
        }
        let loaded = store.get_identity_owner_count(collection_id, lock_hash)?;
        self.identity_owner_counts.insert(key, loaded);
        Ok((loaded, false))
    }

    fn put_identity_owner_count(
        &mut self,
        collection_id: &[u8],
        lock_hash: &[u8],
        count: i64,
        batch: &mut StoreBatch,
    ) {
        batch.put_identity_owner_count(collection_id, lock_hash, count);
        self.identity_owner_counts
            .insert((collection_id.to_vec(), lock_hash.to_vec()), count);
    }

    fn delete_identity_owner(
        &mut self,
        collection_id: &[u8],
        lock_hash: &[u8],
        batch: &mut StoreBatch,
    ) {
        batch.delete_identity_owner(collection_id, lock_hash);
        self.identity_owner_counts
            .insert((collection_id.to_vec(), lock_hash.to_vec()), 0);
    }

    pub(crate) fn pending_identity_aggs(&self) -> &HashMap<Vec<u8>, IdentityCollectionAggregate> {
        &self.identity_aggs
    }

    /// Add `rows` identity collection activity rows of `block` to the
    /// collection's `activities_count`, on top of the aggregate this batch
    /// left (else the committed one, which must exist), in the block's scope
    /// (`batch`).
    pub(crate) fn add_identity_collection_activities(
        &mut self,
        store: &CkbadgerStore,
        collection_id: &[u8],
        rows: i64,
        block: i64,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        let agg = super::object_activity_acc::identity_aggregate_with_activities(
            self.identity_aggs.get(collection_id),
            store,
            collection_id,
            rows,
            block,
        )?;
        self.put_identity_agg(collection_id, agg, batch);
        Ok(())
    }
}

impl BatchWriter {
    pub(crate) fn new_dotbit_batch_state(
        &self,
        stats: SharedEntityStatsOverlay,
    ) -> DotbitBatchState {
        DotbitBatchState {
            accounts: HashMap::new(),
            consumed_for_actions: HashMap::new(),
            stats,
            identity_aggs: HashMap::new(),
            identity_owner_counts: HashMap::new(),
        }
    }

    fn apply_dotbit_identity_owner_transition(
        &self,
        collection_id: &[u8],
        old_owner: Option<&[u8]>,
        new_owner: Option<&[u8]>,
        agg: &mut IdentityCollectionAggregate,
        batch: &mut StoreBatch,
        state: &mut DotbitBatchState,
        ctx: &OwnerTransitionContext<'_>,
    ) -> Result<()> {
        if old_owner == new_owner {
            return Ok(());
        }

        if let Some(old_lock) = old_owner {
            let (old_count, from_cache) =
                state.get_identity_owner_count(self.store.as_ref(), collection_id, old_lock)?;
            if old_count <= 0 {
                // Cross-check: read the raw DB value directly (bypassing cache)
                // to confirm whether the inconsistency is in the cache or DB.
                // A failed read propagates (finding 13): it names the store
                // failure instead of a made-up count.
                let raw_db_count = self
                    .store
                    .get_identity_owner_count(collection_id, old_lock)?;
                return Err(super::aggregate_underflow(format!(
                    "dotbit identity owner count underflow: \
                     operation={}, account_id=0x{}, block={}, tx=0x{}, \
                     lock_hash=0x{}, owner_count={}, count_from_cache={}, raw_db_count={}, \
                     existing_entry={{ is_live={}, owner=0x{}, created_at_block={} }}, \
                     new_owner={}",
                    ctx.operation,
                    hex::encode(ctx.account_id),
                    ctx.block_number,
                    hex::encode(ctx.tx_hash),
                    hex::encode(old_lock),
                    old_count,
                    from_cache,
                    raw_db_count,
                    ctx.existing_entry
                        .map(|e| e.is_live.to_string())
                        .unwrap_or_else(|| "none".to_string()),
                    ctx.existing_entry
                        .and_then(|e| e.owner_lock_hash.as_ref())
                        .map(hex::encode)
                        .unwrap_or_else(|| "none".to_string()),
                    ctx.existing_entry
                        .map(|e| e.created_at_block.to_string())
                        .unwrap_or_else(|| "none".to_string()),
                    new_owner
                        .map(|h| format!("0x{}", hex::encode(h)))
                        .unwrap_or_else(|| "None".to_string()),
                )));
            } else if old_count == 1 {
                if agg.holders_count <= 0 {
                    return Err(super::aggregate_underflow(format!(
                        "dotbit identity aggregate holders_count underflow: \
                         operation={}, account_id=0x{}, block={}, tx=0x{}, \
                         collection_id=0x{}, holders_count={}",
                        ctx.operation,
                        hex::encode(ctx.account_id),
                        ctx.block_number,
                        hex::encode(ctx.tx_hash),
                        hex::encode(collection_id),
                        agg.holders_count
                    )));
                }
                state.delete_identity_owner(collection_id, old_lock, batch);
                agg.holders_count -= 1;
            } else {
                state.put_identity_owner_count(collection_id, old_lock, old_count - 1, batch);
            }
        }

        if let Some(new_lock) = new_owner {
            let (cur_count, _) =
                state.get_identity_owner_count(self.store.as_ref(), collection_id, new_lock)?;
            if cur_count == 0 {
                agg.holders_count = agg
                    .holders_count
                    .checked_add(1)
                    .ok_or_else(|| anyhow!("dotbit identity aggregate holders_count overflow"))?;
            }
            let next = cur_count
                .checked_add(1)
                .ok_or_else(|| anyhow!("dotbit identity owner count overflow"))?;
            state.put_identity_owner_count(collection_id, new_lock, next, batch);
        }

        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn insert_dotbit_account_with_state(
        &self,
        account: &ParsedDotbitAccountOutput,
        tx_hash: &[u8],
        block_number: i64,
        timestamp_ms: i64,
        batch: &mut StoreBatch,
        state: &mut DotbitBatchState,
    ) -> Result<AssetAction> {
        self.insert_dotbit_account_with_action(
            account,
            tx_hash,
            block_number,
            timestamp_ms,
            batch,
            state,
        )
    }

    /// Write a `.bit` AccountCell the transaction `tx_hash` created: the
    /// account's row, its collection's counts and the out-point rows, the
    /// account's action ([`classify_identity_output_action`]) recorded on
    /// the out point. Returns that action, which the transaction's `.bit`
    /// collection activity row takes ([`IdentityTxItems::record_created`]).
    pub(crate) fn insert_dotbit_account_with_action(
        &self,
        account_output: &ParsedDotbitAccountOutput,
        tx_hash: &[u8],
        block_number: i64,
        timestamp_ms: i64,
        batch: &mut StoreBatch,
        state: &mut DotbitBatchState,
    ) -> Result<AssetAction> {
        let account = &account_output.account;
        let existing = state.get_account(self.store.as_ref(), &account.account_id)?;
        let consumed = state
            .consumed_for_actions
            .get(&(account.account_id.clone(), tx_hash.to_vec()))
            .copied();
        let consumed_in_same_tx_owner = consumed.map(|consumed| consumed.input_owner);
        let previous = IdentityActionState::for_output(
            consumed.map(|consumed| consumed.action),
            existing.as_ref(),
        )
        .with_context(|| {
            format!(
                ".bit action snapshot: item=0x{} block={block_number} tx=0x{}",
                hex::encode(&account.account_id),
                hex::encode(tx_hash)
            )
        })?;
        let action = classify_identity_output_action(
            previous.as_ref(),
            &account.owner_lock_hash,
            account.expired_at,
        )
        .map_err(|error| {
            anyhow!(
                ".bit item=0x{} block={block_number} tx=0x{}: {error}",
                hex::encode(&account.account_id),
                hex::encode(tx_hash)
            )
        })?;
        let was_live = existing.as_ref().is_some_and(|entry| entry.is_live);
        let old_owner = if was_live {
            existing
                .as_ref()
                .and_then(|entry| entry.owner_lock_hash.clone())
        } else {
            None
        };

        // The witness-stated fields: this witness's, else the row's (the
        // `.bit` row of the id, read above), else none (rule 3).
        let witnessed = merge_dotbit_witness_fields(
            DotbitWitnessFields {
                name: account.account.clone(),
                registered_at: account.registered_at,
                status: account.status,
            },
            existing
                .as_ref()
                .map(|row| DotbitWitnessFields::of_row(row, &account.account_id))
                .transpose()?,
        );
        let entry = IdentityEntry {
            unread: None,
            standard: IdentityStandard::DotBit,
            owner_lock_hash: Some(account.owner_lock_hash.clone()),
            name: witnessed.name,
            is_live: true,
            created_at_block: existing
                .as_ref()
                .map(|e| e.created_at_block)
                .unwrap_or(block_number),
            created_at_tx: existing
                .as_ref()
                .map(|e| e.created_at_tx.clone())
                .unwrap_or_else(|| tx_hash.to_vec()),
            extra: IdentityExtra::DotBit {
                expired_at: account.expired_at,
                registered_at: witnessed.registered_at,
                status: witnessed.status,
            },
        };
        batch.put_identity(&account.account_id, &entry);
        state.put_account(&account.account_id, entry);

        // Update identity collection aggregate
        let cid = &DOTBIT_SENTINEL_COLLECTION;
        let mut agg = state.get_identity_agg(self.store.as_ref(), cid)?;
        if agg.standard == IdentityStandard::default() && agg.total_count == 0 {
            agg.standard = IdentityStandard::DotBit;
            agg.name = Some(".bit".to_string());
        }
        if existing.is_none() {
            // New identity — add to identity collection index
            batch.put_identity_by_collection(cid, &account.account_id);
            agg.total_count = agg.total_count.checked_add(1).ok_or_else(|| {
                anyhow!(
                    "dotbit identity total_count overflow: account_id=0x{}",
                    hex::encode(&account.account_id)
                )
            })?;
            agg.live_count = agg.live_count.checked_add(1).ok_or_else(|| {
                anyhow!(
                    "dotbit identity live_count overflow: account_id=0x{}",
                    hex::encode(&account.account_id)
                )
            })?;
        } else if !was_live {
            // Re-activate consumed identity
            agg.live_count = agg.live_count.checked_add(1).ok_or_else(|| {
                anyhow!(
                    "dotbit identity live_count overflow on reactivate: account_id=0x{}",
                    hex::encode(&account.account_id)
                )
            })?;
        }
        let owner_from = if was_live { old_owner.as_deref() } else { None };
        let op = if existing.is_none() {
            "insert_new"
        } else if was_live {
            "insert_transfer"
        } else {
            "insert_reactivate"
        };
        let ctx = OwnerTransitionContext {
            operation: op,
            account_id: &account.account_id,
            block_number,
            tx_hash,
            existing_entry: existing.as_ref(),
        };
        self.apply_dotbit_identity_owner_transition(
            cid,
            owner_from,
            Some(account.owner_lock_hash.as_slice()),
            &mut agg,
            batch,
            state,
            &ctx,
        )?;
        state.put_identity_agg(cid, agg, batch);

        if was_live && old_owner.is_none() {
            bail!(
                "dotbit live account missing owner_lock_hash during transfer: account_id=0x{}",
                hex::encode(&account.account_id)
            );
        }
        // One hourly transfer of the `.bit` collection when the account has a
        // previous owner that is not its new owner. The previous owner is
        // read as the bulk sync reads it (`ObjectOwner::insert_dotbit`:
        // `transfer_from_owner`): the row's owner while the row is still live
        // at this insert, otherwise the lock of the AccountCell this same
        // transaction consumed. A transaction's inputs are consumed before
        // its outputs are inserted, so an account moved by one transaction
        // never finds its row live here: its transfer was never counted
        // while this read the row alone (lane "rvom harvest", K1).
        let transfer_from_owner = if was_live {
            old_owner.as_deref()
        } else {
            consumed_in_same_tx_owner.as_ref().map(<[u8; 32]>::as_slice)
        };
        if transfer_from_owner.is_some()
            && transfer_from_owner != Some(account.owner_lock_hash.as_slice())
        {
            let hour_bucket = ckbadger_common::stats_bucket::stats_hour_index(timestamp_ms)?;
            let key = ckbadger_store::keys::encode_object_hourly_key(
                &DOTBIT_SENTINEL_COLLECTION,
                hour_bucket,
            );
            state.stats.mutate_hourly(
                self.store.as_ref(),
                block_number,
                &key,
                1,
                &|| {
                    format!(
                        "object_hourly .bit collection hour_bucket={hour_bucket} block={block_number}"
                    )
                },
            )?;
        }
        batch.put_dotbit_account_outpoint(
            tx_hash,
            account_output.output_index,
            &account.account_id,
        );
        batch.put_dotbit_outpoint_by_account_id(
            &account.account_id,
            tx_hash,
            account_output.output_index,
            action,
        );
        Ok(action)
    }

    /// Record an output under an item protocol's type script that the
    /// protocol's one read could not read, so its later consumption is
    /// classified as "never an item" instead of failing as a lost item row:
    /// the unreadable-protocol marker (protocol ‖ reason ‖ detail), or the
    /// infrastructure kind for the protocol's own infrastructure (the DAS
    /// root AccountCell), as [`UnreadableProtocolCell::marker`] says, the one
    /// rule the bulk sync writes by too. Domain store (`object_outpoints`),
    /// in the writing block's scope like the item out-point rows (the block
    /// journal records its creation).
    ///
    /// [`UnreadableProtocolCell::marker`]: crate::parser::protocol_cell::UnreadableProtocolCell::marker
    pub(crate) fn insert_unread_protocol_outpoint(
        &self,
        tx_hash: &[u8],
        output_index: i16,
        cell: &crate::parser::protocol_cell::UnreadableProtocolCell,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        match cell.marker()? {
            Some(marker) => batch.put_unreadable_protocol_outpoint(tx_hash, output_index, &marker),
            None => batch.put_protocol_infrastructure_outpoint(tx_hash, output_index),
        }
        Ok(())
    }

    /// The row of a `.bit` account when it is frozen (store layout 15: it
    /// carries the unread mark), else `None`.
    pub(crate) fn frozen_dotbit_account(
        &self,
        account_id: &[u8],
        state: &mut DotbitBatchState,
    ) -> Result<Option<IdentityEntry>> {
        Ok(state
            .get_account(self.store.as_ref(), account_id)?
            .filter(|entry| entry.unread.is_some()))
    }

    /// The late consume of a frozen `.bit` account read again (store layout
    /// 15, the way back): the ordinary consume of its row, its holder the
    /// row's (the frozen holder, never the unreadable cell's lock), the `.bit`
    /// collection's unread count back. Nothing when the row is not frozen.
    /// Without a consumed side of the item (the frozen state,
    /// `protocol_cell::reads_back_with_consumed_side`, or a readable cell of
    /// it the transaction consumes) the record that this transaction consumed
    /// the account (its insert's action starts from the consumed state) is
    /// taken back. The item dailies' debit is `batch::consumed_item_dailies`'s.
    pub(crate) fn late_consume_frozen_dotbit_account(
        &self,
        account_id: &[u8],
        with_consumed_side: bool,
        block_number: i64,
        tx_hash: &[u8],
        batch: &mut StoreBatch,
        state: &mut DotbitBatchState,
    ) -> Result<()> {
        let Some(entry) = self.frozen_dotbit_account(account_id, state)? else {
            return Ok(());
        };
        // A frozen row that is not live: a readable cell of the account, a
        // second live cell of its id, was consumed since the freeze (lane
        // "protocol drift", S). Consuming the row again changes nothing, and
        // that cell's consume left this transaction's consumed side where it
        // was this transaction's (the bulk sync's `ObjectOwner::consume_dotbit`
        // of such a row is the same no-op).
        if entry.is_live {
            // The frozen holder: the lock of the cell that was frozen, as the
            // mark keeps it (never the row's owner, which a second live
            // cell's creation rewrites). `frozen_dotbit_account` returns
            // marked rows only.
            let holder = entry.unread.map(|mark| mark.lock_hash).ok_or_else(|| {
                anyhow!(
                    "a frozen .bit account's row has no unread mark: 0x{}",
                    hex::encode(account_id)
                )
            })?;
            self.consume_dotbit_account_with_state(
                account_id,
                &holder,
                block_number,
                tx_hash,
                batch,
                state,
            )?;
        }
        if !with_consumed_side {
            state
                .consumed_for_actions
                .remove(&(account_id.to_vec(), tx_hash.to_vec()));
        }
        let cid = IdentityStandard::DotBit.sentinel_collection_id();
        let mut agg = state.get_identity_agg(self.store.as_ref(), cid)?;
        agg.unread_count = super::checked_unread_dec(agg.unread_count, account_id)?;
        state.put_identity_agg(cid, agg, batch);
        Ok(())
    }

    /// Freeze a `.bit` account (the freeze rule): its row gets the unread
    /// mark and the `.bit` collection aggregate counts it unread; nothing
    /// else changes.
    pub(crate) fn freeze_dotbit_account(
        &self,
        account_id: &[u8],
        mark: ckbadger_store::UnreadMark,
        batch: &mut StoreBatch,
        state: &mut DotbitBatchState,
    ) -> Result<()> {
        let mut entry = state
            .get_account(self.store.as_ref(), account_id)?
            .ok_or_else(|| missing_identity_at_consume(IdentityStandard::DotBit, account_id))?;
        let (mark, first) = ckbadger_store::UnreadMark::after_freeze(entry.unread, mark)?;
        entry.unread = Some(mark);
        batch.put_identity(account_id, &entry);
        state.put_account(account_id, entry);
        if !first {
            return Ok(());
        }
        let cid = IdentityStandard::DotBit.sentinel_collection_id();
        let mut agg = state.get_identity_agg(self.store.as_ref(), cid)?;
        agg.unread_count = super::checked_unread_inc(agg.unread_count, account_id)?;
        state.put_identity_agg(cid, agg, batch);
        Ok(())
    }

    /// Consume a .bit account. Returns `Some(DOTBIT_SENTINEL_COLLECTION)`.
    /// An account `identity_data` holds no row of is
    /// [`missing_identity_at_consume`] (the caller names the cell).
    ///
    /// `input_owner` is the consumed AccountCell's own lock hash: the
    /// previous owner of the account's re-creation in this transaction, if
    /// the transaction creates it again.
    ///
    /// An account whose row is already not live is a chain shape: two live
    /// AccountCells of one account, each spent (store layout 15, lane
    /// "protocol drift", S). Only the DAS contracts forbid it, and the
    /// AccountCell type is referenced by a Type ID whose code cell's lock is
    /// a multisig (read on both networks' nodes 2026-12-06): its binary can
    /// be replaced, so its rule is no invariant of ours (the protocol-drift
    /// plan, section 0, rule 3). As the m-NFT class and token's consume
    /// (`super::mnft`), consuming it changes nothing of the row or of what
    /// the row's state counts; it records what the bulk sync records for
    /// every consumed AccountCell (`ObjectOwner::apply_tx`): the row's state
    /// for the action of the account's re-creation by this transaction, and
    /// the cell's own lock.
    pub(crate) fn consume_dotbit_account_with_state(
        &self,
        account_id: &[u8],
        input_owner: &[u8; 32],
        block_number: i64,
        tx_hash: &[u8],
        batch: &mut StoreBatch,
        state: &mut DotbitBatchState,
    ) -> Result<Option<Vec<u8>>> {
        if let Some(mut entry) = state.get_account(self.store.as_ref(), account_id)? {
            if !entry.is_live {
                state.consumed_for_actions.insert(
                    (account_id.to_vec(), tx_hash.to_vec()),
                    ConsumedDotbitAccount {
                        action: IdentityActionState::from_entry(&entry).with_context(|| {
                            format!(
                                ".bit action snapshot: item=0x{} block={block_number} tx=0x{}",
                                hex::encode(account_id),
                                hex::encode(tx_hash)
                            )
                        })?,
                        input_owner: *input_owner,
                    },
                );
                return Ok(Some(DOTBIT_SENTINEL_COLLECTION.to_vec()));
            }
            let old_owner = entry.owner_lock_hash.clone();
            if old_owner.is_none() {
                bail!(
                    "dotbit live account missing owner_lock_hash during consume: account_id=0x{}, \
                     block={}, tx=0x{}",
                    hex::encode(account_id),
                    block_number,
                    hex::encode(tx_hash)
                );
            }
            // Snapshot entry state before mutation for diagnostic context
            let entry_snapshot = entry.clone();
            state.consumed_for_actions.insert(
                (account_id.to_vec(), tx_hash.to_vec()),
                ConsumedDotbitAccount {
                    action: IdentityActionState::from_entry(&entry).with_context(|| {
                        format!(
                            ".bit action snapshot: item=0x{} block={block_number} tx=0x{}",
                            hex::encode(account_id),
                            hex::encode(tx_hash)
                        )
                    })?,
                    input_owner: *input_owner,
                },
            );
            entry.is_live = false;
            entry.owner_lock_hash = None;
            batch.put_identity(account_id, &entry);
            state.put_account(account_id, entry);

            // Update identity collection aggregate
            let cid = &DOTBIT_SENTINEL_COLLECTION;
            let mut agg = state.get_identity_agg(self.store.as_ref(), cid)?;
            if agg.live_count <= 0 {
                // The aggregate no longer counts an account its rows say is
                // live: rebuild-required (Lane B carry-over, like B-7 F2).
                return Err(anyhow::Error::new(
                    crate::lifecycle::RebuildRequiredError::new(format!(
                        "dotbit identity live_count underflow on consume: account_id=0x{}, \
                         block={}, tx=0x{}, current={}, delta=-1, created_at_block={}",
                        hex::encode(account_id),
                        block_number,
                        hex::encode(tx_hash),
                        agg.live_count,
                        entry_snapshot.created_at_block
                    )),
                ));
            }
            agg.live_count -= 1;
            let ctx = OwnerTransitionContext {
                operation: "consume",
                account_id,
                block_number,
                tx_hash,
                existing_entry: Some(&entry_snapshot),
            };
            self.apply_dotbit_identity_owner_transition(
                cid,
                old_owner.as_deref(),
                None,
                &mut agg,
                batch,
                state,
                &ctx,
            )?;
            state.put_identity_agg(cid, agg, batch);

            return Ok(Some(DOTBIT_SENTINEL_COLLECTION.to_vec()));
        }
        Err(missing_identity_at_consume(
            IdentityStandard::DotBit,
            account_id,
        ))
    }

    pub fn get_dotbit_account_id_by_outpoint(
        &self,
        tx_hash: &[u8],
        output_index: i16,
    ) -> Result<Option<Vec<u8>>> {
        self.store
            .get_dotbit_account_id_by_outpoint(tx_hash, output_index)
    }

    /// Batch lookup: find account_ids for multiple outpoints.
    pub fn get_dotbit_account_ids_by_outpoints_batch(
        &self,
        tx_hashes: &[Vec<u8>],
        output_indices: &[i16],
    ) -> Result<Vec<(Vec<u8>, i16, Vec<u8>)>> {
        let outpoints: Vec<(&[u8], i16)> = tx_hashes
            .iter()
            .zip(output_indices.iter())
            .map(|(hash, idx)| (hash.as_slice(), *idx))
            .collect();
        self.store
            .get_dotbit_account_ids_by_outpoints_batch(&outpoints)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::writer::BatchWriter;
    use ckbadger_store::store::CkbadgerStore;
    use ckbadger_store::{CachedBlockHeader, LiveCellInfo, ScriptReferenceInfo, TxIndexEntry};
    use std::sync::Arc;

    fn dotbit_row(
        name: Option<&str>,
        registered_at: Option<u64>,
        status: Option<u8>,
    ) -> IdentityEntry {
        IdentityEntry {
            unread: None,
            standard: IdentityStandard::DotBit,
            owner_lock_hash: Some(vec![0x11; 32]),
            name: name.map(str::to_string),
            is_live: true,
            created_at_block: 1,
            created_at_tx: vec![0x22; 32],
            extra: IdentityExtra::DotBit {
                expired_at: Some(4_102_444_800),
                registered_at,
                status,
            },
        }
    }

    fn fields(
        name: Option<&str>,
        registered_at: Option<u64>,
        status: Option<u8>,
    ) -> DotbitWitnessFields {
        DotbitWitnessFields {
            name: name.map(str::to_string),
            registered_at,
            status,
        }
    }

    /// Re-sync round D, rule 3: field by field, this witness's value, else
    /// the row's, else none; never a placeholder (the account's id in hex was
    /// the name of an account no witness named, and a later witness-less
    /// AccountCell erased what an earlier one stated).
    #[test]
    fn a_dotbit_accounts_witness_fields_are_this_witness_else_its_row_else_none() {
        // No row, no witness: nothing is known, and nothing is made up.
        assert_eq!(
            merge_dotbit_witness_fields(fields(None, None, None), None),
            fields(None, None, None)
        );
        // No row: the witness's.
        assert_eq!(
            merge_dotbit_witness_fields(
                fields(Some("alice.bit"), Some(1_700_000_000), Some(1)),
                None
            ),
            fields(Some("alice.bit"), Some(1_700_000_000), Some(1))
        );
        let row = dotbit_row(Some("alice.bit"), Some(1_700_000_000), Some(1));
        // A witness that states nothing of the account: the row's, all three.
        assert_eq!(
            merge_dotbit_witness_fields(
                fields(None, None, None),
                Some(DotbitWitnessFields::of_row(&row, &[0x11; 20]).unwrap())
            ),
            fields(Some("alice.bit"), Some(1_700_000_000), Some(1))
        );
        // Field by field: what this witness states wins, the rest is the row's.
        assert_eq!(
            merge_dotbit_witness_fields(
                fields(None, Some(1_800_000_000), None),
                Some(DotbitWitnessFields::of_row(&row, &[0x11; 20]).unwrap())
            ),
            fields(Some("alice.bit"), Some(1_800_000_000), Some(1))
        );
        assert_eq!(
            merge_dotbit_witness_fields(
                fields(Some("bob.bit"), None, Some(2)),
                Some(DotbitWitnessFields::of_row(&row, &[0x11; 20]).unwrap())
            ),
            fields(Some("bob.bit"), Some(1_700_000_000), Some(2))
        );
        // A row no witness has named stays nameless.
        let nameless = dotbit_row(None, None, None);
        assert_eq!(
            merge_dotbit_witness_fields(
                fields(None, None, None),
                Some(DotbitWitnessFields::of_row(&nameless, &[0x11; 20]).unwrap())
            ),
            fields(None, None, None)
        );
    }

    /// Re-sync round D, round 2, R4: a `.bit` row's witness-stated fields
    /// are read from `.bit`'s extra; a row with another standard's extra is
    /// the indexer contradicting itself (the merge took the witness alone and
    /// dropped the row's name in silence).
    #[test]
    fn a_dotbit_row_with_another_standards_extra_is_an_error() {
        let row = IdentityEntry {
            extra: IdentityExtra::DidCkb,
            ..dotbit_row(Some("alice.bit"), None, None)
        };
        let error = DotbitWitnessFields::of_row(&row, &[0x11; 20])
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(".bit account 0x1111111111111111111111111111111111111111 has a row with the did_ckb standard's extra"),
            "{error}"
        );
    }

    /// One batch's .bit writer state, built the way `write_parsed_batch`
    /// builds it (one entity stats overlay), around a single write.
    fn in_one_batch<R>(
        writer: &BatchWriter,
        batch: &mut StoreBatch,
        f: impl FnOnce(&mut StoreBatch, &mut DotbitBatchState) -> Result<R>,
    ) -> Result<R> {
        let entity_stats = SharedEntityStatsOverlay::standalone(writer.store()).unwrap();
        let mut state = writer.new_dotbit_batch_state(entity_stats.clone());
        let out = f(batch, &mut state)?;
        entity_stats.stage_final(batch)?;
        Ok(out)
    }

    fn insert_account(
        writer: &BatchWriter,
        account_output: &ParsedDotbitAccountOutput,
        tx_hash: &[u8],
        block_number: i64,
        timestamp_ms: i64,
        batch: &mut StoreBatch,
    ) -> Result<AssetAction> {
        in_one_batch(writer, batch, |batch, state| {
            writer.insert_dotbit_account_with_state(
                account_output,
                tx_hash,
                block_number,
                timestamp_ms,
                batch,
                state,
            )
        })
    }

    /// Consume `account_id`'s AccountCell, whose own lock hash is
    /// `input_owner`.
    fn consume_account(
        writer: &BatchWriter,
        account_id: &[u8],
        input_owner: &[u8],
        block_number: i64,
        tx_hash: &[u8],
        batch: &mut StoreBatch,
    ) -> Result<Option<Vec<u8>>> {
        let input_owner: [u8; 32] = input_owner.try_into().expect("a 32-byte lock hash");
        in_one_batch(writer, batch, |batch, state| {
            writer.consume_dotbit_account_with_state(
                account_id,
                &input_owner,
                block_number,
                tx_hash,
                batch,
                state,
            )
        })
    }

    fn test_split_stores() -> (Arc<CkbadgerStore>, Arc<CkbadgerStore>) {
        let domain = Arc::new(CkbadgerStore::open_domain_temp().unwrap());
        let append = Arc::new(CkbadgerStore::open_append_only_temp().unwrap());
        (domain, append)
    }

    fn make_header(block_num: i64) -> CachedBlockHeader {
        CachedBlockHeader {
            hash: vec![block_num as u8; 32],
            timestamp: 1_000_000 + block_num * 1000,
            epoch_number: 0,
            epoch_index: 0,
            epoch_length: 1800,
            dao: vec![0u8; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0x1a08a97e,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_000_000 + block_num * 1000,
        }
    }

    fn make_tx_entry(outputs_count: i16) -> TxIndexEntry {
        TxIndexEntry {
            tx_hash: [0u8; 32],
            is_cellbase: false,
            timestamp: 1_000_000,
            inputs_count: 0,
            outputs_count,
            fee: 1000,
            tx_size: 128,
            cycles: Some(10_000),
            semantic_tags: 0,
        }
    }

    /// The live payload of the reactivated account cell; its owner is the
    /// derived hash of the lock `[0x55; 32]` / `type` / `[0x66; 20]`. The cell
    /// carries no type script: the fixture inserts the `.bit` rows directly.
    fn make_live_cell() -> LiveCellInfo {
        LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x55; 32],
            lock_hash_type: 1,
            lock_args: vec![0x66; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        }
    }

    /// Re-sync round D, round 2, R1: a consumed AccountCell whose out-point
    /// row names an account `identity_data` holds no row of is the store
    /// contradicting itself (the two rows are written together where the
    /// cell is created, and only a rollback removes either, both together):
    /// an error naming the out point, the standard and the id, as the bulk
    /// sync's. RED at bb079dc5: `Ok(None)`, nothing written.
    #[test]
    fn a_consumed_account_cell_whose_account_has_no_row_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let mut batch = StoreBatch::new(writer.store());
        let error = consume_account(
            &writer,
            &[0x6d; 20],
            &[0x6e; 32],
            7,
            &[0x6f; 32],
            &mut batch,
        )
        .map(|_| ())
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("missing dotbit identity during consume: id=0x6d6d6d6d6d6d6d6d6d6d6d6d6d6d6d6d6d6d6d6d"),
            "{error}"
        );
    }

    /// Finding 13: the `.bit` owner-transition underflows are
    /// rebuild-required like F2, and the diagnostic raw count is the store's
    /// value (no `-999` stand-in).
    #[test]
    fn owner_transition_underflows_are_rebuild_required() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_dotbit_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let (collection, old) = (vec![0xc1; 32], vec![0xc2; 32]);
        let ctx = OwnerTransitionContext {
            operation: "finding 13",
            account_id: &[0xc3; 20],
            block_number: 9,
            tx_hash: &[0xc4; 32],
            existing_entry: None,
        };

        let err = writer
            .apply_dotbit_identity_owner_transition(
                &collection,
                Some(&old),
                None,
                &mut IdentityCollectionAggregate::default(),
                &mut batch,
                &mut state,
                &ctx,
            )
            .unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&err), "{err:#}");
        let text = err.to_string();
        assert!(
            text.contains("dotbit identity owner count underflow"),
            "{text}"
        );
        assert!(text.contains("raw_db_count=0"), "{text}");

        state.put_identity_owner_count(&collection, &old, 1, &mut batch);
        let err = writer
            .apply_dotbit_identity_owner_transition(
                &collection,
                Some(&old),
                None,
                &mut IdentityCollectionAggregate::default(),
                &mut batch,
                &mut state,
                &ctx,
            )
            .unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&err), "{err:#}");
        assert!(
            err.to_string()
                .contains("dotbit identity aggregate holders_count underflow"),
            "{err:#}"
        );
    }

    /// Finding 13: the diagnostic read of the stored owner count propagates
    /// its error instead of reporting `raw_db_count=-999`.
    #[test]
    fn owner_count_underflow_propagates_the_raw_count_read() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let (collection, old) = (vec![0xd1; 32], vec![0xd2; 32]);
        store
            .put_cf(
                store.cf_stats_identity(),
                &ckbadger_store::keys::encode_identity_owner_key(&collection, &old),
                &[1, 2, 3],
            )
            .unwrap();
        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_dotbit_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        // The batch's cached count is 0; the stored row is corrupt.
        state.put_identity_owner_count(&collection, &old, 0, &mut batch);
        let ctx = OwnerTransitionContext {
            operation: "finding 13",
            account_id: &[0xd3; 20],
            block_number: 9,
            tx_hash: &[0xd4; 32],
            existing_entry: None,
        };
        let err = writer
            .apply_dotbit_identity_owner_transition(
                &collection,
                Some(&old),
                None,
                &mut IdentityCollectionAggregate::default(),
                &mut batch,
                &mut state,
                &ctx,
            )
            .unwrap_err();
        let text = format!("{err:#}");
        assert!(
            text.contains("invalid identity owner value length"),
            "{text}"
        );
        assert!(!text.contains("-999"), "{text}");
    }

    /// Lane B carry-over 4(a): the `.bit` identity aggregate no longer counts
    /// a live account the rows say is live: rebuild-required, like the spore
    /// cluster underflows.
    #[test]
    fn an_account_live_count_underflow_on_consume_is_rebuild_required() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let account = ParsedDotbitAccountOutput {
            output_index: 6,
            account: crate::parser::dotbit::ParsedDotbitAccount {
                account_id: vec![0x17; 20],
                account: Some("carol.bit".to_string()),
                type_script_hash: vec![0x27; 32],
                next_account_id: None,
                expired_at: None,
                registered_at: None,
                status: None,
                owner_lock_hash: vec![0x37; 32],
            },
        };
        let mut batch = StoreBatch::new(writer.store());
        insert_account(&writer, &account, &[0x47; 32], 1, 0, &mut batch).unwrap();
        batch.commit().unwrap();
        let mut agg = store
            .get_identity_collection_aggregate(&DOTBIT_SENTINEL_COLLECTION)
            .unwrap()
            .unwrap();
        assert_eq!(agg.live_count, 1);
        agg.live_count = 0;
        let mut seed = StoreBatch::new(&store);
        seed.put_identity_collection_aggregate(&DOTBIT_SENTINEL_COLLECTION, &agg);
        seed.commit().unwrap();

        let mut batch = StoreBatch::new(writer.store());
        let err = consume_account(
            &writer,
            &account.account.account_id,
            &account.account.owner_lock_hash,
            2,
            &[0x48; 32],
            &mut batch,
        )
        .unwrap_err();
        assert!(crate::lifecycle::is_rebuild_required(&err), "{err:#}");
        let text = err.to_string();
        assert!(
            text.contains("dotbit identity live_count underflow on consume"),
            "{text}"
        );
        assert!(
            text.contains(&hex::encode(&account.account.account_id)),
            "{text}"
        );
        assert!(text.contains("current=0"), "{text}");
        assert!(text.contains("delta=-1"), "{text}");
        assert!(text.contains("block=2"), "{text}");
    }

    #[test]
    fn identity_action_rejects_invalid_prior_owner_width() {
        let previous = IdentityEntry {
            unread: None,
            standard: IdentityStandard::DidCkb,
            owner_lock_hash: Some(vec![1; 31]),
            name: None,
            is_live: true,
            created_at_block: 42,
            created_at_tx: vec![2; 32],
            extra: IdentityExtra::DidCkb,
        };
        let error = IdentityActionState::from_entry(&previous)
            .expect_err("a malformed prior owner must not classify as a transfer");
        let message = error.to_string();
        assert!(
            message.contains("owner") && message.contains("31"),
            "{message}"
        );
        assert!(
            message.contains("did_ckb") && message.contains("42"),
            "{message}"
        );
    }

    #[test]
    fn identity_action_snapshot_preserves_input_and_live_selection() {
        let mut entry = IdentityEntry {
            unread: None,
            standard: IdentityStandard::BitCell,
            owner_lock_hash: Some(vec![1; 32]),
            name: Some("alice.bit".into()),
            is_live: true,
            created_at_block: 42,
            created_at_tx: vec![2; 32],
            extra: IdentityExtra::BitCell {
                account_id: vec![3; 20],
                expired_at: 100,
            },
        };
        let consumed = IdentityActionState::from_entry(&entry).unwrap();
        entry.owner_lock_hash = None;
        entry.is_live = false;
        entry.extra = IdentityExtra::BitCell {
            account_id: vec![3; 20],
            expired_at: 200,
        };
        let previous = IdentityActionState::for_output(Some(consumed), Some(&entry)).unwrap();
        assert_eq!(
            classify_identity_output_action(previous.as_ref(), &[1; 32], Some(150)).unwrap(),
            AssetAction::Renew
        );
        assert_eq!(
            classify_identity_output_action(previous.as_ref(), &[2; 32], Some(150)).unwrap(),
            AssetAction::Transfer
        );
        assert!(IdentityActionState::for_output(None, Some(&entry))
            .unwrap()
            .is_none());

        // Some missing-owner input is not the absence of an input. Preserve
        // it in the snapshot and report the existing actionable error only
        // when an output asks for classification.
        let missing_owner = IdentityActionState::from_entry(&entry).unwrap();
        let previous = IdentityActionState::for_output(Some(missing_owner), None).unwrap();
        let message = classify_identity_output_action(previous.as_ref(), &[1; 32], None)
            .unwrap_err()
            .to_string();
        assert!(
            message.contains("missing prior owner") && message.contains("42"),
            "{message}"
        );
        entry.owner_lock_hash = Some(vec![4; 32]);
        entry.is_live = true;
        let previous = IdentityActionState::for_output(None, Some(&entry)).unwrap();
        assert_eq!(
            classify_identity_output_action(previous.as_ref(), &[4; 32], Some(200)).unwrap(),
            AssetAction::Update
        );
        let previous = IdentityActionState::for_output(Some(consumed), Some(&entry)).unwrap();
        assert_eq!(
            classify_identity_output_action(previous.as_ref(), &[1; 32], Some(100)).unwrap(),
            AssetAction::Update
        );
        assert_eq!(
            classify_identity_output_action(None, &[1; 32], None).unwrap(),
            AssetAction::Mint
        );
    }

    #[test]
    fn item_actions_use_owner_and_expiry_not_the_transaction_neighbour_action() {
        let previous = IdentityEntry {
            unread: None,
            standard: IdentityStandard::DotBit,
            owner_lock_hash: Some(vec![1; 32]),
            name: Some("valar.bit".into()),
            is_live: true,
            created_at_block: 12,
            created_at_tx: vec![2; 32],
            extra: IdentityExtra::DotBit {
                expired_at: Some(100),
                registered_at: Some(1),
                status: Some(153),
            },
        };
        let previous = IdentityActionState::from_entry(&previous).unwrap();
        assert_eq!(
            classify_identity_output_action(None, &[1; 32], Some(100)).unwrap(),
            AssetAction::Mint
        );
        assert_eq!(
            classify_identity_output_action(Some(&previous), &[1; 32], Some(100)).unwrap(),
            AssetAction::Update
        );
        assert_eq!(
            classify_identity_output_action(Some(&previous), &[2; 32], Some(100)).unwrap(),
            AssetAction::Transfer
        );
        assert_eq!(
            classify_identity_output_action(Some(&previous), &[1; 32], Some(200)).unwrap(),
            AssetAction::Renew
        );
        for action in [
            AssetAction::Mint,
            AssetAction::Transfer,
            AssetAction::Burn,
            AssetAction::Recycle,
            AssetAction::Renew,
            AssetAction::Update,
        ] {
            assert_eq!(
                AssetAction::from_compact(&[action.compact()]).unwrap(),
                action
            );
        }
        assert!(AssetAction::from_compact(&[]).is_err());
        assert!(AssetAction::from_compact(&[255]).is_err());
    }

    #[test]
    fn test_dotbit_outpoint_lookups_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let account = ParsedDotbitAccountOutput {
            output_index: 6,
            account: crate::parser::dotbit::ParsedDotbitAccount {
                account_id: vec![0x11; 20],
                account: Some("alice.bit".to_string()),
                type_script_hash: vec![0x21; 32],
                next_account_id: None,
                expired_at: None,
                registered_at: None,
                status: None,
                owner_lock_hash: vec![0x31; 32],
            },
        };
        let tx_hash = vec![0x41; 32];

        let mut batch = StoreBatch::new(writer.store());
        insert_account(&writer, &account, &tx_hash, 1, 0, &mut batch).unwrap();
        batch.commit().unwrap();

        let loaded = writer
            .get_dotbit_account_id_by_outpoint(&tx_hash, 6)
            .unwrap()
            .unwrap();
        assert_eq!(loaded, account.account.account_id);

        let entry = writer
            .store()
            .get_identity(IdentityStandard::DotBit, &account.account.account_id)
            .unwrap()
            .expect("dotbit identity exists");
        assert_eq!(entry.name.as_deref(), Some("alice.bit"));

        let batch_loaded = writer
            .get_dotbit_account_ids_by_outpoints_batch(std::slice::from_ref(&tx_hash), &[6])
            .unwrap();
        assert_eq!(batch_loaded.len(), 1);
        assert_eq!(batch_loaded[0].0, tx_hash);
        assert_eq!(batch_loaded[0].1, 6);
    }

    /// Re-pinned (lane "protocol drift", S; was
    /// `test_consume_dotbit_account_errors_on_double_consume`, which pinned
    /// "dotbit account already consumed"): two live AccountCells of one
    /// account is a shape only the DAS contracts forbid, whose binary its Type
    /// ID can replace. The second consume changes nothing of the row or of
    /// what the row's state counts, and still says the collection's activity.
    #[test]
    fn a_second_consume_of_a_dotbit_account_changes_nothing_of_its_row() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let account = ParsedDotbitAccountOutput {
            output_index: 6,
            account: crate::parser::dotbit::ParsedDotbitAccount {
                account_id: vec![0x11; 20],
                account: Some("alice.bit".to_string()),
                type_script_hash: vec![0x21; 32],
                next_account_id: None,
                expired_at: None,
                registered_at: None,
                status: None,
                owner_lock_hash: vec![0x31; 32],
            },
        };
        let tx_hash = vec![0x41; 32];

        let mut batch = StoreBatch::new(writer.store());
        insert_account(&writer, &account, &tx_hash, 1, 0, &mut batch).unwrap();
        batch.commit().unwrap();

        let mut batch = StoreBatch::new(writer.store());
        consume_account(
            &writer,
            &account.account.account_id,
            &account.account.owner_lock_hash,
            2,
            &tx_hash,
            &mut batch,
        )
        .unwrap();
        batch.commit().unwrap();

        let row = || {
            format!(
                "{:?}",
                writer
                    .store()
                    .get_identity(IdentityStandard::DotBit, &account.account.account_id)
                    .unwrap()
                    .expect("the account's row")
            )
        };
        let aggregate = || {
            format!(
                "{:?}",
                writer
                    .store()
                    .get_identity_collection_aggregate(&DOTBIT_SENTINEL_COLLECTION)
                    .unwrap()
            )
        };
        let (row_before, agg_before) = (row(), aggregate());
        let mut batch = StoreBatch::new(writer.store());
        let collection = consume_account(
            &writer,
            &account.account.account_id,
            &account.account.owner_lock_hash,
            3,
            &tx_hash,
            &mut batch,
        )
        .unwrap();
        batch.commit().unwrap();
        assert_eq!(collection, Some(DOTBIT_SENTINEL_COLLECTION.to_vec()));
        assert_eq!(row(), row_before, "the row is unchanged");
        assert_eq!(
            aggregate(),
            agg_before,
            "the collection aggregate is unchanged"
        );
    }

    #[test]
    fn test_reactivate_dotbit_account() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let account = ParsedDotbitAccountOutput {
            output_index: 6,
            account: crate::parser::dotbit::ParsedDotbitAccount {
                account_id: vec![0x11; 20],
                account: Some("alice.bit".to_string()),
                type_script_hash: vec![0x21; 32],
                next_account_id: None,
                expired_at: None,
                registered_at: None,
                status: None,
                owner_lock_hash: vec![0x31; 32],
            },
        };
        let create_tx_hash = vec![0x41; 32];
        let consume_tx_hash = vec![0x42; 32];
        let recreate_tx_hash = vec![0x43; 32];

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_dotbit_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_dotbit_account_with_state(
                &account,
                &create_tx_hash,
                1,
                0,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_dotbit_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .consume_dotbit_account_with_state(
                &account.account.account_id,
                account
                    .account
                    .owner_lock_hash
                    .as_slice()
                    .try_into()
                    .unwrap(),
                2,
                &consume_tx_hash,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_dotbit_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_dotbit_account_with_state(
                &account,
                &recreate_tx_hash,
                3,
                0,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let entry = writer
            .store()
            .get_identity(IdentityStandard::DotBit, &account.account.account_id)
            .unwrap()
            .unwrap();
        assert!(entry.is_live);
    }

    /// Lane "rvom harvest", K1, the rule's three cases, by the bulk sync's
    /// expression (`ObjectOwner::insert_dotbit`): an account whose
    /// AccountCell one transaction consumes and creates again counts one
    /// hourly transfer of the `.bit` collection when the consumed cell's
    /// lock is not the new owner; none when it is (a renewal, an edit); and
    /// none when another transaction creates it (no previous owner: the row
    /// is not live and that transaction consumed no cell of the account).
    #[test]
    fn test_an_account_moved_by_one_transaction_is_one_hourly_transfer() {
        let hour_ms = 3_600_000_i64;
        let key = ckbadger_store::keys::encode_object_hourly_key(&DOTBIT_SENTINEL_COLLECTION, 1);
        let account_of = |owner: u8| ParsedDotbitAccountOutput {
            output_index: 0,
            account: crate::parser::dotbit::ParsedDotbitAccount {
                account_id: vec![0x11; 20],
                account: Some("alice.bit".to_string()),
                type_script_hash: vec![0x21; 32],
                next_account_id: None,
                expired_at: None,
                registered_at: None,
                status: None,
                owner_lock_hash: vec![owner; 32],
            },
        };
        // (the consumed cell's lock, the transaction that creates the account
        // again: the consuming one or another, the new owner) -> transfers
        for (what, recreated_by_the_consuming_tx, new_owner, expected) in [
            (
                "moved to another owner by one transaction",
                true,
                0x32u8,
                1i64,
            ),
            (
                "created again by its consuming transaction for its owner",
                true,
                0x31,
                0,
            ),
            (
                "consumed by one transaction, created by another",
                false,
                0x32,
                0,
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
            let writer = BatchWriter::new(store.clone(), store.clone());
            let mut batch = StoreBatch::new(writer.store());
            insert_account(&writer, &account_of(0x31), &[0x41; 32], 1, 0, &mut batch).unwrap();
            batch.commit().unwrap();

            let consuming_tx = [0x42u8; 32];
            let creating_tx = if recreated_by_the_consuming_tx {
                consuming_tx
            } else {
                [0x43; 32]
            };
            let mut batch = StoreBatch::new(writer.store());
            let stats = SharedEntityStatsOverlay::standalone(writer.store()).unwrap();
            let mut state = writer.new_dotbit_batch_state(stats.clone());
            writer
                .consume_dotbit_account_with_state(
                    &[0x11; 20],
                    &[0x31; 32],
                    2,
                    &consuming_tx,
                    &mut batch,
                    &mut state,
                )
                .unwrap();
            writer
                .insert_dotbit_account_with_state(
                    &account_of(new_owner),
                    &creating_tx,
                    2,
                    hour_ms,
                    &mut batch,
                    &mut state,
                )
                .unwrap();
            assert_eq!(
                stats.current_hourly(writer.store(), &key).unwrap(),
                expected,
                "{what}"
            );
        }
    }

    #[test]
    fn test_consume_dotbit_account_reads_uncommitted_insert_from_state() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let account = ParsedDotbitAccountOutput {
            output_index: 6,
            account: crate::parser::dotbit::ParsedDotbitAccount {
                account_id: vec![0x11; 20],
                account: Some("alice.bit".to_string()),
                type_script_hash: vec![0x21; 32],
                next_account_id: None,
                expired_at: None,
                registered_at: None,
                status: None,
                owner_lock_hash: vec![0x31; 32],
            },
        };
        let tx_hash = vec![0x41; 32];

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_dotbit_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_dotbit_account_with_state(&account, &tx_hash, 1, 0, &mut batch, &mut state)
            .unwrap();
        writer
            .consume_dotbit_account_with_state(
                &account.account.account_id,
                account
                    .account
                    .owner_lock_hash
                    .as_slice()
                    .try_into()
                    .unwrap(),
                1,
                &tx_hash,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let entry = writer
            .store()
            .get_identity(IdentityStandard::DotBit, &account.account.account_id)
            .unwrap()
            .unwrap();
        assert!(!entry.is_live);
    }

    #[test]
    fn test_get_hourly_transfer_errors_on_invalid_existing_value_length() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());
        let state = writer
            .new_dotbit_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());

        let key = ckbadger_store::keys::encode_object_hourly_key(&DOTBIT_SENTINEL_COLLECTION, 1);
        let mut seed = StoreBatch::new(writer.store());
        seed.put_stats(&key, &[1, 2, 3, 4]);
        seed.commit().unwrap();

        let err = state
            .stats
            .current_hourly(writer.store(), &key)
            .unwrap_err();
        assert!(err
            .to_string()
            .contains("invalid entity hourly transfer value length"));
    }

    /// The row of a transaction under each of `names` that consumes the
    /// account `0xb1` (under lock `0x01`) and creates it again under
    /// `new_owner`.
    fn rows_of_a_rewrite(names: &[&str], new_owner: u8) -> Vec<Option<Vec<AssetAction>>> {
        names
            .iter()
            .map(|name| {
                row_of_transaction(&[(0xb1, 0x01)], Some(name), &[0xb1], &[(0xb1, new_owner)])
            })
            .collect()
    }

    /// Rewritten by lane "the `.bit` collection row says what its items'
    /// cells did" (was `test_das_action_to_asset_action_approval_actions`:
    /// `create_approval`, `delay_approval` and `revoke_approval` an Update,
    /// `fulfill_approval` a Transfer, by the name): the row of an approval
    /// action is its AccountCell's action, whatever the name: kept under its
    /// lock an Update, moved to another lock a Transfer. The four names are
    /// in the DAS catalogue (`is_known_das_action`), so their rows log
    /// nothing: the old test's `Some(action)` held that; round 3, U5 gives
    /// it back (the rows read the name for the log alone).
    #[test]
    fn approval_actions_rows_are_their_accounts_actions() {
        let names = [
            "create_approval",
            "delay_approval",
            "revoke_approval",
            "fulfill_approval",
        ];
        for name in names {
            assert!(is_known_das_action(name), "{name} is a known action");
        }
        assert_eq!(
            rows_of_a_rewrite(&names, 0x01),
            vec![Some(vec![AssetAction::Update]); 4]
        );
        assert_eq!(
            rows_of_a_rewrite(&names, 0x02),
            vec![Some(vec![AssetAction::Transfer]); 4]
        );
    }

    /// Rewritten by lane "the `.bit` collection row says what its items'
    /// cells did" (was `test_das_action_to_asset_action_new_mappings`:
    /// `upgrade_did` and `account_cell_upgrade` an Update, `sell_account` a
    /// Transfer, by the name): each one's row is its AccountCell's action.
    /// The three names are in the DAS catalogue (round 3, U5, as above).
    #[test]
    fn upgrade_and_sale_actions_rows_are_their_accounts_actions() {
        let names = ["upgrade_did", "account_cell_upgrade", "sell_account"];
        for name in names {
            assert!(is_known_das_action(name), "{name} is a known action");
        }
        assert_eq!(
            rows_of_a_rewrite(&names, 0x01),
            vec![Some(vec![AssetAction::Update]); 3]
        );
        assert_eq!(
            rows_of_a_rewrite(&names, 0x02),
            vec![Some(vec![AssetAction::Transfer]); 3]
        );
    }

    /// The `.bit` collection activity row of one transaction, as the live
    /// writer reduces it: block 1 registers each account of `before`
    /// (`(id byte, owner byte)`: the account `[id; 20]` under the lock hash
    /// `[owner; 32]`), then the case's transaction (block 2) consumes the
    /// AccountCells of `consumed` and creates those of `created`, under the
    /// DAS action `das_action`. The accounts' states before the transaction
    /// are the writer's own rows (`IdentityActionState`s it snapshots at
    /// the consume). Its row's actions; none when it has no row. Each
    /// created AccountCell's action is the one the writer recorded on its
    /// out point (read back from the store).
    fn row_of_transaction(
        before: &[(u8, u8)],
        das_action: Option<&str>,
        consumed: &[u8],
        created: &[(u8, u8)],
    ) -> Option<Vec<AssetAction>> {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let account = |id: u8, owner: u8, output_index: usize| ParsedDotbitAccountOutput {
            output_index: output_index as i16,
            ..make_test_account(&[id; 20], &[owner; 32], "case.bit")
        };
        let mut batch = StoreBatch::new(writer.store());
        in_one_batch(&writer, &mut batch, |batch, state| {
            for (index, &(id, owner)) in before.iter().enumerate() {
                writer.insert_dotbit_account_with_state(
                    &account(id, owner, index),
                    &[0x41; 32],
                    1,
                    0,
                    batch,
                    state,
                )?;
            }
            Ok(())
        })
        .unwrap();
        batch.commit().unwrap();

        let tx_hash = [0x42u8; 32];
        let mut batch = StoreBatch::new(writer.store());
        let (row, recorded) = in_one_batch(&writer, &mut batch, |batch, state| {
            let mut items = IdentityTxItems::new(ItemCellStandard::DotBit);
            for &id in consumed {
                let owner = before
                    .iter()
                    .find(|(account, _)| *account == id)
                    .map(|(_, owner)| *owner)
                    .expect("a consumed account is registered first");
                writer.consume_dotbit_account_with_state(
                    &[id; 20],
                    &[owner; 32],
                    2,
                    &tx_hash,
                    batch,
                    state,
                )?;
                items.record_consumed(&[id; 20]);
            }
            let mut recorded = Vec::new();
            for (index, &(id, owner)) in created.iter().enumerate() {
                let action = writer.insert_dotbit_account_with_state(
                    &account(id, owner, index),
                    &tx_hash,
                    2,
                    0,
                    batch,
                    state,
                )?;
                items.record_created(&[id; 20], action);
                recorded.push((id, index as i16, action));
            }
            Ok((
                build_identity_tx_activity_entry(
                    das_action,
                    &items,
                    &tx_hash,
                    &[0xbb; 32],
                    1_700_000_000_000,
                )
                .map(|entry| entry.actions),
                recorded,
            ))
        })
        .unwrap();
        batch.commit().unwrap();
        for (id, output_index, action) in recorded {
            assert_eq!(
                store
                    .get_dotbit_item_action(&[id; 20], &tx_hash, output_index)
                    .unwrap(),
                action,
                "the action on the out point is the one the row took"
            );
            assert!(row.as_ref().is_some_and(|row| row.contains(&action)));
        }
        row
    }

    /// Lane "the `.bit` collection row says what its items' cells did",
    /// case 1: a sub-account action (`create_sub_account`, which named no
    /// action of its own: the generic "same id on both sides is a Transfer")
    /// that consumes the parent AccountCell and creates it again under the
    /// same lock is an Update of the parent, as its item page says.
    #[test]
    fn a_sub_account_action_rewriting_its_parent_under_its_lock_is_an_update() {
        assert_eq!(
            row_of_transaction(
                &[(0xa1, 0x01)],
                Some("create_sub_account"),
                &[0xa1],
                &[(0xa1, 0x01)]
            ),
            Some(vec![AssetAction::Update])
        );
    }

    /// Case 2: `transfer_account` whose AccountCell keeps its lock (a
    /// transfer to oneself) moved nothing: an Update.
    #[test]
    fn a_transfer_account_to_the_same_lock_is_an_update() {
        assert_eq!(
            row_of_transaction(
                &[(0xa2, 0x02)],
                Some("transfer_account"),
                &[0xa2],
                &[(0xa2, 0x02)]
            ),
            Some(vec![AssetAction::Update])
        );
    }

    /// Case 3: `edit_manager` whose AccountCell's lock hash changed (the
    /// manager half of the das-lock args) moved the cell to another lock: a
    /// Transfer, as the item page, the feed and both address pages show it.
    #[test]
    fn an_edit_manager_that_changes_the_lock_is_a_transfer() {
        assert_eq!(
            row_of_transaction(
                &[(0xa3, 0x03)],
                Some("edit_manager"),
                &[0xa3],
                &[(0xa3, 0x13)]
            ),
            Some(vec![AssetAction::Transfer])
        );
    }

    /// Case 4: `confirm_proposal` registers one account and rewrites its
    /// neighbour (the `next` it points to): a Mint and an Update; rewriting
    /// a neighbour alone, registering none, is an Update row (there was no
    /// row: "a mapped Mint with no id that is new").
    #[test]
    fn a_registration_is_its_new_accounts_mint_and_its_neighbours_update() {
        assert_eq!(
            row_of_transaction(
                &[(0xa4, 0x04)],
                Some("confirm_proposal"),
                &[0xa4],
                &[(0xa4, 0x04), (0xa5, 0x05)]
            ),
            Some(vec![AssetAction::Mint, AssetAction::Update])
        );
        assert_eq!(
            row_of_transaction(
                &[(0xa4, 0x04)],
                Some("confirm_proposal"),
                &[0xa4],
                &[(0xa4, 0x04)]
            ),
            Some(vec![AssetAction::Update])
        );
    }

    /// Case 5: `recycle_expired_account` removes one account and rewrites
    /// its neighbour: a Recycle and an Update, in the enum's order; the row
    /// counts one burn transaction on its day (the feed's "burned").
    #[test]
    fn a_recycle_is_its_removed_accounts_recycle_and_its_neighbours_update() {
        let actions = row_of_transaction(
            &[(0xa6, 0x06), (0xa7, 0x07)],
            Some("recycle_expired_account"),
            &[0xa6, 0xa7],
            &[(0xa7, 0x07)],
        );
        assert_eq!(
            actions,
            Some(vec![AssetAction::Recycle, AssetAction::Update])
        );
        assert_eq!(
            ckbadger_store::CollectionActivityDailyCounts::of_actions(&actions.unwrap()),
            ckbadger_store::CollectionActivityDailyCounts {
                mint_transactions: 0,
                transfer_transactions: 0,
                burn_transactions: 1,
            }
        );
    }

    /// Case 6: a DAS action no catalogue names, on a transaction that
    /// rewrites an AccountCell: the row of its account's action (there was
    /// no row).
    #[test]
    fn an_unknown_das_action_has_the_row_of_its_accounts_action() {
        assert_eq!(
            row_of_transaction(
                &[(0xa8, 0x08)],
                Some("invented_future_action"),
                &[0xa8],
                &[(0xa8, 0x08)]
            ),
            Some(vec![AssetAction::Update])
        );
    }

    /// Case 7 (N1's rule, the only one): a transaction that creates and
    /// consumes no AccountCell has no row, whatever its DAS action.
    #[test]
    fn a_transaction_without_an_account_cell_has_no_row_whatever_its_das_action() {
        for das_action in [
            None,
            Some("confirm_proposal"),
            Some("transfer_account"),
            Some("edit_account_sale"),
            Some("recycle_expired_account"),
            Some("invented_future_action"),
        ] {
            assert_eq!(
                row_of_transaction(&[(0xa9, 0x09)], das_action, &[], &[]),
                None,
                "{das_action:?}"
            );
        }
    }

    /// Re-sync round E, round 7, N1: a `.bit` collection activity row exists
    /// only for a transaction that consumed or created an AccountCell the
    /// index holds (S2). A mapped action (`edit_account_sale`, an Update) with no
    /// AccountCell on either side has no row (mainnet: 18,069 such
    /// transactions touch only an AccountSaleCell); the same action with an
    /// account consumed and created keeps the row it gives (since lane "the
    /// `.bit` collection row says what its items' cells did": the row of its
    /// AccountCell's action, here an Update).
    #[test]
    fn a_mapped_das_action_without_an_account_cell_has_no_collection_activity_row() {
        let entry = build_identity_tx_activity_entry(
            Some("edit_account_sale"),
            &IdentityTxItems::new(ItemCellStandard::DotBit),
            &[0xAAu8; 32],
            &[0xBBu8; 32],
            1_700_000_000_000,
        );
        assert!(
            entry.is_none(),
            "no AccountCell, no row: {:?}",
            entry.map(|entry| entry.actions)
        );
        let mut one = IdentityTxItems::new(ItemCellStandard::DotBit);
        one.record_consumed(&[0x11; 20]);
        one.record_created(&[0x11; 20], AssetAction::Update);
        let entry = build_identity_tx_activity_entry(
            Some("edit_account_sale"),
            &one,
            &[0xAAu8; 32],
            &[0xBBu8; 32],
            1_700_000_000_000,
        )
        .expect("an account consumed and created keeps its row");
        assert_eq!(entry.actions, vec![AssetAction::Update]);
        assert_eq!(entry.tx_hash, vec![0xAA; 32]);
    }

    /// Rewritten by lane "the `.bit` collection row says what its items'
    /// cells did" (was `unknown_das_action_does_not_invent_collection_mint`:
    /// an unknown DAS action creating an account had no row, none had the
    /// generic Mint): an account created where none was is a Mint, recorded
    /// on its out point, and the transaction's row is that Mint whatever its
    /// DAS action, an unknown one (logged) or none.
    #[test]
    fn an_unknown_das_action_or_none_has_the_row_of_its_new_accounts_mint() {
        for das_action in [Some("invented_future_action"), None] {
            assert_eq!(
                row_of_transaction(&[], das_action, &[], &[(0x11, 0x01)]),
                Some(vec![AssetAction::Mint]),
                "{das_action:?}"
            );
        }
    }

    /// Rewritten by lane "the `.bit` collection row says what its items'
    /// cells did" (was `test_classify_das_action_suppressed_vs_unknown`:
    /// these names Suppressed, which also took their row's action from the
    /// generic fallback): known names, which the row's logging does not
    /// name; a name no catalogue lists is unknown.
    #[test]
    fn test_known_das_actions_vs_unknown() {
        let known = [
            "update_sub_account",
            "lock_sub_account_for_cross_chain",
            "unlock_sub_account_for_cross_chain",
            "propose",
            "apply_register",
            "pre_register",
            "recycle_proposal",
            "consolidate_income",
            "deploy",
            "transfer_balance",
            "config",
            "make_offer",
            "mint_dp",
            "retract_reverse_record",
            "create_device_key_list",
            "refund_pay",
            "order_refund",
            "cross_refund",
        ];
        for action in &known {
            assert!(is_known_das_action(action), "{action} is a known action");
        }
        // An unknown action is logged where a row is written.
        assert!(!is_known_das_action("some_future_action"));
    }

    /// Legacy testnet actions from contract versions that predate the current
    /// upstream catalogue. Classified from the transactions themselves: none
    /// of the three below carries an AccountCell (`0x1106d9ea…`) type script
    /// on any output, so they produce no .bit collection activity (no
    /// AccountCell, no row). Rewritten by lane "the `.bit` collection row
    /// says what its items' cells did" (was
    /// `test_classify_das_action_legacy_non_account_cell_actions`, which
    /// asserted them Suppressed): known names.
    #[test]
    fn test_legacy_non_account_cell_actions_are_known() {
        for action in ["quote_price_for_ckb", "create_wallet", "balance_deposit"] {
            assert!(is_known_das_action(action), "{action} is a known action");
        }
    }

    /// `bid_expired_account_auction` is the pre-rename spelling of
    /// `bid_expired_account_dutch_auction`: its outputs do carry an AccountCell.
    /// Rewritten by lane "the `.bit` collection row says what its items'
    /// cells did" (was `test_classify_das_action_legacy_expired_account_
    /// auction_is_transfer`: both spellings a Transfer by the name): both are
    /// known, and a bid's row is its AccountCell's action: a winning bid
    /// that moves the account to a new lock a Transfer, the owner's own bid
    /// (mainnet: 12 rows, the lock unchanged) an Update.
    #[test]
    fn an_expired_account_auction_bid_row_is_its_accounts_action() {
        let names = [
            "bid_expired_account_auction",
            "bid_expired_account_dutch_auction",
        ];
        for name in names {
            assert!(is_known_das_action(name), "{name}");
        }
        assert_eq!(
            rows_of_a_rewrite(&names, 0x02),
            vec![Some(vec![AssetAction::Transfer]); 2]
        );
        assert_eq!(
            rows_of_a_rewrite(&names, 0x01),
            vec![Some(vec![AssetAction::Update]); 2]
        );
    }

    fn make_test_account(
        account_id: &[u8],
        owner_lock_hash: &[u8],
        name: &str,
    ) -> ParsedDotbitAccountOutput {
        ParsedDotbitAccountOutput {
            output_index: 0,
            account: crate::parser::dotbit::ParsedDotbitAccount {
                account_id: account_id.to_vec(),
                account: Some(name.to_string()),
                type_script_hash: vec![0x21; 32],
                next_account_id: None,
                expired_at: None,
                registered_at: None,
                status: None,
                owner_lock_hash: owner_lock_hash.to_vec(),
            },
        }
    }

    #[test]
    fn test_insert_dotbit_updates_identity_collection_aggregate() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let owner_a = vec![0xA1; 32];
        let owner_b = vec![0xB2; 32];

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_dotbit_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_dotbit_account_with_state(
                &make_test_account(&[0x01; 20], &owner_a, "alice.bit"),
                &[0xF1; 32],
                100,
                100_000,
                &mut batch,
                &mut state,
            )
            .unwrap();
        writer
            .insert_dotbit_account_with_state(
                &make_test_account(&[0x02; 20], &owner_b, "bob.bit"),
                &[0xF2; 32],
                100,
                100_000,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let agg = store
            .get_identity_collection_aggregate(&DOTBIT_SENTINEL_COLLECTION)
            .unwrap()
            .expect("dotbit aggregate should exist");
        assert_eq!(agg.total_count, 2);
        assert_eq!(agg.live_count, 2);
        assert_eq!(agg.holders_count, 2);
        assert_eq!(agg.standard, IdentityStandard::DotBit);
    }

    #[test]
    fn test_consume_dotbit_decrements_identity_aggregate() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let owner = vec![0xA1; 32];
        let account_id = [0x01u8; 20];

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_dotbit_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_dotbit_account_with_state(
                &make_test_account(&account_id, &owner, "alice.bit"),
                &[0xF1; 32],
                100,
                100_000,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_dotbit_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        let result = writer
            .consume_dotbit_account_with_state(
                &account_id,
                owner.as_slice().try_into().unwrap(),
                200,
                &[0xFF; 32],
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        assert_eq!(result, Some(DOTBIT_SENTINEL_COLLECTION.to_vec()));

        let agg = store
            .get_identity_collection_aggregate(&DOTBIT_SENTINEL_COLLECTION)
            .unwrap()
            .unwrap();
        assert_eq!(agg.total_count, 1);
        assert_eq!(agg.live_count, 0);
        assert_eq!(agg.holders_count, 0);
    }

    #[test]
    fn test_dotbit_same_owner_two_accounts_holders_count_is_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let store = Arc::new(store);
        let writer = BatchWriter::new(store.clone(), store.clone());

        let owner = vec![0xA1; 32];

        let mut batch = StoreBatch::new(writer.store());
        let mut state = writer
            .new_dotbit_batch_state(SharedEntityStatsOverlay::standalone(writer.store()).unwrap());
        writer
            .insert_dotbit_account_with_state(
                &make_test_account(&[0x01; 20], &owner, "alice.bit"),
                &[0xF1; 32],
                100,
                100_000,
                &mut batch,
                &mut state,
            )
            .unwrap();
        writer
            .insert_dotbit_account_with_state(
                &make_test_account(&[0x02; 20], &owner, "bob.bit"),
                &[0xF2; 32],
                100,
                100_000,
                &mut batch,
                &mut state,
            )
            .unwrap();
        batch.commit().unwrap();

        let agg = store
            .get_identity_collection_aggregate(&DOTBIT_SENTINEL_COLLECTION)
            .unwrap()
            .unwrap();
        assert_eq!(agg.total_count, 2);
        assert_eq!(agg.live_count, 2);
        assert_eq!(agg.holders_count, 1, "same owner should count as 1 holder");
    }

    /// The unindexed-AccountCell marker is journaled in its block: a rollback
    /// past its block removes it, and a marker written at or below the fork
    /// point survives.
    /// The read's verdict on a `.cell` name whose first byte is no layout the
    /// read knows (0x05; it was layout 4's 0x04 before the read knew layout
    /// 4, lane "protocol drift", V).
    fn unknown_layout() -> crate::parser::protocol_cell::UnreadableProtocolCell {
        crate::parser::protocol_cell::UnreadableProtocolCell {
            protocol: crate::parser::protocol_cell::DOTCELL_NAME,
            reason: crate::parser::protocol_cell::UnreadableReason::DotCellName(
                crate::parser::dotcell::DotCellNameError::UnsupportedLayout { first_byte: 0x05 },
            ),
            infrastructure: false,
        }
    }

    #[test]
    fn test_dotbit_unindexed_marker_is_undone_by_rollback_and_survivor_stays() {
        let (domain, append) = test_split_stores();
        let writer = BatchWriter::new(domain.clone(), append.clone());
        let survivor_tx = [0xE1u8; 32];
        let rolled_back_tx = [0xE2u8; 32];

        // Each marker in its block's journaled scope, as the object loop
        // writes it.
        crate::db::writer::journal_test_support::journaled_headers(&domain, 150..=200);
        ckbadger_store::commit_journaled_block(domain.as_ref(), 100, |batch| {
            writer
                .insert_unread_protocol_outpoint(&survivor_tx, 0, &unknown_layout(), batch)
                .unwrap();
        })
        .unwrap();
        ckbadger_store::commit_journaled_block(domain.as_ref(), 200, |batch| {
            writer
                .insert_unread_protocol_outpoint(&rolled_back_tx, 1, &unknown_layout(), batch)
                .unwrap();
        })
        .unwrap();
        assert!(domain
            .is_unindexed_protocol_outpoint(&survivor_tx, 0)
            .unwrap());
        assert!(domain
            .is_unindexed_protocol_outpoint(&rolled_back_tx, 1)
            .unwrap());

        domain.rollback_to_block(150).unwrap();

        assert!(
            domain
                .is_unindexed_protocol_outpoint(&survivor_tx, 0)
                .unwrap(),
            "a marker at or below the fork point survives"
        );
        assert!(
            !domain
                .is_unindexed_protocol_outpoint(&rolled_back_tx, 1)
                .unwrap(),
            "a rolled-back marker is removed by its journal entry"
        );
    }

    #[test]
    fn test_dotbit_reorg_restores_consumed_state_after_reactivation() {
        let (domain, append) = test_split_stores();
        let writer = BatchWriter::new(domain.clone(), append.clone());

        let owner = make_live_cell().lock_script_hash().to_vec();
        let account_id = [0x11u8; 20];
        let initial_tx_hash = vec![0xB1; 32];
        let reactivate_tx_hash = vec![0xC1; 32];

        // The lock script rollups each block leaves (lock code hash 0x55 by
        // `type`, its pair's reference row): created at 100, consumed at 120,
        // a second cell created at 200.
        let script_rows = |batch: &mut StoreBatch, cells: i64, live: i64, owned: i128| {
            let capacity = i128::from(cells) * 100_00000000;
            let used = i128::from(cells) * 61_00000000;
            let knowledge = i128::from(live) * 61_00000000;
            batch.put_script_reference_info(
                1,
                &[0x55; 32],
                &ScriptReferenceInfo {
                    reference_hash: vec![0x55; 32],
                    hash_type: 1,
                    lock_cells_count: cells,
                    lock_live_cells_count: live,
                    lock_capacity_sum: capacity,
                    lock_owned_capacity_sum: owned,
                    lock_used_capacity_sum: used,
                    lock_owned_knowledge_sum: knowledge,
                    ..Default::default()
                },
            );
        };

        // Contiguous headers across the fork point and the rolled-back range,
        // each in its block's journaled scope as the live writer commits them.
        ckbadger_store::commit_journaled(domain.as_ref(), |headers| {
            for block in 150..=200i64 {
                headers
                    .at(block)
                    .put_block_header(block, &make_header(block));
            }
            // Tx position 1: position 0 of every block is its cellbase.
            headers.put_tx_index(200, 1, &make_tx_entry(1));
        })
        .unwrap();

        // Each block's rows in its journaled scope, as the live writer
        // commits them.
        ckbadger_store::commit_journaled_block(domain.as_ref(), 100, |batch| {
            insert_account(
                &writer,
                &make_test_account(&account_id, &owner, "alice.bit"),
                &initial_tx_hash,
                100,
                100_000,
                batch,
            )
            .unwrap();
            script_rows(batch, 1, 1, 100_00000000);
        })
        .unwrap();
        ckbadger_store::commit_journaled_block(domain.as_ref(), 120, |batch| {
            consume_account(&writer, &account_id, &owner, 120, &[0xD1; 32], batch).unwrap();
            script_rows(batch, 1, 0, 0);
        })
        .unwrap();

        let mut append_batch = StoreBatch::new(append.as_ref());
        append_batch
            .put_cell_payload_by_outpoint(&reactivate_tx_hash, 0, &make_live_cell())
            .unwrap();
        append_batch.commit().unwrap();

        ckbadger_store::commit_journaled_block(domain.as_ref(), 200, |batch| {
            insert_account(
                &writer,
                &make_test_account(&account_id, &owner, "alice.bit"),
                &reactivate_tx_hash,
                200,
                200_000,
                batch,
            )
            .unwrap();
            batch.put_live_cell_marker_by_outpoint(&reactivate_tx_hash, 0, 200);
            batch.put_tx_hash_map(&reactivate_tx_hash, 200, 1);
            // The forward writer records one addr_txs row per tx participant;
            // the owner of the reactivation output is this tx's only participant.
            batch.put_addr_tx(
                &owner,
                200,
                1,
                &ckbadger_store::types::AddrTxValue::new(0, false, true, 0),
            );
            batch.put_addr_balance(
                &owner,
                &ckbadger_store::AddressBalance {
                    balance: 100_00000000,
                    used_capacity: 61_00000000,
                    live_cells_count: 1,
                    total_cells_count: 2,
                    txs_count: 1,
                    cellbase_txs_count: 0,
                    first_seen_block: 100,
                    first_seen_tx_idx: 0,
                    last_activity_block: 200,
                    last_activity_tx_idx: 0,
                },
            );
            script_rows(batch, 2, 1, 100_00000000);
        })
        .unwrap();

        let before = domain
            .get_identity(IdentityStandard::DotBit, &account_id)
            .unwrap()
            .unwrap();
        assert!(before.is_live, "reactivation should make the account live");

        domain.rollback_to_block(150).unwrap();

        let restored = domain
            .get_identity(IdentityStandard::DotBit, &account_id)
            .unwrap()
            .unwrap();
        assert!(
            !restored.is_live,
            "rollback should restore the consumed state that existed at block 150"
        );
        assert!(
            restored.owner_lock_hash.is_none(),
            "consumed .bit account should not retain a live owner after rollback"
        );

        let agg = domain
            .get_identity_collection_aggregate(&DOTBIT_SENTINEL_COLLECTION)
            .unwrap()
            .unwrap();
        assert_eq!(agg.total_count, 1);
        assert_eq!(agg.live_count, 0);
        assert_eq!(agg.holders_count, 0);

        let live_outpoints = domain
            .get_live_dotbit_outpoints_by_account_ids(&[account_id.to_vec()], append.as_ref())
            .unwrap();
        assert!(
            !live_outpoints.contains_key(account_id.as_slice()),
            "rolled-back reactivation must not leave a live outpoint behind"
        );
        let reference = domain
            .get_script_reference_info(1, &[0x55; 32])
            .unwrap()
            .unwrap();
        assert_eq!(reference.lock_cells_count, 1);
        assert_eq!(reference.lock_live_cells_count, 0);
        assert_eq!(reference.lock_capacity_sum, 100_00000000);
        assert_eq!(reference.lock_owned_capacity_sum, 0);
    }
}
