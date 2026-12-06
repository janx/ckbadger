//! `GET /api/v1/pipeline` — one snapshot of the transaction pipeline: the
//! recent chain as CKB structures it (header, proposal zone, uncles,
//! committed transactions), derived in ONE request: its chain section under
//! one pinned read view, and no view pinned while the node answers.
//!
//! Every derived field has exactly one computation, in this module's pure
//! functions, from chain data:
//! - a block's proposal zone is [`block_proposal_zone`] (own proposals, then
//!   the embedded uncles');
//! - a proposal's state comes from the one resolver of what a block's
//!   proposals committed ([`resolve_block_proposals`], the block page's rows,
//!   the proposal fees and the graph read it too: READ-Q Q3), committed when
//!   its id names a committed transaction (inside its window or outside it),
//!   else from the consensus [`ProposalWindow`] seen from the tip;
//! - a committed transaction's `proposedIn` is the earliest proposal inside
//!   `[c - farthest, c - closest]` — the proposal the proposal reward pays;
//! - a cellbase pays block `X - (farthest + 1)`, cross-checked against the
//!   node's `get_block_economic_state(..).finalized_at`, and the reward it
//!   pays is that call's `miner_reward`, cross-checked against the cellbase's
//!   own output (C6);
//! - a pool transaction's stage comes from the same zones, not from the node's
//!   pending/proposed labels (those only feed the P1 check), and only when
//!   the pool was read at ckbadger's sync tip (`status`). The node has a block
//!   a moment before ckbadger indexes it, so the request first waits, at most
//!   [`PIPELINE_TIP_WAIT`], for the two tips to agree; it holds no read view
//!   while it waits or while the node answers (round 2 after the gate, N3:
//!   catch-up is exclusive with pinned views, so a node that accepts a call
//!   and does not answer would hold the whole API's view back), and the
//!   snapshot is built under the one view whose tip ended the wait;
//! - NEXT is a prediction from the committable pool transactions and the
//!   consensus block limits.
//!
//! Chain-guaranteed invariants are checked, never repaired: a violation is a
//! 500 naming the invariant (C1–C6, P1, P3) and the block/transaction it broke
//! on.
//!
//! Read-only: store + node DB (`CkbChainReader`) reads and node RPC calls.

use axum::{extract::State, routing::get, Extension, Json, Router};
use ckb_store_reader::CkbChainReader;
use ckb_types::core::Capacity;
use ckb_types::packed;
use ckb_types::prelude::*;
use ckbadger_store::read_view::{self, ReadViewGuard};
use ckbadger_store::types::SyncStatus;
use ckbadger_store::{CachedBlockHeader, CkbadgerStore, TxIndexEntry};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

use crate::cache::{BoundedCache, CacheTtl, InMemoryCache};
use crate::consensus::{ConsensusParams, ProposalWindow};
use crate::cycles::paused_by_deep_fork_at;
use crate::pool::{HttpPoolSource, PoolSource, RawTxPool, TxPoolInfo};
use crate::response::{ok, ApiError, ApiResult, ApiRouteError};
use crate::routes::blocks::{fetch_block_economic_state, BlockEconomicState};
use crate::routes::proposal_window::{
    block_proposal_zone, canonical_zone, cellbase_reward_target, earliest_proposal_in_window,
    resolve_block_proposals, ProposalCommitment, ProposalZoneCache, ZoneProposal,
};
use crate::routes::transactions::{
    tx_cycles_status, tx_fee_rate, tx_fee_rate_value, tx_serialized_size_in_block, TxCyclesStatus,
};
use crate::{AppState, RequestReadView, RequestWait};

/// Blocks the snapshot shows, newest first (frontend `layout.ts` `G.maxBlocks`).
pub(crate) const PIPELINE_BLOCKS: i64 = 24;
/// Committed transactions served per block besides the cellbase: the most a
/// card can draw — its field is `BLOCK_FIELD_CAPACITY` = `G.cardCols ×
/// G.fieldRows` = 8 × 5 cells in frontend `layout.ts` and the cellbase takes
/// the first, so 39 1×1 squares. NEXT's card is the same size and lists the same.
pub(crate) const PIPELINE_BLOCK_TXS: usize = 39;

/// Pending pool transactions served: the pending card's body capacity,
/// `POOL_PENDING_CAPACITY` = `G.cardCols × G.poolRows` = 8 × 7 in frontend
/// `layout.ts`.
pub(crate) const PIPELINE_POOL_PENDING: usize = 56;
/// Proposed pool transactions served: the proposed card's body capacity,
/// `POOL_PROPOSED_CAPACITY` = `G.cardCols × G.poolRows` = 8 × 7 in frontend
/// `layout.ts`.
pub(crate) const PIPELINE_POOL_PROPOSED: usize = 56;

/// Genesis is the chain's first block; nothing lies below it.
const GENESIS: i64 = 0;

/// How long `/pipeline` waits for ckbadger's sync tip and the node's pool tip
/// to agree before it serves the chain alone, as `poolTipMismatch`.
///
/// The node attaches a block before ckbadger has it: the live indexer polls
/// the node once a second (`[indexer] poll_interval_ms` = 1000), writes the
/// block, and this API's secondaries see it at their next catch-up, which
/// also runs once a second. On mainnet the store view trails the node by
/// 1–2 s, and by up to ~3 s when both cadences line up badly; the pool can
/// trail too, since ckb updates it asynchronously after attaching a block. A
/// 3 s bound covers that normal lag, so a mismatch past it means the indexer
/// really is behind. It is also well under the 8–10 s mainnet block interval,
/// so a waited snapshot is still the newest one when it is served.
pub const PIPELINE_TIP_WAIT: Duration = Duration::from_secs(3);

/// How often a waiting `/pipeline` re-reads both tips.
///
/// The store view only advances at the API's 1 s catch-up, so polling much
/// faster buys nothing, while each attempt briefly pins a view and asks the
/// node for `tx_pool_info`. A quarter of the catch-up cadence serves a
/// snapshot within 250 ms of the catch-up that makes the tips agree, in at
/// most 13 attempts per waiting request (one at once, one per poll, the last
/// at the deadline).
const PIPELINE_TIP_POLL: Duration = Duration::from_millis(250);

pub fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/pipeline", get(get_pipeline))
}

// ---------------------------------------------------------------------------
// Wire types (the contract the frontend renders; camelCase)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineSnapshot {
    pub status: SnapshotStatus,
    pub consensus: PipelineConsensus,
    /// ckbadger's sync tip (store).
    pub tip: BlockRef,
    /// The node's tip as `tx_pool_info` reports it.
    pub pool_tip: BlockRef,
    /// Newest first, at most [`PIPELINE_BLOCKS`].
    pub blocks: Vec<PipelineBlock>,
    /// `None` unless `status` is `ok`.
    pub pool: Option<PipelinePool>,
    /// `None` unless `status` is `ok`.
    pub next: Option<PipelineNext>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SnapshotStatus {
    /// The tx pool was read at ckbadger's sync tip: pool and chain are one view.
    Ok,
    /// The node's pool tip still differs from ckbadger's sync tip (number or
    /// hash), or moved while the pool was read, after [`PIPELINE_TIP_WAIT`]:
    /// pool stages cannot be derived from the chain the snapshot shows, and
    /// the indexer (or the node's pool) really is behind.
    PoolTipMismatch,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelinePool {
    pub pending: Vec<PipelinePoolTx>,
    pub proposed: Vec<PipelinePoolTx>,
    /// Counts before truncation.
    pub pending_total: usize,
    pub proposed_total: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelinePoolTx {
    pub hash: String,
    /// The node's entry size: serialized size in block (molecule + 4).
    pub size: u64,
    pub fee: String,
    /// Shannons per 1000 bytes, [`tx_fee_rate`].
    pub fee_rate: String,
    pub cycles: u64,
    /// When the node accepted it into its pool, ms.
    pub arrived_at: u64,
    /// Set exactly for the transactions in `proposed`.
    pub proposed_in: Option<ProposedIn>,
    /// The next block (tip + 1) may commit it: staged on a proposal of
    /// `[tip + 1 - farthest, tip + 1 - closest]`. False for a pending one and
    /// for one staged on a proposal still too recent (the node's gap). The
    /// transaction's own fact (lane Q, READ-Q2 Q2-2): a chip its committed twin
    /// made `committed` says nothing of it.
    pub committable: bool,
}

/// The predicted next block, cellbase excluded.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineNext {
    /// Largest first, at most [`PIPELINE_BLOCK_TXS`] (as a block's `txs`).
    pub txs: Vec<NextTx>,
    /// Predicted transactions beyond `txs`.
    pub omitted_txs: usize,
    pub bytes: u64,
    pub cycles: u64,
    /// Proposals the next block can carry: unproposed pool transactions, up
    /// to `max_block_proposals_limit`.
    pub proposals: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NextTx {
    pub hash: String,
    /// Serialized size in block (molecule + 4), as [`PipelinePoolTx::size`].
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineConsensus {
    pub proposal_window_closest: i64,
    pub proposal_window_farthest: i64,
    pub max_block_bytes: u64,
    pub max_block_cycles: u64,
    pub max_block_proposals: u64,
}

impl From<&ConsensusParams> for PipelineConsensus {
    fn from(params: &ConsensusParams) -> Self {
        Self {
            proposal_window_closest: params.tx_proposal_window.closest(),
            proposal_window_farthest: params.tx_proposal_window.farthest(),
            max_block_bytes: params.max_block_bytes,
            max_block_cycles: params.max_block_cycles,
            max_block_proposals: params.max_block_proposals_limit,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockRef {
    pub number: i64,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineBlock {
    pub number: i64,
    pub hash: String,
    pub parent_hash: String,
    pub timestamp: String,
    /// Transactions in the block, cellbase included.
    pub tx_count: usize,
    /// Σ serialized size in block (molecule + 4) of every transaction,
    /// cellbase included.
    pub bytes: i64,
    pub cycles: Option<i64>,
    pub cycles_pending: bool,
    /// Zone order: the block's own proposals first, then its uncles'.
    pub proposals: Vec<PipelineProposal>,
    pub uncles: Vec<BlockRef>,
    /// Largest first, at most [`PIPELINE_BLOCK_TXS`]; the cellbase is served
    /// separately.
    pub txs: Vec<PipelineTx>,
    /// `tx_count - 1 - txs.len()`.
    pub omitted_txs: usize,
    pub cellbase: PipelineCellbase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProposalState {
    /// Proposed in a block too recent for the next block to commit it.
    Early,
    /// Committable now and still inside its window.
    Waiting,
    Committed,
    /// Its window closed without a commit.
    Expired,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineProposal {
    pub short_id: String,
    /// Index into [`PipelineBlock::uncles`]; `None` for the block's own.
    pub uncle_index: Option<usize>,
    pub state: ProposalState,
    /// The transaction the chip links to: the first its id names that the
    /// chain committed (chain order), else `pool_tx_hash`.
    pub tx_hash: Option<String>,
    /// The pool transaction its id names now (pending or proposed), whatever
    /// its commitments: a fact of its own beside them (READ-Q2 Q2-2). T1
    /// committed under the id, T2 under it in the pool: `commitments` names
    /// T1, this T2, and P3 checks a staged transaction against this.
    pub pool_tx_hash: Option<String>,
    /// Every committed transaction its id names, in chain order (RFC 0020: all
    /// that share an id are proposed), each with its block and, when another
    /// block's proposal is the one it was committed on (an uncle's copy of a
    /// proposal the chain already had, a re-proposal), that block's.
    pub commitments: Vec<PipelineCommitment>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineCommitment {
    pub tx_hash: String,
    pub block: i64,
    pub committed_on: Option<PipelineCommittedOn>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineCommittedOn {
    pub block: i64,
    /// The uncle (its own number) that carried that proposal; `None` for the
    /// block's own.
    pub uncle_number: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedIn {
    pub block: i64,
    pub uncle_index: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineTx {
    pub hash: String,
    pub size: i32,
    pub fee: String,
    /// Shannons per 1000 bytes, [`tx_fee_rate`].
    pub fee_rate: String,
    pub cycles: Option<i64>,
    pub cycles_status: TxCyclesStatus,
    pub proposed_in: ProposedIn,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineCellbase {
    pub hash: String,
    pub size: i32,
    /// The block whose reward this cellbase pays, and that reward.
    ///
    /// `None` exactly when the block is at height `farthest + 1` or below
    /// (blocks 1–11 on mainnet): its target would be genesis or earlier, CKB
    /// finalizes no reward there, and its cellbase has no output. Every other
    /// shown block finalizes its target by construction (C4), so its `pays`
    /// is always present; a node that cannot report it is an error, never a
    /// `None`.
    pub pays: Option<CellbasePays>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellbasePays {
    /// The target block, `X - (farthest + 1)`, which the node reports
    /// finalized at this cellbase's block.
    pub number: i64,
    pub hash: String,
    pub reward: CellbaseReward,
}

/// The target block's reward, as `get_block_economic_state(target)
/// .miner_reward` reports it. Amounts are exact shannons, decimal strings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellbaseReward {
    /// Primary issuance: the target's whole primary block reward.
    pub primary: String,
    /// The miner's share of the target's secondary issuance.
    pub secondary: String,
    /// The fees of the transactions the target committed, less the
    /// proposers' share.
    pub committed: String,
    /// The proposers' share of the fees of the transactions the target (or an
    /// uncle it embeds) proposed first, committed within their window.
    pub proposal: String,
    /// `primary + secondary + committed + proposal`.
    pub total: String,
    /// Whether the cellbase pays it. CKB pays a reward by creating the
    /// cellbase's one output, of capacity `total`, under the lock the target's
    /// cellbase witness names; when `total` cannot cover that cell's own
    /// occupied capacity the cellbase has no output and the reward is not
    /// issued, so `paid` is `false`. Otherwise the output's capacity is
    /// exactly `total` (C6).
    pub paid: bool,
}

fn hex(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(bytes))
}

// ---------------------------------------------------------------------------
// Chain loading (store + node DB, under the request's pinned read view)
// ---------------------------------------------------------------------------

/// What one block contributes, as the node DB holds it. Immutable per block
/// hash, so it is cached by hash.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct NodeBody {
    /// The node header's parent hash (the store keeps no parent hash: the
    /// parent of block n is the store's header of block n-1).
    parent_hash: [u8; 32],
    /// `(number, hash)` of each embedded uncle, in embedding order.
    uncles: Vec<(i64, [u8; 32])>,
    zone: Vec<ZoneProposal>,
    /// Transaction hashes in block order; index 0 is the cellbase.
    tx_hashes: Vec<[u8; 32]>,
    /// The capacity of each cellbase output, shannons (CKB allows none or
    /// one).
    cellbase_capacities: Vec<u64>,
}

fn node_body_cache_key(hash: &[u8; 32]) -> String {
    format!("pipeline:node-body:{}", hex::encode(hash))
}

/// A loaded block: the store header, the node body, and — for the blocks the
/// snapshot shows — the store's per-transaction rows, index-aligned with
/// `body.tx_hashes`.
#[derive(Debug, Clone)]
struct LoadedBlock {
    number: i64,
    hash: [u8; 32],
    header: CachedBlockHeader,
    body: NodeBody,
    txs: Option<Vec<TxIndexEntry>>,
    /// A shown block's: what each proposal of its zone committed, index-aligned
    /// with `body.zone` ([`resolve_block_proposals`]), kept by the store's tip
    /// hash ([`PipelineCommitmentsCache`]).
    commitments: Option<BlockCommitments>,
}

/// The chain the snapshot is derived from: the shown blocks plus the
/// `farthest` older blocks whose proposal zones the oldest shown block's
/// transactions may have been proposed in.
#[derive(Debug, Clone)]
struct LoadedChain {
    tip: i64,
    /// Ascending, contiguous, ending at `tip`.
    blocks: BTreeMap<i64, LoadedBlock>,
}

impl LoadedChain {
    /// Shown blocks, newest first. Genesis is never shown: it is not mined, and
    /// it neither proposes nor commits a proposed transaction.
    fn shown(&self) -> impl Iterator<Item = &LoadedBlock> {
        self.blocks
            .values()
            .rev()
            .take_while(|b| b.number > self.tip - PIPELINE_BLOCKS && b.number > GENESIS)
    }
}

fn hash32(bytes: &[u8], what: &str) -> Result<[u8; 32], ApiRouteError> {
    <[u8; 32]>::try_from(bytes)
        .map_err(|_| ApiError::internal(format!("{what} is {} bytes, not 32", bytes.len())))
}

/// ckbadger's sync tip, as one pinned read view reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SyncTip {
    number: i64,
    hash: [u8; 32],
}

fn sync_tip_of(sync: &SyncStatus) -> Result<SyncTip, ApiRouteError> {
    if sync.tip_block_hash.is_empty() {
        return Err(ApiError::initializing(
            "no block indexed yet (indexer still starting?)",
        ));
    }
    Ok(SyncTip {
        number: sync.tip_block_number,
        hash: hash32(&sync.tip_block_hash, "sync tip hash")?,
    })
}

/// One pinned read view and ckbadger's sync status and tip as read under it.
/// Every store and node-DB read of one snapshot happens while this is alive,
/// so the whole chain section is one view; no node RPC is asked while it is
/// (round 2 after the gate, N3: catch-up is exclusive with pinned views, so a
/// node that accepts a call and does not answer would hold the whole API's
/// view back for as long as the client waits).
struct PinnedTip {
    tip: SyncTip,
    /// The sync status the tip was read from: the cycles dispatch decides by
    /// it after the view is released.
    status: SyncStatus,
    _view: ReadViewGuard,
}

/// Pin a fresh read view and read the sync status and tip under it.
async fn pin_sync_tip(store: &Arc<CkbadgerStore>) -> Result<PinnedTip, ApiRouteError> {
    let store = store.clone();
    tokio::task::spawn_blocking(move || {
        let view = read_view::acquire_read();
        let status = store
            .get_sync_status()
            .map_err(|e| ApiError::internal(format!("sync status unavailable: {e}")))?;
        let tip = sync_tip_of(&status)?;
        Ok(PinnedTip {
            tip,
            status,
            _view: view,
        })
    })
    .await
    .map_err(|e| ApiError::internal(format!("pipeline sync tip read panicked: {e}")))?
}

/// How many tips' resolutions [`PipelineCommitmentsCache`] keeps: the tip and
/// a few before it (a reorg back to a tip finds it), each the 24 shown
/// blocks' commitments. Sized (READ-Q3 Q3-5 b): a commitment is about 120
/// bytes; 24 blocks of 4,500 ids each naming one transaction is about 16 MB
/// a tip, 65 MB for the four, at that shape; today's tips hold tens.
pub(crate) const PIPELINE_COMMITMENTS_CACHE: NonZeroUsize = match NonZeroUsize::new(4) {
    Some(capacity) => capacity,
    None => unreachable!(),
};

/// What each shown block's proposals committed ([`resolve_block_proposals`]),
/// by shown block number, kept by the STORE'S TIP HASH it was resolved at
/// (READ-Q2 Q2-5: every poll of every client resolved the 24 blocks again).
///
/// That key fixes the value: a tip hash fixes the canonical chain below it,
/// hence the shown blocks (the 24 ending at the tip), their zones and the
/// range blocks' zones (each fixed by its hash), and the store's transaction
/// hash map at that tip (the indexer commits a block's rows and the sync tip
/// that names it in one batch, so the rows a view holds are exactly the
/// canonical transactions up to its tip). A new tip resolves again (a new
/// commitment may name any shown proposal); a reorg at the same height is
/// another hash; the consensus window is the process's. The oldest insert
/// goes first.
pub struct PipelineCommitmentsCache(BoundedCache<[u8; 32], Arc<ShownCommitments>>);

/// A shown block's resolution: what each proposal of its zone committed.
type BlockCommitments = Arc<Vec<Vec<ProposalCommitment>>>;

/// The shown blocks' resolutions at one tip, by block number.
type ShownCommitments = BTreeMap<i64, BlockCommitments>;

impl PipelineCommitmentsCache {
    pub fn new() -> Self {
        Self(BoundedCache::new(PIPELINE_COMMITMENTS_CACHE))
    }
}

impl Default for PipelineCommitmentsCache {
    fn default() -> Self {
        Self::new()
    }
}

/// The caches [`load_chain`] reads through: node bodies, canonical zones by
/// block hash, the shown blocks' resolution by tip hash.
struct ChainCaches<'a> {
    mem_cache: &'a InMemoryCache,
    zones: &'a ProposalZoneCache,
    commitments: &'a PipelineCommitmentsCache,
}

/// Load the chain ending at `tip`, the sync tip read under the caller's pinned
/// view (the one the pool read was compared against).
fn load_chain(
    store: &CkbadgerStore,
    ckb: &CkbChainReader,
    caches: ChainCaches<'_>,
    window: ProposalWindow,
    sync_tip: SyncTip,
) -> Result<LoadedChain, ApiRouteError> {
    let ChainCaches {
        mem_cache,
        zones,
        commitments: kept,
    } = caches;
    let SyncTip {
        number: tip,
        hash: tip_hash,
    } = sync_tip;

    let span = (PIPELINE_BLOCKS - 1) + window.farthest();
    let lowest = (tip - span).max(GENESIS);
    let lowest_shown = tip - PIPELINE_BLOCKS + 1;

    let mut blocks = BTreeMap::new();
    for number in lowest..=tip {
        let header = store
            .get_block_header(number)
            .map_err(|e| ApiError::internal(format!("block {number} header read failed: {e}")))?
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "store has no header for block {number} below its sync tip {tip}"
                ))
            })?;
        let hash = hash32(&header.hash, &format!("block {number} hash"))?;
        let body = load_node_body(ckb, mem_cache, number, &hash)?;
        let txs = if number >= lowest_shown && number > GENESIS {
            Some(load_store_txs(store, number, &hash, &header, &body)?)
        } else {
            None
        };
        blocks.insert(
            number,
            LoadedBlock {
                number,
                hash,
                header,
                body,
                txs,
                commitments: None,
            },
        );
    }

    let tip_block = &blocks[&tip];
    if tip_block.hash != tip_hash {
        return Err(ApiError::internal(format!(
            "C5: sync tip is block {tip} {} but the store header at {tip} is {}",
            hex(&tip_hash),
            hex(&tip_block.hash)
        )));
    }

    // What each shown block's proposals committed: the one resolver (READ-Q
    // Q3), once a tip (READ-Q2 Q2-5). A loaded block's zone is the store's
    // canonical block's (C1), the zone `canonical_zone` reads; a range block
    // older than the loaded chain (a copy of a proposal committed long before)
    // is read by it.
    let shown: Vec<i64> = blocks
        .keys()
        .copied()
        .filter(|n| *n >= lowest_shown && *n > GENESIS)
        .collect();
    let resolved = match kept.0.get(&tip_hash) {
        Some(resolved) => resolved,
        None => {
            let mut by_block = BTreeMap::new();
            for &number in &shown {
                let zone = &blocks[&number].body.zone;
                let resolution = resolve_block_proposals(store, window, number, zone, |n| {
                    match blocks.get(&n) {
                        Some(loaded) => Ok(Arc::new(loaded.body.zone.clone())),
                        None => canonical_zone(ckb, store, zones, tip, n),
                    }
                })
                .map_err(|e| ApiError::internal(format!("pipeline: {e}")))?;
                by_block.insert(number, Arc::new(resolution));
            }
            let resolved = Arc::new(by_block);
            kept.0.insert(tip_hash, resolved.clone());
            resolved
        }
    };
    for number in shown {
        let resolution = resolved.get(&number).cloned().ok_or_else(|| {
            ApiError::internal(format!(
                "pipeline: the resolution kept at tip {tip} {} has no shown block {number}",
                hex(&tip_hash)
            ))
        })?;
        let block = blocks.get_mut(&number).ok_or_else(|| {
            ApiError::internal(format!("pipeline: shown block {number} was not loaded"))
        })?;
        block.commitments = Some(resolution);
    }

    Ok(LoadedChain { tip, blocks })
}

/// C1: every block the snapshot reads is in the node DB under the hash the
/// store indexed it by, at the same height.
fn load_node_body(
    ckb: &CkbChainReader,
    mem_cache: &InMemoryCache,
    number: i64,
    hash: &[u8; 32],
) -> Result<NodeBody, ApiRouteError> {
    let key = node_body_cache_key(hash);
    if let Some(cached) = mem_cache.get::<NodeBody>(&key) {
        return Ok(cached);
    }
    let block = ckb
        .get_block(hash)
        .map_err(ApiError::node_store)?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "C1: block {number} {} is indexed but not in the node DB",
                hex(hash)
            ))
        })?;
    if block.number() as i64 != number {
        return Err(ApiError::internal(format!(
            "C1: block {} is at height {} in the node DB but at {number} in the store",
            hex(hash),
            block.number()
        )));
    }
    let body = NodeBody {
        parent_hash: block.parent_hash().unpack(),
        uncles: block
            .uncles()
            .into_iter()
            .map(|uncle| (uncle.number() as i64, uncle.hash().unpack()))
            .collect(),
        zone: block_proposal_zone(&block),
        tx_hashes: block
            .transactions()
            .iter()
            .map(|tx| tx.hash().unpack())
            .collect(),
        cellbase_capacities: block
            .transactions()
            .first()
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "C3: block {number} {} has no transactions in the node DB, not even a \
                     cellbase",
                    hex(hash)
                ))
            })?
            .outputs()
            .into_iter()
            .map(|output| output.capacity().unpack())
            .collect(),
    };
    mem_cache.set(&key, &body, CacheTtl::BLOCK);
    Ok(body)
}

/// The store's per-transaction rows of a shown block. They must line up with
/// the node block one to one: the hash comes from the node, size/fee/cycles
/// from the store, joined by index.
fn load_store_txs(
    store: &CkbadgerStore,
    number: i64,
    hash: &[u8; 32],
    header: &CachedBlockHeader,
    body: &NodeBody,
) -> Result<Vec<TxIndexEntry>, ApiRouteError> {
    let rows = store
        .list_block_txs(number)
        .map_err(|e| ApiError::internal(format!("block {number} tx rows read failed: {e}")))?;
    let coherent = rows.len() == body.tx_hashes.len()
        && usize::try_from(header.transactions_count) == Ok(rows.len())
        && rows
            .iter()
            .enumerate()
            .all(|(i, (tx_idx, _))| usize::try_from(*tx_idx) == Ok(i));
    if !coherent {
        return Err(ApiError::internal(format!(
            "C1: block {number} {}: the store indexes {} transaction rows (header says {}), \
             the node block has {}",
            hex(hash),
            rows.len(),
            header.transactions_count,
            body.tx_hashes.len()
        )));
    }
    Ok(rows.into_iter().map(|(_, entry)| entry).collect())
}

// ---------------------------------------------------------------------------
// Derivation (pure)
// ---------------------------------------------------------------------------

/// The state of a proposal made in `proposer` that `commit` (if any) resolved,
/// seen from `tip`.
fn proposal_state(
    window: ProposalWindow,
    tip: i64,
    proposer: i64,
    committed: bool,
) -> ProposalState {
    if committed {
        ProposalState::Committed
    } else if proposer + window.closest() > tip + 1 {
        ProposalState::Early
    } else if proposer + window.farthest() > tip {
        ProposalState::Waiting
    } else {
        ProposalState::Expired
    }
}

/// Build the shown blocks, newest first. `pays` maps each shown block number to
/// what its cellbase pays, verified. Fails with the invariant (C2, C3, C5) and
/// the block/transaction it broke on.
fn build_chain(
    window: ProposalWindow,
    chain: &LoadedChain,
    pays: &HashMap<i64, Option<CellbasePays>>,
) -> Result<Vec<PipelineBlock>, String> {
    // C5: the blocks read form one chain: each node block names the store's
    // block below it as its parent.
    for (parent, block) in chain.blocks.values().zip(chain.blocks.values().skip(1)) {
        if block.body.parent_hash != parent.hash {
            return Err(format!(
                "C5: block {} {} names parent {} but block {} is {}",
                block.number,
                hex(&block.hash),
                hex(&block.body.parent_hash),
                parent.number,
                hex(&parent.hash)
            ));
        }
    }

    let zone_at = |n: i64| -> Result<Option<&[ZoneProposal]>, String> {
        chain
            .blocks
            .get(&n)
            .map(|b| Some(b.body.zone.as_slice()))
            .ok_or_else(|| format!("block {n} inside a proposal window was not loaded"))
    };

    let mut shown = Vec::new();
    for block in chain.shown() {
        let number = block.number;
        let txs = block
            .txs
            .as_ref()
            .ok_or_else(|| format!("shown block {number} was loaded without its transactions"))?;

        // C3: exactly one cellbase, at index 0.
        let cellbase_at_zero = txs.first().is_some_and(|entry| entry.is_cellbase);
        let extra_cellbase = txs.iter().skip(1).position(|entry| entry.is_cellbase);
        if !cellbase_at_zero || extra_cellbase.is_some() {
            return Err(format!(
                "C3: block {number} {} must have exactly one cellbase, at index 0 \
                 (index 0 cellbase: {cellbase_at_zero}, another cellbase at index: {:?})",
                hex(&block.hash),
                extra_cellbase.map(|i| i + 1)
            ));
        }

        // Proposals and what they committed (the one resolver, at load).
        let resolved = block.commitments.as_ref().ok_or_else(|| {
            format!("shown block {number} was loaded without its proposals' commitments")
        })?;
        let proposals = block
            .body
            .zone
            .iter()
            .zip(resolved.iter())
            .map(|(proposal, commitments)| PipelineProposal {
                short_id: hex(&proposal.short_id),
                uncle_index: proposal.uncle.as_ref().map(|u| u.index),
                state: proposal_state(window, chain.tip, number, !commitments.is_empty()),
                tx_hash: commitments.first().map(|c| hex(&c.tx_hash)),
                pool_tx_hash: None,
                commitments: commitments
                    .iter()
                    .map(|c| PipelineCommitment {
                        tx_hash: hex(&c.tx_hash),
                        block: c.block_number,
                        committed_on: c.committed_on.as_ref().map(|hit| PipelineCommittedOn {
                            block: hit.block_number,
                            uncle_number: hit.uncle.as_ref().map(|u| u.number),
                        }),
                    })
                    .collect(),
            })
            .collect();

        // Committed transactions.
        let mut bytes: i64 = 0;
        let mut any_failed = false;
        let mut committed = Vec::with_capacity(txs.len());
        for (index, (entry, tx_hash)) in txs.iter().zip(&block.body.tx_hashes).enumerate() {
            let size = tx_serialized_size_in_block(entry.tx_size);
            bytes += i64::from(size);
            if index == 0 {
                continue;
            }
            let status = tx_cycles_status(entry.cycles);
            any_failed |= status == TxCyclesStatus::Failed;
            // C2: a committed transaction was proposed inside its window.
            let hit = earliest_proposal_in_window(window, number, &tx_hash[..10], &zone_at)?
                .ok_or_else(|| {
                    format!(
                        "C2: block {number} commits {} but no block in [{}, {}] proposed it",
                        hex(tx_hash),
                        number - window.farthest(),
                        number - window.closest()
                    )
                })?;
            let fee = u128::try_from(entry.fee).map_err(|_| {
                format!(
                    "block {number} tx {} has negative fee {}",
                    hex(tx_hash),
                    entry.fee
                )
            })?;
            committed.push((
                index,
                PipelineTx {
                    hash: hex(tx_hash),
                    size,
                    fee: entry.fee.to_string(),
                    fee_rate: tx_fee_rate(fee, size),
                    cycles: (status == TxCyclesStatus::Done)
                        .then_some(entry.cycles)
                        .flatten(),
                    cycles_status: status,
                    proposed_in: ProposedIn {
                        block: hit.block_number,
                        uncle_index: hit.uncle.map(|u| u.index),
                    },
                },
            ));
        }
        committed.sort_by(|(ia, a), (ib, b)| b.size.cmp(&a.size).then(ia.cmp(ib)));
        let non_cellbase = committed.len();
        committed.truncate(PIPELINE_BLOCK_TXS);
        let omitted_txs = non_cellbase - committed.len();

        let cellbase_hash = block.body.tx_hashes[0];
        let timestamp = chrono::DateTime::from_timestamp_millis(block.header.timestamp)
            .ok_or_else(|| {
                format!(
                    "block {number} timestamp {} ms is out of range",
                    block.header.timestamp
                )
            })?
            .to_rfc3339();

        shown.push(PipelineBlock {
            number,
            hash: hex(&block.hash),
            parent_hash: hex(&block.body.parent_hash),
            timestamp,
            tx_count: txs.len(),
            bytes,
            cycles: block.header.cycles,
            cycles_pending: block.header.cycles.is_none() && !any_failed,
            proposals,
            uncles: block
                .body
                .uncles
                .iter()
                .map(|(number, hash)| BlockRef {
                    number: *number,
                    hash: hex(hash),
                })
                .collect(),
            txs: committed.into_iter().map(|(_, tx)| tx).collect(),
            omitted_txs,
            cellbase: PipelineCellbase {
                hash: hex(&cellbase_hash),
                size: tx_serialized_size_in_block(txs[0].tx_size),
                pays: pays
                    .get(&number)
                    .cloned()
                    .ok_or_else(|| format!("reward target of block {number} was not resolved"))?,
            },
        });
    }
    Ok(shown)
}

// ---------------------------------------------------------------------------
// Cellbase payments (node RPC + node DB, cached per paying block hash)
// ---------------------------------------------------------------------------

/// How many verified cellbase payments `/pipeline` keeps: twice the blocks it
/// shows, so the blocks a reorg replaced never push the shown ones out. A new
/// block adds one entry; the oldest insert goes first.
pub(crate) const PIPELINE_PAYS_CACHE: NonZeroUsize =
    NonZeroUsize::new(2 * PIPELINE_BLOCKS as usize).expect("PIPELINE_BLOCKS is positive");

/// What each shown block's cellbase pays — its target and that target's
/// reward, verified (C4, C6) — keyed by the PAYING block's hash.
///
/// That key fixes the value: a block hash fixes every ancestor, hence the
/// target, the target's reward (its proposal reward depends on the blocks up
/// to the payer's parent) and the payer's cellbase output. The target's own
/// hash would not: its `get_block_economic_state` follows whichever chain the
/// node holds above it.
pub struct PipelinePaysCache(BoundedCache<[u8; 32], CellbasePays>);

impl PipelinePaysCache {
    pub fn new() -> Self {
        Self(BoundedCache::new(PIPELINE_PAYS_CACHE))
    }
}

impl Default for PipelinePaysCache {
    fn default() -> Self {
        Self::new()
    }
}

impl CellbaseReward {
    fn new(economic_state: &BlockEconomicState, paid: bool) -> Self {
        let reward = economic_state.miner_reward;
        Self {
            primary: reward.primary.to_string(),
            secondary: reward.secondary.to_string(),
            committed: reward.committed.to_string(),
            proposal: reward.proposal.to_string(),
            total: economic_state.miner_reward_total.to_string(),
            paid,
        }
    }
}

/// What one shown block's cellbase payment reads of the store and the node
/// DB, read under the snapshot's view before the node is asked
/// ([`read_pays`]); the node is asked with no view pinned ([`resolve_pays`]).
enum PaysRead {
    /// No finalization target: the cellbase pays nothing (checked: it has no
    /// output).
    Nothing,
    /// Verified by an earlier snapshot (kept by the paying block's hash).
    Kept(CellbasePays),
    /// To ask the node: the target and, where the cellbase has no output,
    /// the lock the target's cellbase witness names (C6's capacity test),
    /// read from the node DB (a block by hash: its content is fixed).
    Ask {
        target: i64,
        target_hash: [u8; 32],
        reward_lock: Option<Result<packed::Script, String>>,
    },
}

/// What block `X`'s cellbase pays: block `X - (farthest + 1)`'s reward (the
/// finalization delay). Blocks whose target would be genesis or earlier pay
/// nothing and have no reward output. The store and node-DB part, under the
/// snapshot's view: the target's hash (the loaded chain's, or the store's
/// header), and the reward lock C6 may need.
fn read_pays(
    store: &CkbadgerStore,
    ckb: &CkbChainReader,
    pays_cache: &PipelinePaysCache,
    window: ProposalWindow,
    chain: &LoadedChain,
    block: &LoadedBlock,
) -> Result<PaysRead, ApiRouteError> {
    let Some(target) = cellbase_reward_target(window, block.number) else {
        // ckb `RewardVerifier`: without a finalization target the cellbase
        // creates no output.
        if !block.body.cellbase_capacities.is_empty() {
            return Err(ApiError::internal(format!(
                "C6: block {} {} has no reward to pay (its target would be genesis or \
                 earlier), yet its cellbase has {} output(s)",
                block.number,
                hex(&block.hash),
                block.body.cellbase_capacities.len()
            )));
        }
        return Ok(PaysRead::Nothing);
    };
    if let Some(cached) = pays_cache.0.get(&block.hash) {
        return Ok(PaysRead::Kept(cached));
    }
    let target_hash = match chain.blocks.get(&target) {
        Some(loaded) => loaded.hash,
        None => {
            let header = store
                .get_block_header(target)
                .map_err(|e| ApiError::internal(format!("block {target} header read failed: {e}")))?
                .ok_or_else(|| {
                    ApiError::internal(format!(
                        "store has no header for block {target}, the reward target of block {}",
                        block.number
                    ))
                })?;
            hash32(&header.hash, &format!("block {target} hash"))?
        }
    };
    let reward_lock = block
        .body
        .cellbase_capacities
        .is_empty()
        .then(|| reward_lock(ckb, target, &target_hash));
    Ok(PaysRead::Ask {
        target,
        target_hash,
        reward_lock,
    })
}

/// What block `block`'s cellbase pays, from what [`read_pays`] read: the node
/// is asked for the target's reward (no view pinned). C4: the node reports
/// that target finalized AT the paying block. C6: the cellbase pays the
/// reported reward by CKB's rule.
async fn resolve_pays(
    state: &AppState,
    block: &LoadedBlock,
    read: PaysRead,
) -> Result<Option<CellbasePays>, ApiRouteError> {
    let (target, target_hash, reward_lock) = match read {
        PaysRead::Nothing => return Ok(None),
        PaysRead::Kept(pays) => return Ok(Some(pays)),
        PaysRead::Ask {
            target,
            target_hash,
            reward_lock,
        } => (target, target_hash, reward_lock),
    };
    let economic_state = fetch_block_economic_state(&state.node_rpc, &target_hash)
        .await
        .map_err(|(status, Json(mut error))| {
            error.message = format!(
                "block {} {} pays the reward of block {target}: {}",
                block.number,
                hex(&block.hash),
                error.message
            );
            (status, Json(error))
        })?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "C4: block {} {} is indexed, yet the node reports its reward target \
                 block {target} {} as not finalized",
                block.number,
                hex(&block.hash),
                hex(&target_hash)
            ))
        })?;
    if economic_state.finalized_at != block.hash {
        return Err(ApiError::internal(format!(
            "C4: block {target} {} is the reward target of block {} {}, but the node \
             reports it finalized at {}",
            hex(&target_hash),
            block.number,
            hex(&block.hash),
            hex(&economic_state.finalized_at)
        )));
    }
    let total = economic_state.miner_reward_total;
    let paid = cellbase_pays_reward(&block.body.cellbase_capacities, total, || {
        let lock = reward_lock.ok_or_else(|| {
            "the reward lock was not read for a cellbase with no output".to_string()
        })??;
        reward_cell_lacks_capacity(lock, total)
    })
    .map_err(|e| {
        ApiError::internal(format!(
            "C6: block {} {} pays the reward of block {target} {} ({:?}, total {total}): {e}",
            block.number,
            hex(&block.hash),
            hex(&target_hash),
            economic_state.miner_reward
        ))
    })?;
    let pays = CellbasePays {
        number: target,
        hash: hex(&target_hash),
        reward: CellbaseReward::new(&economic_state, paid),
    };
    state.pipeline_pays.0.insert(block.hash, pays.clone());
    Ok(Some(pays))
}

/// C6, ckb's `RewardVerifier` rule for a block with a finalization target:
/// its cellbase pays the target's reward `total` as its one output, of
/// capacity exactly `total` — unless `total` cannot cover that output's own
/// occupied capacity (`lacks_capacity`), in which case the cellbase has no
/// output at all. Returns whether the reward is paid.
fn cellbase_pays_reward(
    cellbase_capacities: &[u64],
    total: u64,
    lacks_capacity: impl FnOnce() -> Result<bool, String>,
) -> Result<bool, String> {
    match cellbase_capacities {
        [capacity] if *capacity == total => Ok(true),
        [capacity] => Err(format!(
            "its cellbase output holds {capacity} shannons, not the reward total"
        )),
        [] if lacks_capacity()? => Ok(false),
        [] => Err(
            "its cellbase has no output, yet the reward covers the occupied capacity \
                   of a cell under the target's lock"
                .to_string(),
        ),
        outputs => Err(format!(
            "its cellbase has {} outputs; a cellbase has at most one",
            outputs.len()
        )),
    }
}

/// The lock the target block's cellbase witness names, from the node DB (a
/// block by hash: its content is fixed): the lock of the reward cell C6's
/// capacity test builds.
fn reward_lock(
    ckb: &CkbChainReader,
    target: i64,
    target_hash: &[u8; 32],
) -> Result<packed::Script, String> {
    let block = ckb
        .get_block(target_hash)
        .map_err(|e| format!("its target block {target}: CKB node store read failed: {e:#}"))?
        .ok_or_else(|| {
            format!(
                "its target block {target} {} is not in the node DB",
                hex(target_hash)
            )
        })?;
    let witness = block
        .transactions()
        .first()
        .and_then(|cellbase| cellbase.witnesses().get(0))
        .ok_or_else(|| format!("target block {target} has no cellbase witness in the node DB"))?;
    Ok(packed::CellbaseWitness::from_slice(&witness.raw_data())
        .map_err(|e| {
            format!("target block {target}'s cellbase witness is not a CellbaseWitness: {e}")
        })?
        .lock())
}

/// Whether a reward cell of `total` shannons under `lock` (the target's
/// cellbase witness's, [`reward_lock`]) lacks capacity for itself: the test
/// ckb's `RewardVerifier` applies (`CellOutput::is_lack_of_capacity`, no
/// data).
fn reward_cell_lacks_capacity(lock: packed::Script, total: u64) -> Result<bool, String> {
    packed::CellOutput::new_builder()
        .capacity(Capacity::shannons(total).pack())
        .lock(lock)
        .build()
        .is_lack_of_capacity(Capacity::zero())
        .map_err(|e| format!("occupied capacity of the reward cell: {e}"))
}

// ---------------------------------------------------------------------------
// Tx pool section (pure)
// ---------------------------------------------------------------------------

/// How the node labels a pool transaction. Used only to check P1: the stage
/// the snapshot serves is derived from the chain's proposal zones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum RpcPoolStage {
    Pending,
    Proposed,
}

/// One verbose `get_raw_tx_pool` entry, every field the node's own value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PoolEntry {
    hash: [u8; 32],
    rpc_stage: RpcPoolStage,
    /// The node's entry size — serialized size in block (molecule + 4), the
    /// convention `tx_serialized_size_in_block` gives committed transactions.
    size: u64,
    fee: u64,
    cycles: u64,
    arrived_at_ms: u64,
}

impl PoolEntry {
    fn short_id(&self) -> &[u8] {
        &self.hash[..10]
    }
}

/// A pool transaction with its chain-derived stage.
#[derive(Debug, Clone)]
struct ClassifiedPoolTx {
    entry: PoolEntry,
    /// The proposal that stages it: the latest one the next block may commit
    /// from, else the latest one still too recent (the node's "gap").
    proposed_in: Option<ProposedIn>,
    /// The next block (tip + 1) may commit it.
    committable: bool,
    /// Shannons per 1000 bytes — the served `feeRate`, numerically.
    fee_rate: u128,
}

/// Stage every pool transaction from the proposal zones of the blocks whose
/// proposals are still open at `tip`, and check the node's "proposed" label
/// against that (P1): a node lists as proposed only what the next block may
/// commit (`[tip + 1 - farthest, tip + 1 - closest]`).
///
/// The converse is not an invariant. A node with `[block_assembler]` moves
/// committable entries to proposed and lists its gap (`(tip + 1 - closest,
/// tip]`) as pending, but a node without one never moves anything out of
/// pending (ckb v0.209 `tx-pool/src/process.rs` `_update_tx_pool_for_reorg`,
/// `mine_mode`), so a pending label says nothing about proposals.
fn classify_pool<'z>(
    window: ProposalWindow,
    tip: i64,
    zone_at: impl Fn(i64) -> Result<&'z [ZoneProposal], String>,
    entries: Vec<PoolEntry>,
) -> Result<Vec<ClassifiedPoolTx>, String> {
    let committable_lo = tip + 1 - window.farthest();
    let committable_hi = tip + 1 - window.closest();

    // short id -> every open proposal of it, `(block, uncle index)`.
    let mut open: HashMap<&[u8], Vec<ProposedIn>> = HashMap::new();
    // block 0's zone is no open proposal: ckb counts none of the genesis block's (READ-Q3 Q3-1)
    for number in committable_lo.max(GENESIS + 1)..=tip {
        for proposal in zone_at(number)? {
            open.entry(proposal.short_id.as_slice())
                .or_default()
                .push(ProposedIn {
                    block: number,
                    uncle_index: proposal.uncle.as_ref().map(|u| u.index),
                });
        }
    }

    entries
        .into_iter()
        .map(|entry| {
            let hits = open.get(entry.short_id()).map(Vec::as_slice).unwrap_or(&[]);
            let latest = |committable: bool| {
                hits.iter()
                    .filter(|hit| (hit.block <= committable_hi) == committable)
                    .max_by_key(|hit| hit.block)
                    .copied()
            };
            let committable_hit = latest(true);
            let gap_hit = latest(false);
            let tx = hex(&entry.hash);
            if entry.rpc_stage == RpcPoolStage::Proposed && committable_hit.is_none() {
                return Err(format!(
                    "P1: the node lists {tx} as proposed at tip {tip}, but no block in \
                     [{committable_lo}, {committable_hi}] proposed it"
                ));
            }
            if entry.size == 0 {
                return Err(format!("the node reports pool tx {tx} with size 0"));
            }
            let fee_rate = tx_fee_rate_value(u128::from(entry.fee), pool_size_i32(&entry)?);
            Ok(ClassifiedPoolTx {
                proposed_in: committable_hit.or(gap_hit),
                committable: committable_hit.is_some(),
                fee_rate,
                entry,
            })
        })
        .collect()
}

fn pool_size_i32(entry: &PoolEntry) -> Result<i32, String> {
    i32::try_from(entry.size).map_err(|_| {
        format!(
            "the node reports pool tx {} with size {}, beyond any block",
            hex(&entry.hash),
            entry.size
        )
    })
}

/// Fee rate desc, then arrival asc, then hash — the order the next block's
/// packer is predicted to take committable transactions in.
fn by_fee_rate_then_arrival(a: &ClassifiedPoolTx, b: &ClassifiedPoolTx) -> std::cmp::Ordering {
    b.fee_rate
        .cmp(&a.fee_rate)
        .then(a.entry.arrived_at_ms.cmp(&b.entry.arrived_at_ms))
        .then(a.entry.hash.cmp(&b.entry.hash))
}

/// Predict the next block's transactions (cellbase excluded): the
/// committable pool transactions by fee rate desc / arrival asc, each taken
/// when it still fits `max_block_bytes` and `max_block_cycles` and skipped
/// when it does not (the packer keeps scanning). `proposals` is how many
/// unproposed transactions the next block can propose.
fn predict_next(
    consensus: &ConsensusParams,
    classified: &[ClassifiedPoolTx],
    pending_total: usize,
) -> Result<PipelineNext, String> {
    let mut candidates: Vec<&ClassifiedPoolTx> =
        classified.iter().filter(|tx| tx.committable).collect();
    candidates.sort_by(|a, b| by_fee_rate_then_arrival(a, b));

    let (mut bytes, mut cycles) = (0u64, 0u64);
    let mut picked: Vec<NextTx> = Vec::new();
    for tx in candidates {
        let with_bytes = bytes
            .checked_add(tx.entry.size)
            .ok_or_else(|| "predicted next-block bytes overflow u64".to_string())?;
        let with_cycles = cycles
            .checked_add(tx.entry.cycles)
            .ok_or_else(|| "predicted next-block cycles overflow u64".to_string())?;
        if with_bytes > consensus.max_block_bytes || with_cycles > consensus.max_block_cycles {
            continue;
        }
        bytes = with_bytes;
        cycles = with_cycles;
        picked.push(NextTx {
            hash: hex(&tx.entry.hash),
            size: tx.entry.size,
        });
    }

    // Served like a block's transactions: largest first (stable, so equal
    // sizes keep their packing order), capped at the card's capacity.
    picked.sort_by_key(|tx| std::cmp::Reverse(tx.size));
    let predicted = picked.len();
    picked.truncate(PIPELINE_BLOCK_TXS);
    let omitted_txs = predicted - picked.len();

    let pending = u64::try_from(pending_total)
        .map_err(|_| format!("pending pool count {pending_total} does not fit u64"))?;
    Ok(PipelineNext {
        txs: picked,
        omitted_txs,
        bytes,
        cycles,
        proposals: pending.min(consensus.max_block_proposals_limit),
    })
}

fn pool_tx(tx: &ClassifiedPoolTx) -> PipelinePoolTx {
    PipelinePoolTx {
        hash: hex(&tx.entry.hash),
        size: tx.entry.size,
        fee: tx.entry.fee.to_string(),
        fee_rate: tx.fee_rate.to_string(),
        cycles: tx.entry.cycles,
        arrived_at: tx.entry.arrived_at_ms,
        proposed_in: tx.proposed_in,
        committable: tx.committable,
    }
}

/// The pool grids: pending oldest first; proposed by newest proposal, then
/// oldest arrival. Truncated to the grids' capacities with the totals kept.
fn build_pool(classified: &[ClassifiedPoolTx]) -> PipelinePool {
    let mut pending: Vec<&ClassifiedPoolTx> = classified
        .iter()
        .filter(|tx| tx.proposed_in.is_none())
        .collect();
    let mut proposed: Vec<&ClassifiedPoolTx> = classified
        .iter()
        .filter(|tx| tx.proposed_in.is_some())
        .collect();
    pending.sort_by(|a, b| {
        a.entry
            .arrived_at_ms
            .cmp(&b.entry.arrived_at_ms)
            .then(a.entry.hash.cmp(&b.entry.hash))
    });
    proposed.sort_by(|a, b| {
        let block = |tx: &ClassifiedPoolTx| tx.proposed_in.map(|p| p.block);
        block(b)
            .cmp(&block(a))
            .then(a.entry.arrived_at_ms.cmp(&b.entry.arrived_at_ms))
            .then(a.entry.hash.cmp(&b.entry.hash))
    });
    let (pending_total, proposed_total) = (pending.len(), proposed.len());
    PipelinePool {
        pending: pending
            .into_iter()
            .take(PIPELINE_POOL_PENDING)
            .map(pool_tx)
            .collect(),
        proposed: proposed
            .into_iter()
            .take(PIPELINE_POOL_PROPOSED)
            .map(pool_tx)
            .collect(),
        pending_total,
        proposed_total,
    }
}

/// Name, on every proposal of a shown block, the pool transaction its id
/// names (`pool_tx_hash`), and on one that committed nothing, link the chip to
/// it; then check P3: every staged pool transaction is named by the proposal
/// its `proposedIn` points at (block and uncle). A proposal whose id named a
/// transaction the chain committed may stage another under the same id (RFC
/// 0020: all that share an id are proposed; READ-Q2 Q2-2): P3 compares the
/// pool transaction the proposal names, never the committed one.
fn link_pool_to_proposals(
    blocks: &mut [PipelineBlock],
    classified: &[ClassifiedPoolTx],
) -> Result<(), String> {
    let mut by_short_id: HashMap<String, &ClassifiedPoolTx> = HashMap::new();
    for tx in classified {
        if let Some(other) = by_short_id.insert(hex(tx.entry.short_id()), tx) {
            return Err(format!(
                "pool transactions {} and {} share proposal short id {}",
                hex(&other.entry.hash),
                hex(&tx.entry.hash),
                hex(tx.entry.short_id())
            ));
        }
    }
    for block in blocks.iter_mut() {
        for proposal in block.proposals.iter_mut() {
            proposal.pool_tx_hash = by_short_id
                .get(&proposal.short_id)
                .map(|tx| hex(&tx.entry.hash));
            if proposal.tx_hash.is_none() {
                proposal.tx_hash = proposal.pool_tx_hash.clone();
            }
        }
    }
    for tx in classified {
        let Some(proposed_in) = tx.proposed_in else {
            continue;
        };
        let tx_hash = hex(&tx.entry.hash);
        let short_id = hex(tx.entry.short_id());
        let named = blocks
            .iter()
            .find(|b| b.number == proposed_in.block)
            .and_then(|b| b.proposals.iter().find(|p| p.short_id == short_id))
            .is_some_and(|p| {
                p.uncle_index == proposed_in.uncle_index
                    && p.pool_tx_hash.as_deref() == Some(&tx_hash)
            });
        if !named {
            return Err(format!(
                "P3: pool tx {tx_hash} is staged by block {} (uncle {:?}), but that block's \
                 proposal {short_id} does not name it",
                proposed_in.block, proposed_in.uncle_index
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tx pool read (node RPC, cached 2 s per ckbadger tip) and the tip wait
// ---------------------------------------------------------------------------

/// What one bracketed read of the node's tx pool saw: `tx_pool_info`, the
/// verbose pool, `tx_pool_info` again.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PoolRead {
    /// The node's tip was ckbadger's sync tip before and after the verbose
    /// pool was read: the pool belongs to the chain the snapshot shows.
    AtTip(Vec<PoolEntry>),
    /// The node's tip is not ckbadger's sync tip (number or hash), or moved
    /// while the pool was read. The node's tip as the last `tx_pool_info` of
    /// the read reported it.
    Elsewhere { number: u64, hash: [u8; 32] },
}

impl PoolRead {
    /// This read, made against ckbadger's sync tip `asked` (read under a pin
    /// released before the node was asked), stated against `snapshot`, the
    /// sync tip under the view the snapshot is built in. The same tip: the
    /// read as it is. The store moved while the node answered: a pool read at
    /// `asked` is one at another tip than the snapshot's (`Elsewhere` at
    /// `asked`), a read elsewhere stays one, except where the store reached
    /// exactly the node's tip, of which no pool was read: `None`, neither a
    /// read at the snapshot's tip nor a mismatch (ask again).
    fn against(self, asked: &SyncTip, snapshot: &SyncTip) -> Result<Option<Self>, ApiRouteError> {
        if asked == snapshot {
            return Ok(Some(self));
        }
        match self {
            PoolRead::AtTip(_) => Ok(Some(PoolRead::Elsewhere {
                number: u64::try_from(asked.number).map_err(|_| {
                    ApiError::internal(format!("sync tip number {} is negative", asked.number))
                })?,
                hash: asked.hash,
            })),
            PoolRead::Elsewhere { number, hash }
                if i64::try_from(number) == Ok(snapshot.number) && hash == snapshot.hash =>
            {
                Ok(None)
            }
            elsewhere => Ok(Some(elsewhere)),
        }
    }
}

/// Only reads at a tip are cached, for the mempool endpoints' 2 s, under that
/// whole tip (number and hash): a hit is a pool read at exactly the tip the
/// snapshot's chain ends at, never one from another block or fork. A read
/// elsewhere is not cached — it is what the tip wait is waiting to change.
fn pool_read_cache_key(tip: &SyncTip) -> String {
    format!("pipeline:pool:{}:{}", tip.number, hex::encode(tip.hash))
}

fn pool_entries(raw: RawTxPool) -> Vec<PoolEntry> {
    let stage = |stage: RpcPoolStage| {
        move |(hash, meta): ([u8; 32], crate::pool::PoolEntryMeta)| PoolEntry {
            hash,
            rpc_stage: stage,
            size: meta.size,
            fee: meta.fee,
            cycles: meta.cycles,
            arrived_at_ms: meta.time_added_to_pool_ms,
        }
    };
    raw.pending
        .into_iter()
        .map(stage(RpcPoolStage::Pending))
        .chain(raw.proposed.into_iter().map(stage(RpcPoolStage::Proposed)))
        .collect()
}

async fn read_pool(
    source: &dyn PoolSource,
    mem_cache: &InMemoryCache,
    tip: &SyncTip,
) -> Result<PoolRead, ApiRouteError> {
    let key = pool_read_cache_key(tip);
    if let Some(entries) = mem_cache.get::<Vec<PoolEntry>>(&key) {
        return Ok(PoolRead::AtTip(entries));
    }
    let node = |e: String| ApiError::internal(format!("tx pool read failed: {e}"));
    let at_tip = |info: &TxPoolInfo| {
        i64::try_from(info.tip_number) == Ok(tip.number) && info.tip_hash == tip.hash
    };
    let elsewhere = |info: TxPoolInfo| PoolRead::Elsewhere {
        number: info.tip_number,
        hash: info.tip_hash,
    };

    let before = source.tx_pool_info().await.map_err(node)?;
    if !at_tip(&before) {
        return Ok(elsewhere(before));
    }
    let raw = source.raw_tx_pool_verbose().await.map_err(node)?;
    // A block landing during the read leaves the verbose pool belonging to
    // either tip: not a read at ckbadger's tip.
    let after = source.tx_pool_info().await.map_err(node)?;
    if !at_tip(&after) {
        return Ok(elsewhere(after));
    }
    let entries = pool_entries(raw);
    mem_cache.set(&key, &entries, CacheTtl::MEMPOOL_INFO);
    Ok(PoolRead::AtTip(entries))
}

/// Wait, at most [`PIPELINE_TIP_WAIT`], for ckbadger's sync tip and the
/// node's pool tip to agree, then hand back the view to build the snapshot
/// under and the pool read stated against it.
///
/// Each attempt reads the sync tip under a pin of its own and releases it
/// before the node is asked (round 2 after the gate, N3: no view is pinned
/// while the node answers), reads the pool against that tip, then pins the
/// view the snapshot would be built in and reads the sync tip again
/// ([`PoolRead::against`]). Tips that agree (number and hash) under that
/// view end the wait at once. Otherwise the view is dropped before sleeping,
/// because a pinned view blocks the catch-up the wait is for, and the next
/// attempt pins a new one. One loop covers every way the tips part: the node
/// ahead of the store (the indexer has not written the block yet), the store
/// ahead of the node (ckb updates its pool after attaching a block), the
/// same height on two forks (a reorg race), and the store moving while the
/// node answered. An attempt at the deadline that still disagrees is
/// returned as it is: the snapshot is then built under its view, as a
/// `poolTipMismatch`; one whose store reached exactly the node's tip during
/// the read (no pool was read at it: neither a read at the tip nor a
/// mismatch) is asked again at once, which only a new block in the store
/// during each read can repeat. The sleeps between attempts go through
/// `wait`: they are the request's deliberate wait, not its work.
async fn await_pool_at_sync_tip(
    store: &Arc<CkbadgerStore>,
    mem_cache: &InMemoryCache,
    source: &dyn PoolSource,
    wait: &RequestWait,
) -> Result<(PinnedTip, PoolRead), ApiRouteError> {
    let deadline = Instant::now() + PIPELINE_TIP_WAIT;
    loop {
        let asked = pin_sync_tip(store).await?.tip;
        let read = read_pool(source, mem_cache, &asked).await?;
        let pinned = pin_sync_tip(store).await?;
        let read = read.against(&asked, &pinned.tip)?;
        let now = Instant::now();
        match read {
            Some(read @ PoolRead::AtTip(_)) => return Ok((pinned, read)),
            Some(read) if now >= deadline => return Ok((pinned, read)),
            _ => {}
        }
        drop(pinned);
        if now < deadline {
            wait.sleep_until(deadline.min(now + PIPELINE_TIP_POLL))
                .await;
        }
    }
}

// ---------------------------------------------------------------------------
// Handler
// ---------------------------------------------------------------------------

async fn get_pipeline(
    State(state): State<Arc<AppState>>,
    // Optional so the handler still works in routers built without the
    // read-view middleware.
    read_view: Option<Extension<RequestReadView>>,
    wait: RequestWait,
) -> ApiResult<PipelineSnapshot> {
    // The tip wait must let catch-up run, so the request's own pin goes
    // before anything is read: each attempt pins its own view, and the
    // snapshot is built under the view of the attempt that ends the wait.
    if let Some(Extension(view)) = read_view {
        view.release();
    }
    let consensus = state.consensus().await?.clone();
    let ckb = state.ckb_store.clone().ok_or_else(|| {
        ApiError::internal(
            "/pipeline reads proposal zones and uncles from the node DB; \
             configure ckb_db_path so the API can open it",
        )
    })?;
    let source = HttpPoolSource::new(state.node_rpc.clone());
    let (pinned, pool_read) =
        await_pool_at_sync_tip(&state.store, &state.mem_cache, &source, &wait).await?;
    ok(build_snapshot(&state, &consensus, ckb, pinned, pool_read).await?)
}

/// Build the snapshot at `pinned`'s sync tip, every store and node-DB read
/// under its view, with the pool section from `pool_read`. The view is
/// released before the node is asked for the shown blocks' rewards (round 2
/// after the gate, N3): what each payment needs of the store and the node DB
/// is read first ([`read_pays`]), and the node's answers are checked against
/// it alone ([`resolve_pays`]: keyed by the target's hash, checked against
/// the paying block's), never against a later read.
async fn build_snapshot(
    state: &AppState,
    consensus: &ConsensusParams,
    ckb: Arc<CkbChainReader>,
    pinned: PinnedTip,
    pool_read: PoolRead,
) -> Result<PipelineSnapshot, ApiRouteError> {
    let window = consensus.tx_proposal_window;
    let (chain, pays_reads) = {
        let store = state.store.clone();
        let ckb = ckb.clone();
        let mem_cache = state.mem_cache.clone();
        let zones = state.proposal_zones.clone();
        let commitments = state.pipeline_commitments.clone();
        let pays_cache = state.pipeline_pays.clone();
        let tip = pinned.tip;
        tokio::task::spawn_blocking(move || {
            let caches = ChainCaches {
                mem_cache: &mem_cache,
                zones: &zones,
                commitments: &commitments,
            };
            let chain = load_chain(&store, &ckb, caches, window, tip)?;
            let pays_reads = chain
                .shown()
                .map(|block| read_pays(&store, &ckb, &pays_cache, window, &chain, block))
                .collect::<Result<Vec<_>, ApiRouteError>>()?;
            Ok::<_, ApiRouteError>((chain, pays_reads))
        })
        .await
        .map_err(|e| ApiError::internal(format!("pipeline chain load panicked: {e}")))??
    };
    // Every store and node-DB read of the snapshot is now done: the view goes
    // before the node is asked. The cycles dispatch below decides by the sync
    // status read under it.
    let PinnedTip {
        status: sync_status,
        _view: view,
        ..
    } = pinned;
    drop(view);

    let mut pays = HashMap::new();
    for (block, read) in chain.shown().zip(pays_reads) {
        pays.insert(block.number, resolve_pays(state, block, read).await?);
    }
    let mut blocks = build_chain(window, &chain, &pays).map_err(ApiError::internal)?;

    // Same contract as /blocks/{id}/fee-stats: a block whose cycles are not
    // known yet asks the indexer's cycles worker to compute them. Dispatch
    // decisions use the snapshot's own pinned sync status.
    if state.cycles_client.is_enabled() {
        for block in blocks.iter().filter(|b| b.cycles_pending) {
            if paused_by_deep_fork_at(&sync_status, block.number)
                .map_err(|error| ApiError::internal(error.to_string()))?
                .is_some()
            {
                continue;
            }
            let client = state.cycles_client.clone();
            let number = block.number;
            tokio::spawn(async move {
                if let Err(e) = client.enqueue_block(number).await {
                    tracing::debug!("Failed to enqueue block {number} cycles request: {e}");
                }
            });
        }
    }

    let tip = BlockRef {
        number: chain.tip,
        hash: hex(&chain.blocks[&chain.tip].hash),
    };
    let (status, pool_tip, pool, next) = match pool_read {
        PoolRead::Elsewhere { number, hash } => {
            let pool_tip = BlockRef {
                number: i64::try_from(number).map_err(|_| {
                    ApiError::internal(format!("tx_pool_info tip number {number} does not fit i64"))
                })?,
                hash: hex(&hash),
            };
            (SnapshotStatus::PoolTipMismatch, pool_tip, None, None)
        }
        PoolRead::AtTip(entries) => {
            let zone_at = |n: i64| {
                chain
                    .blocks
                    .get(&n)
                    .map(|b| b.body.zone.as_slice())
                    .ok_or_else(|| format!("block {n} with open proposals was not loaded"))
            };
            let classified =
                classify_pool(window, chain.tip, zone_at, entries).map_err(ApiError::internal)?;
            link_pool_to_proposals(&mut blocks, &classified).map_err(ApiError::internal)?;
            let pool = build_pool(&classified);
            let next = predict_next(consensus, &classified, pool.pending_total)
                .map_err(ApiError::internal)?;
            (SnapshotStatus::Ok, tip.clone(), Some(pool), Some(next))
        }
    };

    Ok(PipelineSnapshot {
        status,
        consensus: PipelineConsensus::from(consensus),
        tip,
        pool_tip,
        blocks,
        pool,
        next,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consensus::OrphanRateTarget;
    use crate::pool::fake::FakePoolSource;
    use crate::pool::PoolEntryMeta;

    fn mainnet_window() -> ProposalWindow {
        ProposalWindow::new(2, 10).unwrap()
    }

    #[test]
    fn proposal_state_follows_the_window_from_the_tip() {
        let w = mainnet_window();
        let tip = 100;
        // Proposed at the tip: the next block (tip + 1) is too early.
        assert_eq!(proposal_state(w, tip, 100, false), ProposalState::Early);
        // Proposed one block back: tip + 1 = P + closest, committable.
        assert_eq!(proposal_state(w, tip, 99, false), ProposalState::Waiting);
        // Window's last block is the next one.
        assert_eq!(proposal_state(w, tip, 91, false), ProposalState::Waiting);
        // Window ended at the tip without a commit.
        assert_eq!(proposal_state(w, tip, 90, false), ProposalState::Expired);
        assert_eq!(proposal_state(w, tip, 90, true), ProposalState::Committed);
        assert_eq!(proposal_state(w, tip, 100, true), ProposalState::Committed);
    }

    fn consensus(max_block_proposals_limit: u64) -> ConsensusParams {
        ConsensusParams {
            tx_proposal_window: mainnet_window(),
            proposer_reward_ratio: crate::consensus::ProposerRewardRatio::new(4, 10).unwrap(),
            orphan_rate_target: OrphanRateTarget::new(1, 40).unwrap(),
            max_block_bytes: 1_000,
            max_block_cycles: 1_000,
            max_block_proposals_limit,
            epoch_duration_target_secs: 14_400,
        }
    }

    fn entry(id: u8, stage: RpcPoolStage, size: u64, fee: u64, cycles: u64) -> PoolEntry {
        let mut hash = [0xFF; 32];
        hash[..10].copy_from_slice(&[id; 10]);
        PoolEntry {
            hash,
            rpc_stage: stage,
            size,
            fee,
            cycles,
            arrived_at_ms: u64::from(id),
        }
    }

    fn zone(ids: &[u8]) -> Vec<ZoneProposal> {
        ids.iter()
            .map(|id| ZoneProposal {
                short_id: vec![*id; 10],
                uncle: None,
            })
            .collect()
    }

    /// Zones of blocks 91..=100 (tip 100): id 1 at 95, id 2 at the tip, id 3
    /// at 91 and again at the tip.
    fn zones() -> HashMap<i64, Vec<ZoneProposal>> {
        (91..=100)
            .map(|n| {
                let ids: &[u8] = match n {
                    95 => &[1],
                    100 => &[2, 3],
                    91 => &[3],
                    _ => &[],
                };
                (n, zone(ids))
            })
            .collect()
    }

    fn classify(entries: Vec<PoolEntry>) -> Result<Vec<ClassifiedPoolTx>, String> {
        let zones = zones();
        classify_pool(
            mainnet_window(),
            100,
            |n| {
                zones
                    .get(&n)
                    .map(Vec::as_slice)
                    .ok_or_else(|| format!("no zone {n}"))
            },
            entries,
        )
    }

    /// READ-Q3 Q3-1's last line: block 0's zone is no open proposal (ckb
    /// counts none of the genesis block's, `proposing_heights`): at tip 5 a
    /// pool transaction only genesis "proposed" waits to be proposed.
    #[test]
    fn classify_pool_counts_no_proposal_of_the_genesis_block() {
        let zones: HashMap<i64, Vec<ZoneProposal>> = (0..=5)
            .map(|n| {
                let zone = if n == 0 {
                    vec![ZoneProposal {
                        short_id: vec![9; 10],
                        uncle: None,
                    }]
                } else {
                    Vec::new()
                };
                (n, zone)
            })
            .collect();
        let classified = classify_pool(
            mainnet_window(),
            5,
            |n| {
                zones
                    .get(&n)
                    .map(Vec::as_slice)
                    .ok_or_else(|| format!("no zone {n}"))
            },
            vec![entry(9, RpcPoolStage::Pending, 100, 1_000, 1)],
        )
        .unwrap();
        assert_eq!(classified[0].proposed_in, None);
        assert!(!classified[0].committable);
    }

    #[test]
    fn classify_pool_stages_from_zones() {
        let classified = classify(vec![
            entry(1, RpcPoolStage::Proposed, 100, 1_000, 1),
            entry(2, RpcPoolStage::Pending, 100, 1_000, 1),
            entry(3, RpcPoolStage::Proposed, 100, 1_000, 1),
            entry(4, RpcPoolStage::Pending, 100, 1_000, 1),
        ])
        .unwrap();
        let stage = |i: usize| {
            (
                classified[i].proposed_in.map(|p| p.block),
                classified[i].committable,
            )
        };
        assert_eq!(stage(0), (Some(95), true));
        // Proposed at the tip: staged, but too early for the next block.
        assert_eq!(stage(1), (Some(100), false));
        // Proposed at 91 (committable) and again at the tip (gap): the
        // committable proposal stages it, as the node's own split does.
        assert_eq!(stage(2), (Some(91), true));
        assert_eq!(stage(3), (None, false));
        assert_eq!(classified[0].fee_rate, 10_000);
    }

    #[test]
    fn classify_pool_checks_the_node_labels() {
        let p1 = classify(vec![entry(4, RpcPoolStage::Proposed, 100, 1, 1)]).unwrap_err();
        assert!(p1.starts_with("P1:"), "{p1}");
        // A non-mining node lists every pool tx as pending, committable ones included: the
        // chain stages it.
        let pending = classify(vec![entry(1, RpcPoolStage::Pending, 100, 1, 1)]).unwrap();
        assert_eq!(pending[0].proposed_in.map(|p| p.block), Some(95));
        assert!(pending[0].committable);
        // A gap tx the node calls pending is consistent.
        assert!(classify(vec![entry(2, RpcPoolStage::Pending, 100, 1, 1)]).is_ok());
    }

    #[test]
    fn predict_next_skips_what_does_not_fit_and_caps_proposals() {
        // feeRate (per KB): 1 -> 10_000, 2 -> 20_000, 3 -> 5_000, 4 -> 30_000.
        let classified = classify(vec![
            entry(1, RpcPoolStage::Proposed, 600, 6_000, 10),
            entry(3, RpcPoolStage::Proposed, 300, 1_500, 10),
            entry(2, RpcPoolStage::Pending, 100, 2_000, 10),
            entry(4, RpcPoolStage::Pending, 100, 3_000, 10),
        ])
        .unwrap();
        let next = predict_next(&consensus(1), &classified, 5).unwrap();
        // Only committable txs (1, 3); both fit 1_000 bytes.
        let hashes: Vec<String> = next.txs.iter().map(|t| t.hash.clone()).collect();
        assert_eq!(
            hashes,
            vec![
                hex(&classified[0].entry.hash),
                hex(&classified[1].entry.hash)
            ]
        );
        assert_eq!((next.bytes, next.cycles), (900, 20));
        assert_eq!(next.proposals, 1, "min(pending, max_block_proposals_limit)");

        let tight = ConsensusParams {
            max_block_bytes: 650,
            ..consensus(1500)
        };
        let next = predict_next(&tight, &classified, 5).unwrap();
        assert_eq!(next.txs.len(), 1);
        assert_eq!(next.bytes, 600);
        assert_eq!(next.proposals, 5);
    }

    #[test]
    fn predict_next_serves_at_most_a_card_of_txs() {
        let classified: Vec<ClassifiedPoolTx> = (0..300u32)
            .map(|i| {
                let mut hash = [0u8; 32];
                hash[..4].copy_from_slice(&i.to_be_bytes());
                ClassifiedPoolTx {
                    entry: PoolEntry {
                        hash,
                        rpc_stage: RpcPoolStage::Proposed,
                        size: 1 + u64::from(i % 3),
                        fee: 1,
                        cycles: 1,
                        arrived_at_ms: u64::from(i),
                    },
                    proposed_in: Some(ProposedIn {
                        block: 99,
                        uncle_index: None,
                    }),
                    committable: true,
                    fee_rate: 1,
                }
            })
            .collect();
        let next = predict_next(&consensus(1500), &classified, 0).unwrap();
        assert_eq!(next.txs.len(), PIPELINE_BLOCK_TXS);
        assert_eq!(next.omitted_txs, 300 - PIPELINE_BLOCK_TXS);
        assert_eq!(next.bytes, 600, "bytes cover every predicted tx");
        assert!(next.txs.windows(2).all(|w| w[0].size >= w[1].size));
    }

    fn shown_block(number: i64, proposals: Vec<PipelineProposal>) -> PipelineBlock {
        PipelineBlock {
            number,
            hash: hex(&[number as u8; 32]),
            parent_hash: hex(&[0; 32]),
            timestamp: "2023-11-14T22:13:20+00:00".to_string(),
            tx_count: 1,
            bytes: 300,
            cycles: Some(0),
            cycles_pending: false,
            proposals,
            uncles: vec![],
            txs: vec![],
            omitted_txs: 0,
            cellbase: PipelineCellbase {
                hash: hex(&[0xCB; 32]),
                size: 300,
                pays: None,
            },
        }
    }

    // -----------------------------------------------------------------------
    // C6: what a cellbase pays
    // -----------------------------------------------------------------------

    fn never_asked() -> Result<bool, String> {
        panic!("a cellbase with an output never needs the reward cell's occupied capacity")
    }

    #[test]
    fn a_cellbase_output_of_exactly_the_total_pays_it() {
        assert_eq!(
            cellbase_pays_reward(&[63_502], 63_502, never_asked),
            Ok(true)
        );
    }

    #[test]
    fn a_cellbase_output_other_than_the_total_is_an_error() {
        for capacity in [63_501, 63_503] {
            let error = cellbase_pays_reward(&[capacity], 63_502, never_asked).unwrap_err();
            assert!(error.contains(&capacity.to_string()), "{error}");
        }
    }

    #[test]
    fn an_empty_cellbase_pays_nothing_only_for_a_reward_too_small_for_its_cell() {
        assert_eq!(cellbase_pays_reward(&[], 60, || Ok(true)), Ok(false));
        let error = cellbase_pays_reward(&[], 63_502, || Ok(false)).unwrap_err();
        assert!(error.contains("no output"), "{error}");
        assert_eq!(
            cellbase_pays_reward(&[], 60, || Err("target not in the node DB".to_string())),
            Err("target not in the node DB".to_string())
        );
    }

    #[test]
    fn a_cellbase_has_at_most_one_output() {
        let error = cellbase_pays_reward(&[1, 63_501], 63_502, never_asked).unwrap_err();
        assert!(error.contains("2 outputs"), "{error}");
    }

    #[test]
    fn the_pays_cache_outlives_the_shown_window() {
        assert!(PIPELINE_PAYS_CACHE.get() >= 2 * PIPELINE_BLOCKS as usize);
        assert_eq!(PipelinePaysCache::new().0.capacity(), PIPELINE_PAYS_CACHE);
    }

    fn open_proposal(id: u8, uncle_index: Option<usize>) -> PipelineProposal {
        PipelineProposal {
            short_id: hex(&[id; 10]),
            uncle_index,
            state: ProposalState::Waiting,
            tx_hash: None,
            pool_tx_hash: None,
            commitments: Vec::new(),
        }
    }

    #[test]
    fn link_names_the_pool_tx_on_its_proposal() {
        let classified = classify(vec![entry(1, RpcPoolStage::Proposed, 100, 1, 1)]).unwrap();
        let mut blocks = vec![shown_block(95, vec![open_proposal(1, None)])];
        link_pool_to_proposals(&mut blocks, &classified).unwrap();
        assert_eq!(
            blocks[0].proposals[0].tx_hash,
            Some(hex(&classified[0].entry.hash))
        );
        assert_eq!(
            blocks[0].proposals[0].pool_tx_hash,
            Some(hex(&classified[0].entry.hash))
        );
    }

    /// READ-Q2 Q2-2: a proposal whose id named a committed transaction stages
    /// another under the same id: it names the pool's beside its commitment,
    /// links to the committed one, and P3 holds.
    #[test]
    fn link_names_the_pool_tx_beside_a_committed_twin() {
        let classified = classify(vec![entry(1, RpcPoolStage::Proposed, 100, 1, 1)]).unwrap();
        let mut committed = open_proposal(1, None);
        committed.state = ProposalState::Committed;
        let mut twin = [0x1Eu8; 32];
        twin[..10].copy_from_slice(&[1; 10]);
        committed.tx_hash = Some(hex(&twin));
        let mut blocks = vec![shown_block(95, vec![committed])];
        link_pool_to_proposals(&mut blocks, &classified).unwrap();
        assert_eq!(blocks[0].proposals[0].tx_hash, Some(hex(&twin)));
        assert_eq!(
            blocks[0].proposals[0].pool_tx_hash,
            Some(hex(&classified[0].entry.hash))
        );
    }

    #[test]
    fn link_fails_when_the_staging_proposal_does_not_match() {
        let classified = classify(vec![entry(1, RpcPoolStage::Proposed, 100, 1, 1)]).unwrap();
        // The served zone says the id came from an uncle; the pool tx's stage says
        // the block's own proposal (P3).
        let mut blocks = vec![shown_block(95, vec![open_proposal(1, Some(0))])];
        let err = link_pool_to_proposals(&mut blocks, &classified).unwrap_err();
        assert!(err.starts_with("P3:"), "{err}");
        // A staging block missing from the shown chain is the same violation.
        let err = link_pool_to_proposals(&mut [], &classified).unwrap_err();
        assert!(err.starts_with("P3:"), "{err}");
    }

    #[test]
    fn link_rejects_two_pool_txs_with_one_short_id() {
        let mut twin = entry(4, RpcPoolStage::Pending, 100, 1, 1);
        twin.hash[31] = 0x00;
        let classified = classify(vec![entry(4, RpcPoolStage::Pending, 100, 1, 1), twin]).unwrap();
        let err = link_pool_to_proposals(&mut [], &classified).unwrap_err();
        assert!(err.contains("share proposal short id"), "{err}");
    }

    #[test]
    fn proposal_state_uses_the_consensus_closest_edge() {
        // A chain whose closest edge is 3: proposals at tip and tip - 1 are early.
        let w = ProposalWindow::new(3, 10).unwrap();
        assert_eq!(proposal_state(w, 100, 100, false), ProposalState::Early);
        assert_eq!(proposal_state(w, 100, 99, false), ProposalState::Early);
        assert_eq!(proposal_state(w, 100, 98, false), ProposalState::Waiting);
    }

    // -----------------------------------------------------------------------
    // Waiting for ckbadger's sync tip and the node's pool tip to agree
    // -----------------------------------------------------------------------

    /// A store whose sync tip is `(number, hash)`.
    fn store_at(number: i64, hash: [u8; 32]) -> (tempfile::TempDir, Arc<CkbadgerStore>) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        move_sync_tip(&store, number, hash);
        (dir, store)
    }

    fn move_sync_tip(store: &CkbadgerStore, number: i64, hash: [u8; 32]) {
        store
            .update_sync_status(|s| {
                s.tip_block_number = number;
                s.tip_block_hash = hash.to_vec();
            })
            .unwrap();
    }

    fn node_at(number: u64, hash: [u8; 32]) -> TxPoolInfo {
        TxPoolInfo {
            tip_hash: hash,
            tip_number: number,
            last_txs_updated_at: 1,
        }
    }

    fn one_pending_tx() -> RawTxPool {
        RawTxPool {
            pending: vec![(
                [0x0C; 32],
                PoolEntryMeta {
                    fee: 1_000,
                    size: 500,
                    cycles: 10,
                    ancestors_count: 0,
                    time_added_to_pool_ms: 1,
                },
            )],
            proposed: vec![],
        }
    }

    fn calls(source: &FakePoolSource, method: &str) -> usize {
        source.calls().iter().filter(|call| *call == method).count()
    }

    #[tokio::test(start_paused = true)]
    async fn tip_wait_gives_up_at_its_deadline() {
        let (_dir, store) = store_at(13, [0x13; 32]);
        let source = FakePoolSource::new();
        source.set_info(node_at(12, [0x12; 32]));

        let wait = RequestWait::default();
        let started = Instant::now();
        let (pinned, read) = await_pool_at_sync_tip(&store, &InMemoryCache::new(), &source, &wait)
            .await
            .unwrap();
        let waited = started.elapsed();

        assert!(waited >= PIPELINE_TIP_WAIT, "gave up after {waited:?}");
        assert_eq!(
            wait.waited(),
            waited,
            "every moment between the attempts is the request's deliberate wait"
        );
        assert!(
            waited < PIPELINE_TIP_WAIT + PIPELINE_TIP_POLL,
            "overran its deadline: {waited:?}"
        );
        assert_eq!(
            pinned.tip,
            SyncTip {
                number: 13,
                hash: [0x13; 32]
            }
        );
        assert_eq!(
            read,
            PoolRead::Elsewhere {
                number: 12,
                hash: [0x12; 32]
            }
        );
        // One read at once, one per poll, the last one at the deadline.
        let reads = (PIPELINE_TIP_WAIT.as_millis() / PIPELINE_TIP_POLL.as_millis()) as usize + 1;
        assert_eq!(calls(&source, "tx_pool_info"), reads);
        assert_eq!(
            calls(&source, "get_raw_tx_pool"),
            0,
            "a pool at another tip is never read"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn tip_wait_serves_once_a_lagging_pool_reaches_the_sync_tip() {
        let (_dir, store) = store_at(13, [0x13; 32]);
        let source = Arc::new(FakePoolSource::new());
        // ckb attached block 13 and ckbadger indexed it, but the node has not
        // updated its pool for it yet.
        source.set_info(node_at(12, [0x12; 32]));
        source.set_raw_pool(one_pending_tx());
        let node = source.clone();
        tokio::spawn(async move {
            tokio::time::sleep(PIPELINE_TIP_POLL * 3 + PIPELINE_TIP_POLL / 2).await;
            node.set_info(node_at(13, [0x13; 32]));
        });

        let wait = RequestWait::default();
        let started = Instant::now();
        let (pinned, read) = await_pool_at_sync_tip(&store, &InMemoryCache::new(), &*source, &wait)
            .await
            .unwrap();

        assert_eq!(
            started.elapsed(),
            PIPELINE_TIP_POLL * 4,
            "served at the first poll after the pool caught up"
        );
        assert_eq!(wait.waited(), PIPELINE_TIP_POLL * 4);
        assert_eq!(pinned.tip.number, 13);
        let PoolRead::AtTip(entries) = read else {
            panic!("expected the pool at the sync tip, got {read:?}");
        };
        assert_eq!(entries.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn tip_wait_follows_the_store_through_a_reorg_at_equal_height() {
        // ckbadger indexed block 13 A while the node switched to 13 B: the
        // same height on two forks.
        let (_dir, store) = store_at(13, [0xA0; 32]);
        let source = FakePoolSource::new();
        source.set_info(node_at(13, [0xB0; 32]));
        source.set_raw_pool(one_pending_tx());
        let indexer = store.clone();
        tokio::spawn(async move {
            tokio::time::sleep(PIPELINE_TIP_POLL + PIPELINE_TIP_POLL / 2).await;
            // The indexer rolls A back and indexes B.
            move_sync_tip(&indexer, 13, [0xB0; 32]);
        });

        let wait = RequestWait::default();
        let started = Instant::now();
        let (pinned, read) = await_pool_at_sync_tip(&store, &InMemoryCache::new(), &source, &wait)
            .await
            .unwrap();

        assert_eq!(started.elapsed(), PIPELINE_TIP_POLL * 2);
        assert_eq!(wait.waited(), PIPELINE_TIP_POLL * 2);
        assert_eq!(
            pinned.tip,
            SyncTip {
                number: 13,
                hash: [0xB0; 32]
            },
            "the snapshot is built at the tip both sides agree on"
        );
        assert!(matches!(read, PoolRead::AtTip(_)), "{read:?}");
    }

    /// Round 2 after the gate, N3: a pool read made against one sync tip and
    /// stated against the tip of the view the snapshot is built in. The same
    /// tip: as read. The store moved while the node answered: a read at the
    /// asked tip is a mismatch at it, a read elsewhere stays one, and a read
    /// elsewhere whose tip the store reached is neither (asked again).
    #[test]
    fn a_pool_read_is_stated_against_the_snapshots_tip() {
        let at = |number: i64, byte: u8| SyncTip {
            number,
            hash: [byte; 32],
        };
        let (asked, moved) = (at(13, 0x13), at(14, 0x14));
        let read_at_tip = || PoolRead::AtTip(vec![]);
        let elsewhere = |number: u64, byte: u8| PoolRead::Elsewhere {
            number,
            hash: [byte; 32],
        };
        assert_eq!(
            read_at_tip().against(&asked, &asked).unwrap(),
            Some(read_at_tip())
        );
        assert_eq!(
            elsewhere(14, 0x14).against(&asked, &asked).unwrap(),
            Some(elsewhere(14, 0x14))
        );
        assert_eq!(
            read_at_tip().against(&asked, &moved).unwrap(),
            Some(elsewhere(13, 0x13)),
            "the pool was read at 13, the snapshot is at 14"
        );
        assert_eq!(
            elsewhere(12, 0x12).against(&asked, &moved).unwrap(),
            Some(elsewhere(12, 0x12))
        );
        assert_eq!(
            elsewhere(14, 0x14).against(&asked, &moved).unwrap(),
            None,
            "the store reached the node's tip while it answered: no pool was read at it"
        );
        assert_eq!(
            elsewhere(14, 0x15).against(&asked, &moved).unwrap(),
            Some(elsewhere(14, 0x15)),
            "the same height on another fork is a mismatch"
        );
    }

    /// A node answering while the indexer writes the next block: the store
    /// moves to `then` during the first verbose pool read, and the node's
    /// tip with it when `node_follows`.
    struct StoreMovesDuringTheRead {
        node: FakePoolSource,
        store: Arc<CkbadgerStore>,
        then: (i64, [u8; 32]),
        node_follows: bool,
        moved: std::sync::atomic::AtomicBool,
    }

    #[async_trait::async_trait]
    impl PoolSource for StoreMovesDuringTheRead {
        async fn tx_pool_info(&self) -> Result<TxPoolInfo, String> {
            self.node.tx_pool_info().await
        }

        async fn raw_tx_pool_verbose(&self) -> Result<RawTxPool, String> {
            if !self.moved.swap(true, std::sync::atomic::Ordering::SeqCst) {
                move_sync_tip(&self.store, self.then.0, self.then.1);
                if self.node_follows {
                    self.node
                        .set_info(node_at(u64::try_from(self.then.0).unwrap(), self.then.1));
                }
            }
            self.node.raw_tx_pool_verbose().await
        }

        async fn get_transaction(
            &self,
            tx_hash: &[u8; 32],
        ) -> Result<Option<crate::pool::PoolTxLookup>, String> {
            self.node.get_transaction(tx_hash).await
        }

        async fn get_header(
            &self,
            block_hash: &[u8; 32],
        ) -> Result<Option<crate::pool::NodeHeader>, String> {
            self.node.get_header(block_hash).await
        }

        async fn get_header_by_number(
            &self,
            number: u64,
        ) -> Result<Option<crate::pool::NodeHeader>, String> {
            self.node.get_header_by_number(number).await
        }
    }

    fn moving_source(store: &Arc<CkbadgerStore>, node_follows: bool) -> StoreMovesDuringTheRead {
        let node = FakePoolSource::new();
        node.set_info(node_at(13, [0x13; 32]));
        node.set_raw_pool(one_pending_tx());
        StoreMovesDuringTheRead {
            node,
            store: store.clone(),
            then: (14, [0x14; 32]),
            node_follows,
            moved: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// The store and the node at 13; while the node answers the verbose pool,
    /// both move to 14. The first attempt's read is neither at the snapshot's
    /// tip (14) nor a mismatch with it (the node is at 14 too, its pool not
    /// read): the next attempt serves the pool at 14, one poll later.
    #[tokio::test(start_paused = true)]
    async fn tip_wait_asks_again_when_the_store_reaches_the_nodes_tip_during_the_read() {
        let (_dir, store) = store_at(13, [0x13; 32]);
        let source = moving_source(&store, true);
        let wait = RequestWait::default();
        let started = Instant::now();
        let (pinned, read) = await_pool_at_sync_tip(&store, &InMemoryCache::new(), &source, &wait)
            .await
            .unwrap();
        assert_eq!(started.elapsed(), PIPELINE_TIP_POLL);
        assert_eq!(
            pinned.tip,
            SyncTip {
                number: 14,
                hash: [0x14; 32]
            }
        );
        assert!(
            matches!(read, PoolRead::AtTip(ref e) if e.len() == 1),
            "{read:?}"
        );
    }

    /// The store moves to 14 while the node, still at 13, answers its pool:
    /// that read is at 13, not at the snapshot's tip, so the request waits as
    /// for any store ahead of the node, and at the deadline serves the
    /// snapshot at 14 with the node's pool tip 13 (`poolTipMismatch`), never
    /// the pool read at 13 as 14's.
    #[tokio::test(start_paused = true)]
    async fn tip_wait_never_serves_a_pool_read_the_store_moved_past_as_at_its_tip() {
        let (_dir, store) = store_at(13, [0x13; 32]);
        let source = moving_source(&store, false);
        let wait = RequestWait::default();
        let (pinned, read) = await_pool_at_sync_tip(&store, &InMemoryCache::new(), &source, &wait)
            .await
            .unwrap();
        assert_eq!(pinned.tip.number, 14);
        assert_eq!(
            read,
            PoolRead::Elsewhere {
                number: 13,
                hash: [0x13; 32]
            }
        );
    }

    #[tokio::test]
    async fn pool_read_elsewhere_is_never_cached() {
        let source = FakePoolSource::new();
        let cache = InMemoryCache::new();
        let tip = SyncTip {
            number: 13,
            hash: [0x13; 32],
        };
        source.set_info(node_at(12, [0x12; 32]));
        let lagging = read_pool(&source, &cache, &tip).await.unwrap();
        assert!(matches!(lagging, PoolRead::Elsewhere { .. }), "{lagging:?}");

        // The node's pool catches up a moment later: the next read sees it, not
        // a cached mismatch.
        source.set_info(node_at(13, [0x13; 32]));
        source.set_raw_pool(one_pending_tx());
        let caught_up = read_pool(&source, &cache, &tip).await.unwrap();
        assert!(matches!(caught_up, PoolRead::AtTip(_)), "{caught_up:?}");
    }

    #[tokio::test]
    async fn pool_read_cache_serves_only_the_tip_it_was_read_at() {
        let source = FakePoolSource::new();
        let cache = InMemoryCache::new();
        let a = SyncTip {
            number: 13,
            hash: [0xA0; 32],
        };
        source.set_info(node_at(13, [0xA0; 32]));
        source.set_raw_pool(one_pending_tx());
        let at_a = read_pool(&source, &cache, &a).await.unwrap();
        assert!(
            matches!(at_a, PoolRead::AtTip(ref e) if e.len() == 1),
            "{at_a:?}"
        );

        // Read again at the same tip: the cached read, the node is not asked.
        source.clear_calls();
        assert_eq!(read_pool(&source, &cache, &a).await.unwrap(), at_a);
        assert!(source.calls().is_empty(), "{:?}", source.calls());

        // Another tip never gets that read: the key is the whole tip, number
        // and hash.
        source.set_raw_pool(RawTxPool::default());
        for other in [
            SyncTip {
                number: 13,
                hash: [0xB0; 32],
            },
            SyncTip {
                number: 14,
                hash: [0xA0; 32],
            },
        ] {
            let number = u64::try_from(other.number).unwrap();
            source.set_info(node_at(number, other.hash));
            assert_eq!(
                read_pool(&source, &cache, &other).await.unwrap(),
                PoolRead::AtTip(vec![]),
                "{other:?}"
            );
        }
    }
}
