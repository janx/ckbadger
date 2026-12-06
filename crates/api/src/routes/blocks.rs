#![allow(clippy::type_complexity)]

use axum::{
    extract::{Path, Query, State},
    routing::get,
    Extension, Router,
};
use ckb_store_reader::CkbChainReader;
use ckb_types::{prelude::*, utilities::compact_to_difficulty};
use ckbadger_common::hardforks_for_network;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

use crate::cache::{CacheBackend, CacheKeys, CacheTtl};
use crate::consensus::{ProposalWindow, ProposerRewardRatio};
use crate::cycles::cycles_replay_paused_by_deep_fork;
use crate::response::{
    default_limit, ok, ApiError, ApiResult, ApiRouteError, CursorPaginatedResponse,
};
use crate::routes::hardforks::HardforkResourceResponse;
use crate::routes::proposal_window::{
    canonical_zone, cellbase_reward_target, paid_commitment, resolve_block_proposals,
    zone_from_rows, ProposalCommitment, ProposalZoneCache,
};
use crate::routes::transactions::tx_serialized_size_in_block;
use crate::utils::exact_fee::{mean_rate, FeeRate};
use crate::utils::miner::{CellbaseMiner, MinerNaming};
use crate::utils::{parse_block_number, parse_hash32, parse_optional_block_cursor_start};
use crate::{AppState, RequestReadView};

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/blocks", get(list_blocks))
        .route("/blocks/{id}", get(get_block))
        .route("/blocks/by-day/{date}", get(get_blocks_by_day))
        .route("/blocks/{id}/fee-stats", get(get_block_fee_stats))
        .route("/blocks/{id}/proposals", get(get_block_proposals))
        .route("/blocks/{id}/proposal-fees", get(get_block_proposal_fees))
        .route("/blocks/{id}/uncles/{index}", get(get_block_uncle))
}

#[derive(Debug, Deserialize)]
pub struct ListParams {
    #[serde(default = "default_limit")]
    limit: i64,
    /// Exclusive upper-bound block number
    /// (see [`parse_optional_block_cursor_start`]). A string, not an `i64`, so
    /// that every rejection comes from the one parser and answers in this
    /// API's error envelope instead of axum's raw deserialization message.
    cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardforkActivationResponse {
    pub id: String,
    pub name: String,
    pub short_name: String,
    pub activation_epoch: i64,
    pub activation_date: String,
    pub resources: Vec<HardforkResourceResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockResponse {
    pub number: i64,
    pub hash: String,
    pub parent_hash: String,
    pub timestamp: String,
    pub transactions_count: i32,
    pub proposals_count: i32,
    pub uncles_count: i32,
    pub epoch: String,
    pub epoch_number: i64,
    pub epoch_index: i32,
    pub epoch_length: i32,
    pub difficulty: String,
    pub nonce: String,
    pub transactions_root: String,
    pub miner_address: Option<String>,
    /// The cellbase witness `message`, raw bytes as `0x`-hex (NUL padding and
    /// non-UTF-8 bytes included); `minerMessageText` is its printable form.
    pub miner_message: Option<String>,
    /// The miner's pool, as `pools.toml` names its lock or raw message; `null`
    /// when no entry does (never a guess) and for genesis (R-12).
    pub miner_pool: Option<String>,
    pub mining_reward: Option<String>,
    pub mining_reward_tx_hash: Option<String>,
    pub hardfork_activation: Option<HardforkActivationResponse>,
    pub compact_target: String,
    pub version: i32,
    #[serde(flatten)]
    pub metrics: BlockMetricsResponse,
    pub reward_breakdown: Option<RewardBreakdownResponse>,
    pub reward_paid_at_block: Option<i64>,
    pub reward_finalizes_at: Option<i64>,
    /// The block whose reward THIS block's cellbase pays, `number` minus the
    /// finalization delay ([`cellbase_reward_target`]); `null` for blocks whose
    /// target would be genesis or earlier — their cellbase pays nothing (BA-12).
    pub cellbase_pays: Option<BlockRefResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RewardBreakdownResponse {
    pub primary: String,
    pub secondary: String,
    pub committed: String,
    pub proposal: String,
    /// The block's WHOLE secondary issuance `s_i` (the node's
    /// `issuance.secondary`), of which `secondary` is the miner's share
    /// `floor(s_i * U_(i-1) / C_(i-1))`; the rest goes to DAO depositors or
    /// is burnt (BA-13).
    pub secondary_issuance: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BlockCyclesStatus {
    Complete,
    Pending,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockMetricsResponse {
    pub max_block_bytes: u64,
    pub max_block_cycles: String,
    pub miner_message_text: Option<String>,
    /// The block's molecule-serialized size in bytes (`block.data()` as the
    /// node stores it) — the "Block bytes" of the block page (BA-19).
    pub size: usize,
    /// The size consensus limits (`max_block_bytes`): ckb's own
    /// `serialized_size_without_uncle_proposals`, the bytes
    /// `BlockBytesVerifier` compares with the limit — `size` less every
    /// uncle's proposal ids. Equal to `size` for a block whose uncles propose
    /// nothing. Genesis is not limited by it (`GenesisVerifier`).
    pub size_without_uncle_proposals: usize,
    pub user_transactions_size: usize,
    pub overhead_size: usize,
    pub total_fees: String,
    pub cycles: Option<String>,
    pub cycles_status: BlockCyclesStatus,
    pub transaction_sizes: Vec<usize>,
    pub confirmations: i64,
    pub parent_timestamp: Option<String>,
    pub raw_header: RawBlockHeaderResponse,
    pub uncles: Vec<UncleBlockResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawBlockHeaderResponse {
    pub epoch: String,
    pub dao: String,
    pub proposals_hash: String,
    pub extra_hash: String,
}

/// `/blocks/{id}/uncles/{index}`: an uncle's full header exactly as the
/// including canonical block embeds it. Uncles are never canonical, so they
/// have no `/blocks/{hash}` page; this is their only detail view.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UncleDetailResponse {
    pub number: i64,
    pub hash: String,
    pub parent_hash: String,
    /// RFC 3339 of the header's timestamp, with a four-digit year; `null`
    /// when that value is no such date (`header_date`). Consensus does not
    /// check an uncle's timestamp: a miner can embed one with any u64 (R6,
    /// lane J).
    pub timestamp: Option<String>,
    /// The header's timestamp exactly: milliseconds, a decimal string.
    pub timestamp_ms: String,
    /// `index/length`, the uncle's position in its epoch; `null` when the
    /// header's fraction is no position (its index not below its length, or
    /// a length of 0). Consensus checks an uncle's epoch number, not its
    /// index or length, which `epochIndex` / `epochLength` state as held
    /// (round 3 of lane "rvom harvest, no re-sync", item 3).
    pub epoch: Option<String>,
    pub epoch_number: i64,
    pub epoch_index: i32,
    pub epoch_length: i32,
    /// The header's packed `epoch` field as hex (`EpochNumberWithFraction`,
    /// the value `epochNumber` / `epochIndex` / `epochLength` decode), as the
    /// canonical block's `rawHeader.epoch` serves it (BA-41).
    pub raw_epoch: String,
    pub compact_target: String,
    pub difficulty: String,
    pub nonce: String,
    /// The header's version as the u32 it is; consensus does not check an
    /// uncle's version (R6, lane J).
    pub version: u32,
    pub transactions_root: String,
    pub proposals_hash: String,
    pub extra_hash: String,
    pub dao: DaoHeaderResponse,
    pub proposal_ids: Vec<String>,
    pub included_by: UncleInclusionResponse,
    pub canonical_at_height: BlockRefResponse,
    /// The canonical block number that shares this uncle's parent — its
    /// sibling, the block it lost to — or `null` when the canonical block at
    /// its height is built on another parent (BA-43).
    pub same_parent_as: Option<i64>,
    /// Header timestamp of this uncle minus its sibling's, in ms (negative
    /// when the uncle is older); `null` when `sameParentAs` is null or the
    /// uncle's timestamp is not a date (`timestamp` null). Within the dates
    /// the formatter expresses the difference is an exact JSON number.
    pub ms_after_sibling: Option<i64>,
}

/// A header DAO field: its raw bytes and their four u64 words, as exact
/// decimal strings (each can exceed 2^53).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaoHeaderResponse {
    pub raw: String,
    pub c: String,
    pub ar: String,
    pub s: String,
    pub u: String,
    /// Whether `ar` is an accumulated rate: false for 0, which no rate is
    /// (a rate starts at 1 and the DAO formulas divide by it). Consensus does
    /// not check an uncle's DAO field (round 3 of lane "rvom harvest, no
    /// re-sync", item 3).
    pub ar_is_rate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UncleInclusionResponse {
    pub number: i64,
    pub hash: String,
    /// The uncle's position in the including block's uncle list.
    pub index: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockRefResponse {
    pub number: i64,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UncleBlockResponse {
    pub number: u64,
    pub hash: String,
    pub parent_hash: String,
    /// RFC 3339 of the header's timestamp; `null` when it is not a date the
    /// formatter can express (an uncle's timestamp is any u64; R6, lane J).
    pub timestamp: Option<String>,
    /// The header's timestamp exactly: milliseconds, a decimal string.
    pub timestamp_ms: String,
    pub proposal_ids: Vec<String>,
}

async fn list_blocks(
    State(state): State<Arc<AppState>>,
    Query(params): Query<ListParams>,
) -> ApiResult<CursorPaginatedResponse<BlockResponse>> {
    let limit = params.limit.clamp(1, 100);

    // `list_blocks_desc` scans backwards from `from_block` inclusive while the
    // cursor is the exclusive upper bound, so the scan starts one block below
    // it. The parser owns that subtraction because it is the check that keeps
    // the result at or above genesis — `encode_block_num` asserts it.
    let from_block = parse_optional_block_cursor_start(params.cursor.as_deref(), "block cursor")?;

    let cache_key = format!("{}:{}", CacheKeys::LATEST_BLOCKS, limit);
    let is_first_page = from_block.is_none();
    if is_first_page {
        if let Some(cached) = state
            .cache
            .get::<CursorPaginatedResponse<BlockResponse>>(&cache_key)
            .await
        {
            return ok(cached);
        }
    }

    // Asked before the first store read: the consensus parameters' first load
    // asks the node with no view pinned (`crate::ask_node`), and the view
    // pinned after it is the one every store read below shares. The outcome
    // is kept for the rows, which use it ([`read_blocks`]): a list with no
    // row answers without them, as before.
    let consensus = state.consensus().await.cloned();
    let sync = state
        .store
        .get_sync_status()
        .map_err(|e| ApiError::internal(format!("sync status unavailable: {}", e)))?;
    let total = sync.tip_block_number + 1;

    let fetch_limit = (limit + 1) as usize;
    let network = state.ckb_network.clone();

    let store = state.store.clone();
    let stats_store = state.store.clone();
    let hardfork_activation_by_block = tokio::task::spawn_blocking({
        let stats_store = stats_store.clone();
        move || resolve_hardfork_activation_blocks(&network, &stats_store)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?;

    let rows = tokio::task::spawn_blocking(move || store.list_blocks_desc(from_block, fetch_limit))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let has_more = rows.len() as i64 > limit;
    let rows: Vec<_> = rows.into_iter().take(limit as usize).collect();

    let next_cursor = if has_more {
        rows.last().map(|(num, _)| num.to_string())
    } else {
        None
    };

    // Every row's store and node-DB reads under the request's one view, then
    // each row's reward from the node (no view pinned while it answers).
    let rows = rows
        .into_iter()
        .map(|(block_num, header)| {
            let activation = hardfork_activation_by_block.get(&block_num).cloned();
            (block_num, header, activation)
        })
        .collect();
    let mut blocks = Vec::new();
    for reads in read_blocks(&state, consensus, rows).await? {
        blocks.push(answer_block(&state, reads).await?);
    }

    let response = CursorPaginatedResponse::new(blocks, total, limit, next_cursor);

    if is_first_page {
        state
            .cache
            .set(&cache_key, &response, CacheTtl::LATEST_BLOCKS)
            .await;
    }

    ok(response)
}

fn resolve_hardfork_activation_blocks(
    network: &str,
    stats_store: &ckbadger_store::CkbadgerStore,
) -> anyhow::Result<HashMap<i64, HardforkActivationResponse>> {
    let Some(specs) = hardforks_for_network(network) else {
        return Ok(HashMap::new());
    };

    let mut activations = HashMap::new();
    for spec in specs {
        let activation_block = stats_store
            .get_epoch_stats(spec.activation_epoch)?
            .map(|stats| stats.start_block);
        if let Some(activation_block) = activation_block {
            activations.insert(
                activation_block,
                HardforkActivationResponse {
                    id: spec.id.to_string(),
                    name: spec.name.to_string(),
                    short_name: spec.short_name.to_string(),
                    activation_epoch: spec.activation_epoch,
                    activation_date: spec.activation_date.to_string(),
                    resources: spec
                        .resources
                        .iter()
                        .map(|resource| HardforkResourceResponse {
                            label: resource.label.to_string(),
                            url: resource.url.to_string(),
                        })
                        .collect(),
                },
            );
        }
    }

    Ok(activations)
}

struct BlockExtra {
    miner: Option<CellbaseMiner>,
    mining_reward: Option<String>,
    mining_reward_tx_hash: Option<String>,
    hardfork_activation: Option<HardforkActivationResponse>,
    metrics: BlockMetricsResponse,
    reward_breakdown: Option<RewardBreakdownResponse>,
    reward_paid_at_block: Option<i64>,
    reward_finalizes_at: Option<i64>,
    cellbase_pays: Option<BlockRefResponse>,
}

// ── Header field formatting ─────────────────────────────────────────────
// One path for every header the API serves: a canonical block, the uncle
// summaries its detail embeds, and an uncle's own detail.

fn format_hash(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(bytes))
}

/// RFC 3339 of a header's millisecond timestamp, when it is a date in the form
/// the answer promises — the one header date formatter. RFC 3339 has a
/// four-digit year (0000 to 9999); chrono writes the years beyond with a sign
/// and five or six digits, which no RFC 3339 reader takes (round 3 of lane
/// "rvom harvest, no re-sync", item 2), so a time outside those years is no
/// date here, like one past chrono's own range.
fn header_date(ms: i64) -> Option<String> {
    use chrono::Datelike;
    chrono::DateTime::from_timestamp_millis(ms)
        .filter(|date| (0..=9999).contains(&date.year()))
        .map(|date| date.to_rfc3339())
}

/// RFC 3339 of a canonical header's millisecond timestamp. Consensus bounds a
/// main-chain block's timestamp, so one that is no date is an error.
fn format_header_timestamp(ms: i64, context: &str) -> Result<String, ApiRouteError> {
    header_date(ms)
        .ok_or_else(|| ApiError::internal(format!("{context}: invalid timestamp {ms} ms")))
}

/// `compactTarget` (hex) and the PoW difficulty it encodes — the single
/// source of a header's difficulty.
fn format_pow(compact_target: u32) -> (String, String) {
    (
        format!("{compact_target:#x}"),
        compact_to_difficulty(compact_target).to_string(),
    )
}

fn format_nonce(nonce: u128) -> String {
    format!("{nonce:#x}")
}

fn format_epoch_display(index: impl std::fmt::Display, length: impl std::fmt::Display) -> String {
    format!("{index}/{length}")
}

fn header_version(version: u32, context: &str) -> Result<i32, ApiRouteError> {
    i32::try_from(version)
        .map_err(|_| ApiError::internal(format!("{context}: version {version} exceeds i32")))
}

fn raw_header_response(header: &ckb_types::core::HeaderView) -> RawBlockHeaderResponse {
    RawBlockHeaderResponse {
        epoch: format!("{:#x}", header.epoch().full_value()),
        dao: format_hash(header.dao().as_slice()),
        proposals_hash: format_hash(header.proposals_hash().as_slice()),
        extra_hash: format_hash(header.extra_hash().as_slice()),
    }
}

/// The summary of an uncle embedded in a block, as block detail lists it.
/// Its timestamp is stated exactly, and as a date when it is one (R6, lane J).
fn uncle_summary(uncle: &ckb_types::core::UncleBlockView) -> UncleBlockResponse {
    let ms = uncle.header().timestamp();
    UncleBlockResponse {
        number: uncle.number(),
        hash: format_hash(uncle.hash().as_slice()),
        parent_hash: format_hash(uncle.header().parent_hash().as_slice()),
        timestamp: i64::try_from(ms).ok().and_then(header_date),
        timestamp_ms: ms.to_string(),
        proposal_ids: uncle
            .data()
            .proposals()
            .into_iter()
            .map(|id| format_hash(id.as_slice()))
            .collect(),
    }
}

fn cached_header_to_block_response(
    block_num: i64,
    header: ckbadger_store::CachedBlockHeader,
    header_info: Option<ckb_store_reader::BlockHeaderInfo>,
    extra: BlockExtra,
) -> Result<BlockResponse, ApiRouteError> {
    let info = header_info.ok_or_else(|| {
        ApiError::internal(format!(
            "block {block_num} header evidence missing from node DB; configure ckb_db_path"
        ))
    })?;
    // The store keeps no parent hash; the node's header of this block (found
    // by the stored hash) names it.
    let parent_hash = format_hash(&info.parent_hash);
    let context = format!("cached block {block_num} (0x{})", hex::encode(&header.hash));
    let nonce = format_nonce(info.nonce);
    let transactions_root = format_hash(&info.transactions_root);
    let version = header_version(info.version, &context)?;
    // Difficulty is derived from the header's stored compact_target — the
    // single source of truth for per-block PoW difficulty.
    let (compact_target, difficulty) = format_pow(header.compact_target);
    let timestamp = format_header_timestamp(header.timestamp, &context)?;

    Ok(BlockResponse {
        number: block_num,
        hash: format!("0x{}", hex::encode(&header.hash)),
        parent_hash,
        timestamp,
        transactions_count: header.transactions_count,
        proposals_count: header.proposals_count,
        uncles_count: header.uncles_count,
        epoch: format_epoch_display(header.epoch_index, header.epoch_length),
        epoch_number: header.epoch_number,
        epoch_index: header.epoch_index,
        epoch_length: header.epoch_length,
        difficulty,
        nonce,
        transactions_root,
        miner_address: extra.miner.as_ref().map(|miner| miner.address.clone()),
        miner_message: extra
            .miner
            .as_ref()
            .map(|miner| format!("0x{}", hex::encode(&miner.message))),
        miner_pool: extra.miner.and_then(|miner| miner.pool),
        mining_reward: extra.mining_reward,
        mining_reward_tx_hash: extra.mining_reward_tx_hash,
        hardfork_activation: extra.hardfork_activation,
        compact_target,
        version,
        metrics: extra.metrics,
        reward_breakdown: extra.reward_breakdown,
        reward_paid_at_block: extra.reward_paid_at_block,
        reward_finalizes_at: extra.reward_finalizes_at,
        cellbase_pays: extra.cellbase_pays,
    })
}

/// What block `number`'s cellbase pays: the canonical block
/// [`cellbase_reward_target`] names, read from this store. `None` exactly when
/// the target would be genesis or earlier. A target the store has no
/// canonical header for is an error naming both blocks (it is below an
/// indexed block, so it must be indexed).
pub(crate) fn cellbase_pays(
    store: &ckbadger_store::CkbadgerStore,
    window: ProposalWindow,
    number: i64,
) -> Result<Option<BlockRefResponse>, ApiRouteError> {
    let Some(target) = cellbase_reward_target(window, number) else {
        return Ok(None);
    };
    let header = store
        .get_block_header(target)
        .map_err(|e| {
            ApiError::internal(format!(
                "block {target} header read (the reward target of block {number}): {e}"
            ))
        })?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "store has no canonical header for block {target}, the reward target of \
                 indexed block {number}"
            ))
        })?;
    Ok(Some(BlockRefResponse {
        number: target,
        hash: format_hash(&header.hash),
    }))
}

fn resolve_hardfork_activation(
    network: &str,
    stats_store: &ckbadger_store::CkbadgerStore,
    block_num: i64,
    epoch_number: i64,
    epoch_index: i32,
) -> anyhow::Result<Option<HardforkActivationResponse>> {
    let Some(specs) = hardforks_for_network(network) else {
        return Ok(None);
    };

    for spec in specs {
        if spec.activation_epoch != epoch_number {
            continue;
        }

        let activation_block = stats_store
            .get_epoch_stats(spec.activation_epoch)?
            .map(|stats| stats.start_block);

        let is_activation = match activation_block {
            Some(num) => num == block_num,
            None => epoch_index == 0,
        };

        if is_activation {
            return Ok(Some(HardforkActivationResponse {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                short_name: spec.short_name.to_string(),
                activation_epoch: spec.activation_epoch,
                activation_date: spec.activation_date.to_string(),
                resources: spec
                    .resources
                    .iter()
                    .map(|resource| HardforkResourceResponse {
                        label: resource.label.to_string(),
                        url: resource.url.to_string(),
                    })
                    .collect(),
            }));
        }
    }

    Ok(None)
}

/// What a block's answer reads of the store and the node DB, all under the
/// request's one view: its evidence, the block its cellbase pays, and whether
/// its cycles are asked for. Read before the node is asked for its reward
/// (round 3 after the gate, A3: no view is pinned while the node answers).
struct BlockReads {
    block_num: i64,
    header: ckbadger_store::CachedBlockHeader,
    hash: [u8; 32],
    hardfork_activation: Option<HardforkActivationResponse>,
    info: ckb_store_reader::BlockHeaderInfo,
    metrics: BlockMetricsResponse,
    miner: Option<CellbaseMiner>,
    reward_finalizes_at: Option<i64>,
    cellbase_pays: Option<BlockRefResponse>,
    ask_cycles: bool,
}

/// Both list and detail read the same block evidence. Nothing is written by
/// this path; the node owns serialized bytes and the indexer owns metadata.
/// The store and node-DB part ([`BlockReads`]), blocking.
fn read_block(
    state: &AppState,
    consensus: &crate::consensus::ConsensusParams,
    block_num: i64,
    header: ckbadger_store::CachedBlockHeader,
    hardfork_activation: Option<HardforkActivationResponse>,
) -> Result<BlockReads, ApiRouteError> {
    let node = state.ckb_store.clone().ok_or_else(|| {
        ApiError::internal(format!(
            "block {block_num} requires the node DB; configure ckb_db_path"
        ))
    })?;
    let hash: [u8; 32] = header.hash.as_slice().try_into().map_err(|_| {
        ApiError::internal(format!(
            "block {block_num}: stored hash has {} bytes, expected 32",
            header.hash.len()
        ))
    })?;
    let (info, metrics, miner) = read_block_evidence(
        &node,
        &state.store,
        block_num,
        &header,
        state.miner_naming(),
        consensus,
    )?;
    let reward_finalizes_at = if block_num == 0 {
        None
    } else {
        Some(
            block_num
                .checked_add(consensus.tx_proposal_window.farthest())
                .and_then(|n| n.checked_add(1))
                .ok_or_else(|| {
                    ApiError::internal(format!(
                        "block {block_num} reward finalization height overflow"
                    ))
                })?,
        )
    };
    let cellbase_pays = cellbase_pays(&state.store, consensus.tx_proposal_window, block_num)?;
    let ask_cycles = metrics.cycles_status == BlockCyclesStatus::Pending
        && state.cycles_client.is_enabled()
        && cycles_replay_paused_by_deep_fork(state, block_num)
            .map_err(|error| ApiError::internal(error.to_string()))?
            .is_none();
    Ok(BlockReads {
        block_num,
        header,
        hash,
        hardfork_activation,
        info,
        metrics,
        miner,
        reward_finalizes_at,
        cellbase_pays,
        ask_cycles,
    })
}

/// [`read_block`] for each of `rows` in one blocking task: one view for every
/// row of a list. `consensus` is the outcome of the handler's ask: a row needs
/// the parameters, so its error is the answer where there is a row, and none
/// where there is none.
async fn read_blocks(
    state: &Arc<AppState>,
    consensus: Result<crate::consensus::ConsensusParams, ApiRouteError>,
    rows: Vec<(
        i64,
        ckbadger_store::CachedBlockHeader,
        Option<HardforkActivationResponse>,
    )>,
) -> Result<Vec<BlockReads>, ApiRouteError> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let consensus = consensus?;
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        rows.into_iter()
            .map(|(block_num, header, activation)| {
                read_block(&state, &consensus, block_num, header, activation)
            })
            .collect()
    })
    .await
    .map_err(|e| ApiError::internal(format!("block evidence task: {e}")))?
}

/// A block's answer from what [`read_block`] read, and its reward: the kept
/// answer, or the node's `get_block_economic_state` (asked with no view
/// pinned, `crate::ask_node`) and the paying cellbase the store holds under
/// the finalizing block's hash the node named, read in the fresh view pinned
/// after the node answers. What holds the two views together is that hash:
/// a block hash fixes its ancestors, so the block that finalizes this one's
/// reward on the node's chain finalizes it on any view that holds that block
/// (`get_mining_reward` checks the store's canonical header at its number is
/// that hash, else no paying cellbase is named).
async fn answer_block(
    state: &Arc<AppState>,
    reads: BlockReads,
) -> Result<BlockResponse, ApiRouteError> {
    let BlockReads {
        block_num,
        header,
        hash,
        hardfork_activation,
        info,
        metrics,
        miner,
        reward_finalizes_at,
        cellbase_pays,
        ask_cycles,
    } = reads;
    let reward = if block_num == 0 {
        None
    } else {
        get_mining_reward(&state.node_rpc, &hash, state.store.clone(), &state.cache).await?
    };
    let (mining_reward, mining_reward_tx_hash, reward_breakdown, reward_paid_at_block) =
        match reward {
            Some(reward) => (
                Some(reward.reward),
                Some(reward.cellbase_tx_hash),
                Some(reward.breakdown),
                Some(reward.paid_at_block),
            ),
            None => (None, None, None, None),
        };
    if ask_cycles {
        let client = state.cycles_client.clone();
        tokio::spawn(async move {
            if let Err(error) = client.enqueue_block(block_num).await {
                tracing::warn!(block_num, %error, "could not request pending block cycles");
            }
        });
    }
    cached_header_to_block_response(
        block_num,
        header,
        Some(info),
        BlockExtra {
            miner,
            mining_reward,
            mining_reward_tx_hash,
            hardfork_activation,
            metrics,
            reward_breakdown,
            reward_paid_at_block,
            reward_finalizes_at,
            cellbase_pays,
        },
    )
}

fn read_block_evidence(
    node: &CkbChainReader,
    store: &ckbadger_store::CkbadgerStore,
    block_num: i64,
    header: &ckbadger_store::CachedBlockHeader,
    miners: MinerNaming<'_>,
    consensus: &crate::consensus::ConsensusParams,
) -> Result<
    (
        ckb_store_reader::BlockHeaderInfo,
        BlockMetricsResponse,
        Option<CellbaseMiner>,
    ),
    ApiRouteError,
> {
    let context = format!("block {block_num} 0x{}", hex::encode(&header.hash));
    let error = |detail: String| ApiError::internal(format!("{context}: {detail}"));
    let hash: [u8; 32] = header
        .hash
        .as_slice()
        .try_into()
        .map_err(|_| error("invalid stored hash".into()))?;
    let block = node
        .get_block(&hash)
        .map_err(|e| error(format!("CKB node store read failed: {e:#}")))?
        .ok_or_else(|| error("indexed block is unavailable in the node DB".into()))?;
    if block.number() != block_num as u64
        || block.transactions().len() != header.transactions_count as usize
    {
        return Err(error(format!(
            "node block metadata mismatch: number={}, transactions={}, indexed transactions={}",
            block.number(),
            block.transactions().len(),
            header.transactions_count
        )));
    }
    if block.data().proposals().len() != header.proposals_count as usize {
        return Err(error(format!(
            "proposal count mismatch: indexed={}, node={}",
            header.proposals_count,
            block.data().proposals().len()
        )));
    }
    if block.data().uncles().len() != header.uncles_count as usize {
        return Err(error(format!(
            "uncle count mismatch: indexed={}, node={}",
            header.uncles_count,
            block.data().uncles().len()
        )));
    }
    let info = ckb_store_reader::BlockHeaderInfo {
        parent_hash: block.parent_hash().unpack(),
        nonce: block.header().nonce(),
        transactions_root: block.header().transactions_root().unpack(),
        version: block.header().version(),
    };
    let miner = if block_num == 0 {
        None
    } else {
        Some(
            miners
                .cellbase_miner(node, &hash)
                .map_err(|e| error(format!("{e:#}")))?
                .ok_or_else(|| error("cellbase is not in the node DB".into()))?,
        )
    };
    let txs = store
        .list_block_txs(block_num)
        .map_err(|e| error(e.to_string()))?;
    if txs.len() != block.transactions().len() {
        return Err(error(format!(
            "transaction index has {} rows, node has {}",
            txs.len(),
            block.transactions().len()
        )));
    }
    let mut transaction_sizes = Vec::with_capacity(txs.len());
    let mut user_transactions_size = 0usize;
    let mut total_fees = 0u128;
    for (position, ((index, entry), tx)) in txs.iter().zip(block.transactions().iter()).enumerate()
    {
        if *index != position as i32 || entry.tx_hash.as_slice() != tx.hash().as_slice() {
            return Err(error(format!(
                "transaction index/hash mismatch at index {position}"
            )));
        }
        if entry.is_cellbase != (position == 0) {
            return Err(error(format!(
                "transaction {index} has inconsistent cellbase marker {}",
                entry.is_cellbase
            )));
        }
        let size = tx.data().serialized_size_in_block();
        if entry.tx_size <= 0 || tx_serialized_size_in_block(entry.tx_size) as usize != size {
            return Err(error(format!(
                "transaction {index} byte size mismatch: indexed={}, node={size}",
                entry.tx_size
            )));
        }
        transaction_sizes.push(size);
        if !entry.is_cellbase {
            user_transactions_size = user_transactions_size
                .checked_add(size)
                .ok_or_else(|| error("transaction size sum overflow".into()))?;
            let fee = u128::try_from(entry.fee).map_err(|_| {
                error(format!(
                    "transaction {index} has negative fee {}",
                    entry.fee
                ))
            })?;
            total_fees = total_fees
                .checked_add(fee)
                .ok_or_else(|| error("fee sum overflow".into()))?;
        }
    }
    let tip = store
        .get_sync_tip_block()
        .map_err(|e| error(e.to_string()))?
        .ok_or_else(|| error("indexed block exists without a canonical tip".into()))?
        .0;
    let confirmations = tip
        .checked_sub(block_num)
        .and_then(|n| n.checked_add(1))
        .filter(|n| *n > 0)
        .ok_or_else(|| error(format!("invalid canonical tip {tip}")))?;
    let parent_timestamp = if block_num == 0 {
        None
    } else {
        let parent = store
            .get_block_header(block_num - 1)
            .map_err(|e| error(e.to_string()))?
            .ok_or_else(|| error(format!("missing canonical parent at {}", block_num - 1)))?;
        Some(format_header_timestamp(parent.timestamp, &context)?)
    };
    let miner_message_text = miner
        .as_ref()
        .and_then(|miner| super::transaction_structure::cellbase_message_text(&miner.message));
    let raw_header = raw_header_response(&block.header());
    let uncles = block
        .uncles()
        .into_iter()
        .map(|uncle| uncle_summary(&uncle))
        .collect::<Vec<_>>();
    let size = block.data().as_slice().len();
    // What the byte limit counts, by ckb's own measure (polish 2026-11-26,
    // lane C): a share of `max_block_bytes` is a share of this, never of `size`.
    let size_without_uncle_proposals = block.data().serialized_size_without_uncle_proposals();
    let overhead_size = size
        .checked_sub(user_transactions_size)
        .ok_or_else(|| error("user transaction bytes exceed block size".into()))?;
    let (cycles, cycles_status) = resolve_block_cycles(block_num, header.cycles, &txs)?;
    Ok((
        info,
        BlockMetricsResponse {
            max_block_bytes: consensus.max_block_bytes,
            max_block_cycles: consensus.max_block_cycles.to_string(),
            miner_message_text,
            size,
            size_without_uncle_proposals,
            user_transactions_size,
            overhead_size,
            total_fees: total_fees.to_string(),
            cycles: cycles.map(|n| n.to_string()),
            cycles_status,
            transaction_sizes,
            confirmations,
            parent_timestamp,
            raw_header,
            uncles,
        },
        miner,
    ))
}

/// The single cycle aggregation path for list, detail and fee statistics.
fn resolve_block_cycles(
    block_num: i64,
    header_cycles: Option<i64>,
    txs: &[(i32, ckbadger_store::TxIndexEntry)],
) -> Result<(Option<i64>, BlockCyclesStatus), ApiRouteError> {
    // Consensus accepts genesis without running its scripts, including the
    // system-script transaction after cellbase. A stored nonzero result is an
    // invariant violation, not evidence of a historical execution.
    if block_num == 0 {
        if header_cycles.is_some_and(|cycles| cycles != 0) {
            return Err(ApiError::internal(format!(
                "genesis block 0 has aggregate cycles {header_cycles:?}; expected no script execution"
            )));
        }
        for (index, entry) in txs {
            if entry.cycles.is_some_and(|cycles| cycles != 0) {
                return Err(ApiError::internal(format!(
                    "genesis block 0 tx {index} 0x{} has cycles {:?}; expected no script execution",
                    hex::encode(entry.tx_hash),
                    entry.cycles
                )));
            }
        }
        return Ok((Some(0), BlockCyclesStatus::Complete));
    }
    if let Some(cycles) = header_cycles {
        if cycles < 0 {
            return Err(ApiError::internal(format!(
                "block {block_num} has negative aggregate cycles {cycles}"
            )));
        }
        return Ok((Some(cycles), BlockCyclesStatus::Complete));
    }
    let mut sum = 0i64;
    let mut status = BlockCyclesStatus::Complete;
    for (index, entry) in txs.iter().filter(|(_, entry)| !entry.is_cellbase) {
        match entry.cycles {
            Some(-1) => status = BlockCyclesStatus::Failed,
            None | Some(0) => {
                if status != BlockCyclesStatus::Failed {
                    status = BlockCyclesStatus::Pending;
                }
            }
            Some(cycles) if cycles > 0 => {
                sum = sum.checked_add(cycles).ok_or_else(|| {
                    ApiError::internal(format!(
                        "block {block_num} cycles sum overflow at tx {index}"
                    ))
                })?
            }
            Some(cycles) => {
                return Err(ApiError::internal(format!(
                    "block {block_num} tx {index} invalid cycles marker {cycles}"
                )))
            }
        }
    }
    Ok((
        if status == BlockCyclesStatus::Complete {
            Some(sum)
        } else {
            None
        },
        status,
    ))
}

/// Resolve `/blocks/{id}`'s `{id}` — a block number or a 0x-prefixed hash —
/// to the canonical indexed block. `None` when no canonical block matches.
async fn resolve_canonical_block(
    state: &Arc<AppState>,
    id: &str,
) -> Result<Option<(i64, ckbadger_store::CachedBlockHeader)>, ApiRouteError> {
    let store = state.store.clone();
    if id.starts_with("0x") {
        let hash = parse_hash32(id, "block hash")?;
        tokio::task::spawn_blocking(move || -> Result<_, anyhow::Error> {
            if let Some(block_num) = store.get_block_number_by_hash(&hash)? {
                if let Some(header) = store.get_block_header(block_num)? {
                    return Ok(Some((block_num, header)));
                }
            }
            Ok(None)
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))
    } else {
        let number = parse_block_number(id, "block number")?;
        tokio::task::spawn_blocking(move || -> Result<_, anyhow::Error> {
            Ok(store
                .get_block_header(number)?
                .map(|header| (number, header)))
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))
    }
}

/// The canonical blocks of one UTC+8 calendar day (R-10, CH-27 "Blocks of
/// <date>"), on the monotone chain clock (`chain_time_ms`, the running maximum
/// of header timestamps — raw timestamps may step back).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlocksByDayResponse {
    /// The UTC+8 calendar day, `YYYY-MM-DD`.
    pub date: String,
    /// The day's start (inclusive) and end (exclusive), chain time in ms.
    pub start_ms: i64,
    pub end_ms: i64,
    /// The first block whose chain time is at or after `startMs`.
    pub first: BlockRefResponse,
    /// The last block whose chain time is before `endMs`.
    pub last: BlockRefResponse,
    /// `last.number - first.number + 1`.
    pub blocks_count: i64,
    /// Whether the indexed tip's chain time has reached `endMs`, i.e. no
    /// later block can still fall on this day.
    pub complete: bool,
}

/// `GET /blocks/by-day/{date}`: exact, by two binary searches over the
/// indexed headers' chain time (O(log n) header reads each). A day before
/// genesis, after the indexed tip, or with no block is a 404 naming it.
async fn get_blocks_by_day(
    State(state): State<Arc<AppState>>,
    Path(date): Path<String>,
) -> ApiResult<BlocksByDayResponse> {
    use ckbadger_common::stats_bucket::{is_bucket_complete, utc8_day_end_ms, DAY_MS};

    let day = chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d")
        .ok()
        .filter(|day| day.format("%Y-%m-%d").to_string() == date)
        .ok_or_else(|| {
            ApiError::bad_request(format!("invalid date '{date}' (expected YYYY-MM-DD)"))
        })?;
    let end_ms = utc8_day_end_ms(day).map_err(|e| ApiError::bad_request(e.to_string()))?;
    let start_ms = end_ms
        .checked_sub(DAY_MS)
        .ok_or_else(|| ApiError::bad_request(format!("day {date} starts before i64 ms")))?;
    let store = &state.store;
    let first = store
        .find_first_block_at_or_after_chain_time_ms(start_ms)
        .map_err(|e| ApiError::internal(format!("blocks of {date}: first-block search: {e}")))?
        .ok_or_else(|| {
            ApiError::not_found(format!(
                "no indexed block on or after {date} (UTC+8): the day is after the indexed tip"
            ))
        })?;
    let last = store
        .find_last_block_at_or_before_chain_time_ms(end_ms - 1)
        .map_err(|e| ApiError::internal(format!("blocks of {date}: last-block search: {e}")))?
        .ok_or_else(|| {
            ApiError::not_found(format!(
                "no indexed block before the end of {date} (UTC+8): the day is before genesis"
            ))
        })?;
    if first > last {
        return Err(ApiError::not_found(format!(
            "no block on {date} (UTC+8): block {last} is before it and block {first} after it"
        )));
    }
    let block_ref = |number: i64| -> Result<BlockRefResponse, ApiRouteError> {
        let header = store
            .get_block_header(number)
            .map_err(|e| ApiError::internal(format!("blocks of {date}: header {number}: {e}")))?
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "blocks of {date}: the chain-time search named block {number}, which has \
                     no canonical header"
                ))
            })?;
        Ok(BlockRefResponse {
            number,
            hash: format_hash(&header.hash),
        })
    };
    let (_, tip) = store
        .get_sync_tip_block()
        .map_err(|e| ApiError::internal(format!("blocks of {date}: tip read: {e}")))?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "blocks of {date}: the searches found blocks {first}..={last}, yet the store \
                 has no tip"
            ))
        })?;
    let (first, last) = (block_ref(first)?, block_ref(last)?);
    ok(BlocksByDayResponse {
        date,
        start_ms,
        end_ms,
        blocks_count: last.number - first.number + 1,
        first,
        last,
        complete: is_bucket_complete(end_ms, tip.chain_time_ms),
    })
}

async fn get_block(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<BlockResponse> {
    // Asked before the first store read, its outcome kept for the block's
    // reads (the list's reason): a block the store lacks is still a 404.
    let consensus = state.consensus().await.cloned();
    match resolve_canonical_block(&state, &id).await? {
        Some((block_num, header)) => {
            let activation = {
                let stats_store_c = state.store.clone();
                let network = state.ckb_network.clone();
                let block_num_c = block_num;
                let epoch_number = header.epoch_number;
                let epoch_index = header.epoch_index;
                tokio::task::spawn_blocking(move || {
                    resolve_hardfork_activation(
                        &network,
                        &stats_store_c,
                        block_num_c,
                        epoch_number,
                        epoch_index,
                    )
                })
                .await
                .map_err(|e| ApiError::internal(e.to_string()))?
                .map_err(|e| ApiError::internal(e.to_string()))?
            };

            let mut reads =
                read_blocks(&state, consensus, vec![(block_num, header, activation)]).await?;
            let reads = reads.pop().ok_or_else(|| {
                ApiError::internal(format!("block {block_num}: its evidence was not read"))
            })?;
            ok(answer_block(&state, reads).await?)
        }
        None => Err(ApiError::not_found("Block not found")),
    }
}

async fn get_block_uncle(
    State(state): State<Arc<AppState>>,
    Path((id, index)): Path<(String, String)>,
) -> ApiResult<UncleDetailResponse> {
    let index: usize = index.parse().map_err(|_| {
        ApiError::bad_request(format!(
            "Invalid uncle index: expected a non-negative integer, got {index:?}"
        ))
    })?;
    let (block_num, header) = resolve_canonical_block(&state, &id)
        .await?
        .ok_or_else(|| ApiError::not_found("Block not found"))?;
    let node = state.ckb_store.clone().ok_or_else(|| {
        ApiError::internal(format!(
            "block {block_num} uncles require the node DB; configure ckb_db_path"
        ))
    })?;
    let store = state.store.clone();
    let uncle = tokio::task::spawn_blocking(move || {
        read_block_uncle(&node, &store, block_num, &header, index)
    })
    .await
    .map_err(|e| ApiError::internal(format!("block {block_num} uncle task: {e}")))??;
    ok(uncle)
}

fn read_block_uncle(
    node: &CkbChainReader,
    store: &ckbadger_store::CkbadgerStore,
    block_num: i64,
    header: &ckbadger_store::CachedBlockHeader,
    index: usize,
) -> Result<UncleDetailResponse, ApiRouteError> {
    let context = format!(
        "block {block_num} 0x{} uncle {index}",
        hex::encode(&header.hash)
    );
    let error = |detail: String| ApiError::internal(format!("{context}: {detail}"));
    let hash: [u8; 32] = header
        .hash
        .as_slice()
        .try_into()
        .map_err(|_| error("invalid stored block hash".into()))?;
    let block = node
        .get_block(&hash)
        .map_err(|e| error(format!("CKB node store read failed: {e:#}")))?
        .ok_or_else(|| error("indexed block is unavailable in the node DB".into()))?;
    let uncle_count = block.data().uncles().len();
    if block.number() != block_num as u64 || uncle_count != header.uncles_count as usize {
        return Err(error(format!(
            "node block metadata mismatch: number={}, uncles={uncle_count}, indexed uncles={}",
            block.number(),
            header.uncles_count
        )));
    }
    let uncle = block.uncles().get(index).ok_or_else(|| {
        ApiError::not_found(format!(
            "Block {block_num} has {uncle_count} uncle(s); no uncle at index {index}"
        ))
    })?;
    let summary = uncle_summary(&uncle);
    let uncle_header = uncle.header();
    let number = i64::try_from(summary.number)
        .map_err(|_| error(format!("uncle number {} exceeds i64", summary.number)))?;
    if number >= block_num {
        return Err(error(format!(
            "uncle height {number} is not below its including block"
        )));
    }
    let canonical = store
        .get_block_header(number)
        .map_err(|e| error(e.to_string()))?
        .ok_or_else(|| {
            error(format!(
                "no canonical block indexed at uncle height {number}"
            ))
        })?;
    if canonical.hash.as_slice() == uncle.hash().as_slice() {
        return Err(error(format!(
            "uncle {} is the canonical block at height {number}",
            summary.hash
        )));
    }
    // The canonical block's parent is the store's header of the block below.
    let canonical_parent = match number {
        0 => vec![0u8; 32],
        _ => {
            store
                .get_block_header(number - 1)
                .map_err(|e| error(e.to_string()))?
                .ok_or_else(|| {
                    error(format!(
                        "no canonical block indexed below uncle height {number}"
                    ))
                })?
                .hash
        }
    };
    let sibling = canonical_parent.as_slice() == uncle_header.parent_hash().as_slice();
    // R6 (lane J): the difference is stated only when the uncle's timestamp
    // is a date (`timestamp` not null): it then fits i64, and the difference
    // from a canonical (consensus-bounded) timestamp is an exact JSON number.
    let ms_after_sibling = match (sibling, &summary.timestamp) {
        (true, Some(_)) => {
            let uncle_ms = i64::try_from(uncle_header.timestamp()).map_err(|_| {
                error(format!(
                    "uncle timestamp {} is a date but exceeds i64",
                    uncle_header.timestamp()
                ))
            })?;
            Some(uncle_ms.checked_sub(canonical.timestamp).ok_or_else(|| {
                error(format!(
                    "uncle/sibling timestamp difference overflows: {uncle_ms} - {}",
                    canonical.timestamp
                ))
            })?)
        }
        _ => None,
    };
    let epoch = uncle_header.epoch();
    let (compact_target, difficulty) = format_pow(uncle_header.compact_target());
    let raw = raw_header_response(&uncle_header);
    // An uncle's DAO field as its header holds it: consensus does not check
    // it, so an AR of 0 is stated (`arIsRate` false), not refused.
    let [c, ar, s, u] = super::dao::dao_header_words(uncle_header.dao().as_slice(), &context)
        .map_err(|e| error(format!("{e:#}")))?;
    Ok(UncleDetailResponse {
        number,
        hash: summary.hash,
        parent_hash: summary.parent_hash,
        timestamp: summary.timestamp,
        timestamp_ms: summary.timestamp_ms,
        // a position only where the fraction is one (consensus checks an
        // uncle's epoch number, not its index or length)
        epoch: (epoch.length() > epoch.index())
            .then(|| format_epoch_display(epoch.index(), epoch.length())),
        epoch_number: i64::try_from(epoch.number())
            .map_err(|_| error(format!("uncle epoch {} exceeds i64", epoch.number())))?,
        // EpochNumberWithFraction packs index and length in 16 bits each.
        epoch_index: epoch.index() as i32,
        epoch_length: epoch.length() as i32,
        raw_epoch: raw.epoch,
        compact_target,
        difficulty,
        nonce: format_nonce(uncle_header.nonce()),
        version: uncle_header.version(),
        transactions_root: format_hash(uncle_header.transactions_root().as_slice()),
        proposals_hash: raw.proposals_hash,
        extra_hash: raw.extra_hash,
        dao: DaoHeaderResponse {
            raw: raw.dao,
            c: c.to_string(),
            ar: ar.to_string(),
            s: s.to_string(),
            u: u.to_string(),
            ar_is_rate: ar > 0,
        },
        proposal_ids: summary.proposal_ids,
        included_by: UncleInclusionResponse {
            number: block_num,
            hash: format_hash(&hash),
            index,
        },
        canonical_at_height: BlockRefResponse {
            number,
            hash: format_hash(&canonical.hash),
        },
        same_parent_as: sibling.then_some(number),
        ms_after_sibling,
    })
}

#[derive(Debug, Deserialize)]
struct RpcResponse<T> {
    result: Option<T>,
    error: Option<RpcErrorBody>,
}

#[derive(Debug, Deserialize)]
struct RpcErrorBody {
    code: i64,
    message: String,
}

#[derive(Debug, Deserialize)]
struct RawBlockEconomicState {
    issuance: RawBlockIssuance,
    miner_reward: RawMinerReward,
    finalized_at: String,
}

#[derive(Debug, Deserialize)]
struct RawBlockIssuance {
    primary: String,
    secondary: String,
}

#[derive(Debug, Deserialize)]
struct RawMinerReward {
    primary: String,
    secondary: String,
    committed: String,
    proposal: String,
}

/// A finalized block's economics, as the node's `get_block_economic_state`
/// reports them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlockEconomicState {
    /// The block that finalized this block's reward — its cellbase pays it.
    pub finalized_at: [u8; 32],
    /// The reward's four parts (`miner_reward`), shannons.
    pub miner_reward: MinerReward,
    /// `primary + secondary + committed + proposal`, shannons: the capacity of
    /// the reward cell the finalizing block's cellbase creates.
    pub miner_reward_total: u64,
    /// The block's whole secondary issuance (`issuance.secondary`), shannons —
    /// the miner's share is `miner_reward.secondary`.
    pub secondary_issuance: u64,
}

/// The reward of a finalized block's miner, as ckb's `RewardCalculator`
/// splits it (`core::MinerReward`), shannons. Each part is a CKB `Capacity`
/// (u64).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MinerReward {
    /// Primary issuance: the block's whole primary block reward.
    pub primary: u64,
    /// The miner's share of the block's secondary issuance.
    pub secondary: u64,
    /// What the block's committed transactions paid, less the proposers'
    /// share (`BlockReward::tx_fee`).
    pub committed: u64,
    /// The proposers' share of the fees of the transactions this block (or
    /// an uncle it embeds) proposed first, committed within their window.
    pub proposal: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct MiningRewardInfo {
    reward: String,
    cellbase_tx_hash: String,
    breakdown: RewardBreakdownResponse,
    paid_at_block: i64,
    /// The block that finalized the reward (`finalized_at`), 0x hex: a hash
    /// fixes the chain the reward was computed over, so a reader holds this
    /// kept answer against the store's block at that height (the proposal
    /// fees' check, READ-Q3 Q3-2).
    finalized_at: String,
}

fn parse_hex_u128(hex: &str, field_name: &str) -> Result<u128, String> {
    let stripped = hex.strip_prefix("0x").unwrap_or(hex);
    u128::from_str_radix(stripped, 16).map_err(|e| {
        format!(
            "failed to parse hex field '{}': value='{}', error={}",
            field_name, hex, e
        )
    })
}

/// The node's `get_block_economic_state(block_hash)` — the one fetch both the
/// block detail's mining reward and the pipeline's cellbase targets use.
///
/// `Ok(None)` means exactly one thing: the node answered `null`, i.e. the block
/// is not finalized yet. A transport failure, an RPC error and a malformed
/// field are errors naming the block.
///
/// Through [`crate::ask_node`]: no read view pinned while the node answers.
pub(crate) async fn fetch_block_economic_state(
    node: &crate::utils::NodeRpc,
    block_hash: &[u8; 32],
) -> Result<Option<BlockEconomicState>, ApiRouteError> {
    crate::ask_node(ask_block_economic_state(node, block_hash)).await
}

async fn ask_block_economic_state(
    node: &crate::utils::NodeRpc,
    block_hash: &[u8; 32],
) -> Result<Option<BlockEconomicState>, ApiRouteError> {
    let hash_hex = format!("0x{}", hex::encode(block_hash));
    let call = format!("get_block_economic_state({hash_hex})");
    let response: RpcResponse<RawBlockEconomicState> = node
        .client()
        .post(node.url())
        .json(&serde_json::json!({
            "id": 1,
            "jsonrpc": "2.0",
            "method": "get_block_economic_state",
            "params": [hash_hex]
        }))
        .send()
        .await
        .map_err(|e| ApiError::internal(format!("{call} request failed: {e}")))?
        .json()
        .await
        .map_err(|e| ApiError::internal(format!("{call} response undecodable: {e}")))?;

    if let Some(error) = response.error {
        return Err(ApiError::internal(format!(
            "{call} RPC error {}: {}",
            error.code, error.message
        )));
    }
    let Some(raw) = response.result else {
        return Ok(None);
    };

    let finalized_at = crate::pool::source::parse_hex_hash32(
        &raw.finalized_at,
        "get_block_economic_state.finalized_at",
    )
    .map_err(|e| ApiError::internal(format!("{call}: {e}")))?;
    let reward = |value: &str, field: &str| -> Result<u64, ApiRouteError> {
        let shannons =
            parse_hex_u128(value, field).map_err(|e| ApiError::internal(format!("{call}: {e}")))?;
        u64::try_from(shannons).map_err(|_| {
            ApiError::internal(format!(
                "{call}: {field} {value} exceeds a CKB capacity (u64 shannons)"
            ))
        })
    };
    let miner_reward = MinerReward {
        primary: reward(&raw.miner_reward.primary, "miner_reward.primary")?,
        secondary: reward(&raw.miner_reward.secondary, "miner_reward.secondary")?,
        committed: reward(&raw.miner_reward.committed, "miner_reward.committed")?,
        proposal: reward(&raw.miner_reward.proposal, "miner_reward.proposal")?,
    };
    let issued_primary = reward(&raw.issuance.primary, "issuance.primary")?;
    let secondary_issuance = reward(&raw.issuance.secondary, "issuance.secondary")?;
    // The miner receives the whole primary issuance and a share of the
    // secondary one (RFC-0015); an answer saying otherwise is not one to show.
    if issued_primary != miner_reward.primary || miner_reward.secondary > secondary_issuance {
        return Err(ApiError::internal(format!(
            "{call}: issuance {{primary {issued_primary}, secondary {secondary_issuance}}} \
             contradicts miner_reward {miner_reward:?}: the miner gets all primary issuance \
             and at most the whole secondary issuance"
        )));
    }
    let miner_reward_total = miner_reward
        .primary
        .checked_add(miner_reward.secondary)
        .and_then(|sum| sum.checked_add(miner_reward.committed))
        .and_then(|sum| sum.checked_add(miner_reward.proposal))
        .ok_or_else(|| {
            ApiError::internal(format!(
                "{call}: miner_reward {miner_reward:?} sums past a CKB capacity (u64 shannons)"
            ))
        })?;

    Ok(Some(BlockEconomicState {
        finalized_at,
        miner_reward,
        miner_reward_total,
        secondary_issuance,
    }))
}

/// The block's total miner reward and the cellbase that pays it. `Ok(None)`
/// until the node finalizes the block and its paying cellbase is indexed.
async fn get_mining_reward(
    node: &crate::utils::NodeRpc,
    block_hash: &[u8; 32],
    store: Arc<ckbadger_store::CkbadgerStore>,
    cache: &CacheBackend,
) -> Result<Option<MiningRewardInfo>, ApiRouteError> {
    let cache_key = CacheKeys::mining_reward(&format!("0x{}", hex::encode(block_hash)));
    if let Some(cached) = cache.get::<MiningRewardInfo>(&cache_key).await {
        return Ok(Some(cached));
    }

    let Some(economic_state) = fetch_block_economic_state(node, block_hash).await? else {
        return Ok(None);
    };
    let finalized_at = economic_state.finalized_at;
    let paid_at_block = store
        .get_block_number_by_hash(&finalized_at)
        .map_err(|e| ApiError::internal(format!("reward paying block: {e}")))?;
    let cellbase_tx_hash =
        tokio::task::spawn_blocking(move || get_cellbase_tx_hash(&store, &finalized_at))
            .await
            .map_err(|error| {
                ApiError::internal(format!("reward cellbase lookup task: {error}"))
            })??;
    let Some(cellbase_tx_hash) = cellbase_tx_hash else {
        return Ok(None);
    };
    let info = MiningRewardInfo {
        finalized_at: format!("0x{}", hex::encode(economic_state.finalized_at)),
        reward: economic_state.miner_reward_total.to_string(),
        cellbase_tx_hash,
        breakdown: RewardBreakdownResponse {
            primary: economic_state.miner_reward.primary.to_string(),
            secondary: economic_state.miner_reward.secondary.to_string(),
            committed: economic_state.miner_reward.committed.to_string(),
            proposal: economic_state.miner_reward.proposal.to_string(),
            secondary_issuance: economic_state.secondary_issuance.to_string(),
        },
        paid_at_block: paid_at_block.ok_or_else(|| {
            ApiError::internal("reward cellbase resolved without its canonical block number")
        })?,
    };

    cache.set(&cache_key, &info, CacheTtl::MINING_REWARD).await;

    Ok(Some(info))
}

/// Resolve the paying transaction through the canonical domain index. The node
/// reader is optional and can lag independently; it does not own this lookup.
fn get_cellbase_tx_hash(
    store: &ckbadger_store::CkbadgerStore,
    finalized_at: &[u8; 32],
) -> Result<Option<String>, ApiRouteError> {
    let context = format!("reward finalizing block 0x{}", hex::encode(finalized_at));
    let read_error = |error| ApiError::internal(format!("{context}: {error}"));
    let Some(number) = store
        .get_block_number_by_hash(finalized_at)
        .map_err(read_error)?
    else {
        return Ok(None);
    };
    let header = store
        .get_block_header(number)
        .map_err(read_error)?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "{context}: hash index points to missing header {number}"
            ))
        })?;
    if header.hash != finalized_at {
        return Err(ApiError::internal(format!(
            "{context}: canonical header mismatch at {number}"
        )));
    }
    let rows = store
        .list_block_txs_after(number, -1, 1)
        .map_err(read_error)?;
    let (index, cellbase) = rows.first().ok_or_else(|| {
        ApiError::internal(format!("{context}: indexed block {number} has no cellbase"))
    })?;
    if *index != 0 || !cellbase.is_cellbase {
        return Err(ApiError::internal(format!(
            "{context}: transaction {index} in block {number} is not cellbase index 0"
        )));
    }
    Ok(Some(format!("0x{}", hex::encode(cellbase.tx_hash))))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockFeeStatsResponse {
    pub block_number: i64,
    pub total_size: i64,
    pub total_cycles: Option<i64>,
    /// Shannon per 1000 bytes, rounded half-up to two decimals; null without fee samples.
    pub avg_fee_rate: Option<String>,
    pub min_fee_rate: Option<String>,
    pub max_fee_rate: Option<String>,
    pub transaction_count: i32,
    #[serde(default)]
    pub cycles_pending: bool,
    pub cycles_status: BlockCyclesStatus,
}

fn indexed_block_fee_rate(
    entry: &ckbadger_store::TxIndexEntry,
    block_number: i64,
    tx_index: i32,
) -> Result<FeeRate, ApiRouteError> {
    let fee = u64::try_from(entry.fee).map_err(|_| {
        ApiError::internal(format!(
            "negative transaction fee in block={block_number} tx_index={tx_index}: {}",
            entry.fee
        ))
    })?;
    if entry.tx_size <= 0 {
        return Err(ApiError::internal(format!(
            "nonpositive transaction size in block={block_number} tx_index={tx_index}: {}",
            entry.tx_size
        )));
    }
    let size = u64::try_from(tx_serialized_size_in_block(entry.tx_size)).map_err(|error| {
        ApiError::internal(format!(
            "invalid transaction size in block={block_number} tx_index={tx_index}: {error}"
        ))
    })?;
    FeeRate::new(fee, size).map_err(|error| {
        ApiError::internal(format!("block={block_number} tx_index={tx_index}: {error}"))
    })
}

async fn get_block_fee_stats(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<BlockFeeStatsResponse> {
    let store = state.store.clone();

    let block_number: i64 = if id.starts_with("0x") {
        let hash = parse_hash32(&id, "block hash")?;

        let store_c = store.clone();
        tokio::task::spawn_blocking(move || store_c.get_block_number_by_hash(&hash))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(e.to_string()))?
            .ok_or_else(|| ApiError::not_found("Block not found"))?
    } else {
        parse_block_number(&id, "block number")?
    };

    // Try to read pre-computed cycles from block header first
    let store_c = store.clone();
    let bn = block_number;
    let header_cycles = tokio::task::spawn_blocking(move || {
        store_c
            .get_block_header(bn)
            .map(|h| h.and_then(|h| h.cycles))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?;

    let store_c = store.clone();
    let txs = tokio::task::spawn_blocking(move || store_c.list_block_txs(block_number))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;

    if txs.is_empty() {
        // Block might not exist or has no transactions
        // Check if block header exists to differentiate
        let store_c = store.clone();
        let header = tokio::task::spawn_blocking(move || store_c.get_block_header(block_number))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(e.to_string()))?;

        if header.is_none() {
            return Err(ApiError::not_found("Block not found"));
        }
    }

    let mut total_size: i64 = 0;
    let mut fee_rates: Vec<FeeRate> = Vec::new();
    let mut non_cellbase_count: i32 = 0;

    for (tx_idx, entry) in &txs {
        if entry.is_cellbase {
            continue;
        }
        let fee_rate = indexed_block_fee_rate(entry, block_number, *tx_idx)?;
        non_cellbase_count += 1;
        total_size = total_size
            .checked_add(fee_rate.size() as i64)
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "block {block_number} total transaction size overflows i64"
                ))
            })?;
        fee_rates.push(fee_rate);
    }
    let (total_cycles, cycles_status) = resolve_block_cycles(block_number, header_cycles, &txs)?;
    let cycles_pending = cycles_status == BlockCyclesStatus::Pending;

    // Fire-and-forget block cycles request if pending
    if cycles_pending
        && state.cycles_client.is_enabled()
        && cycles_replay_paused_by_deep_fork(&state, block_number)
            .map_err(|error| ApiError::internal(error.to_string()))?
            .is_none()
    {
        let client = state.cycles_client.clone();
        let bn = block_number;
        tokio::spawn(async move {
            if let Err(e) = client.enqueue_block(bn).await {
                tracing::debug!("Failed to enqueue block cycles request: {}", e);
            }
        });
    }

    let avg_fee_rate = mean_rate(&fee_rates, 1000);
    let min_fee_rate = fee_rates.iter().min().map(|rate| rate.format(1000));
    let max_fee_rate = fee_rates.iter().max().map(|rate| rate.format(1000));

    ok(BlockFeeStatsResponse {
        block_number,
        total_size,
        total_cycles,
        avg_fee_rate,
        min_fee_rate,
        max_fee_rate,
        transaction_count: non_cellbase_count,
        cycles_pending,
        cycles_status,
    })
}

/// `/blocks/{id}/proposals`: the block's proposal zone, each row with what
/// became of the transactions it names, and the proposals' commitment window
/// as the store stands at this read (one read of one moment: a row with no
/// commitment says "not committed" or "not yet" from this answer alone).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockProposalsResponse {
    pub number: i64,
    pub window: ProposalWindowState,
    pub proposals: Vec<BlockProposal>,
}

/// A block's commitment window (`number + closest ..= number + farthest`): the
/// same for its own proposals and its uncles'. `closed` once the window's
/// last block is indexed (the store's tip at or past `to`): no block can
/// commit on these proposals any more.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalWindowState {
    pub from: i64,
    pub to: i64,
    pub closed: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockProposal {
    /// Position in the block's proposal zone (own proposals first, then the
    /// embedded uncles').
    pub proposal_index: i16,
    pub proposal_id: String,
    /// The embedded uncle that carried this proposal; `None` for one of the
    /// block's own proposals.
    pub uncle: Option<ProposalUncle>,
    /// Every canonical transaction this short id names, in chain order (RFC
    /// 0020: "when multiple transactions share the same txpids, all of them are
    /// considered proposed"): where the chain committed each, inside this
    /// proposal's window or not, and the other block's proposal it was
    /// committed on. Empty while the chain has committed none.
    pub commitments: Vec<CommitmentResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitmentResponse {
    pub tx_hash: String,
    pub block_number: i64,
    /// Committed by a block inside this proposal's commitment window
    /// (`number + closest ..= number + farthest`); outside it, before the
    /// window opened (on an earlier proposal, of which this one is a copy, as
    /// an uncle's often is) or after it closed (on a later one).
    pub in_window: bool,
    /// The proposal it was committed on — the earliest one in the committing
    /// block's proposal range, the one CKB pays the proposal reward for — when
    /// that is another block's: always for a commitment outside the window,
    /// and for one inside it that an earlier block proposed first. `None` when
    /// this proposal is that one.
    pub committed_on: Option<CommittedOn>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommittedOn {
    /// The main-chain block whose proposal zone carried the proposal.
    pub block_number: i64,
    /// The embedded uncle that carried it; `None` for the block's own.
    pub uncle: Option<ProposalUncle>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalUncle {
    /// The uncle's own header number (not the containing block's).
    pub number: i64,
    pub hash: String,
}

/// The block's whole proposal zone — its own proposals plus those of the
/// uncles it embeds ([`zone_from_rows`]) — each with what became of every
/// transaction its short id names ([`resolve_block_proposals`], the one
/// resolver the proposal fees, the graph and the pipeline read too):
/// committed inside this proposal's window, or outside it, and on which other
/// block's proposal. Read in the store's view: a block the store has not
/// indexed has committed nothing yet.
///
/// The zone lives only in the node DB. Without the reader, or when the node DB
/// does not hold the block the store indexed, the proposals are unknown, not
/// empty: both are errors naming the cause.
async fn get_block_proposals(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<BlockProposalsResponse> {
    // Asked before the first store read, its outcome kept for where it is used
    // (the proposal fees' reason).
    let window = state
        .consensus()
        .await
        .map(|consensus| consensus.tx_proposal_window);
    let store = state.store.clone();

    let block_number: i64 = if id.starts_with("0x") {
        let hash = parse_hash32(&id, "block hash")?;

        let store_c = store.clone();
        tokio::task::spawn_blocking(move || store_c.get_block_number_by_hash(&hash))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(e.to_string()))?
            .ok_or_else(|| ApiError::not_found("Block not found"))?
    } else {
        parse_block_number(&id, "block number")?
    };

    let store_c = store.clone();
    let header = tokio::task::spawn_blocking(move || store_c.get_block_header(block_number))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Block not found"))?;

    let ckb_store = state.ckb_store.clone().ok_or_else(|| {
        ApiError::internal(
            "block proposals are read from the node DB; configure ckb_db_path so the API \
             can open it",
        )
    })?;
    let hash: [u8; 32] = header.hash.as_slice().try_into().map_err(|_| {
        ApiError::internal(format!(
            "block {block_number} hash in the store is {} bytes, not 32",
            header.hash.len()
        ))
    })?;
    let window = window?;
    let zones = state.proposal_zones.clone();
    let proposals = tokio::task::spawn_blocking(move || {
        read_block_proposals(&ckb_store, &store, &zones, window, block_number, hash)
    })
    .await
    .map_err(|e| ApiError::internal(format!("block {block_number} proposals task: {e}")))??;
    ok(proposals)
}

/// [`get_block_proposals`]' reads, in one blocking task.
fn read_block_proposals(
    node: &CkbChainReader,
    store: &ckbadger_store::CkbadgerStore,
    zones: &ProposalZoneCache,
    window: ProposalWindow,
    block_number: i64,
    hash: [u8; 32],
) -> Result<BlockProposalsResponse, ApiRouteError> {
    let (own, uncles) = node
        .get_block_proposal_rows(&hash)
        .map_err(ApiError::node_store)?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "block {block_number} 0x{} is indexed but not in the node DB",
                hex::encode(hash)
            ))
        })?;
    let context = format!("block {block_number} 0x{} proposals", hex::encode(hash));
    let error = |detail: String| ApiError::internal(format!("{context}: {detail}"));
    let tip = store
        .get_sync_tip_block()
        .map_err(|e| error(e.to_string()))?
        .ok_or_else(|| error("indexed block exists without a canonical tip".into()))?
        .0;
    let zone = zone_from_rows(&own, uncles);
    let resolved = resolve_block_proposals(store, window, block_number, &zone, |n| {
        canonical_zone(node, store, zones, tip, n)
    })
    .map_err(error)?;
    let commit_window = window.commit_range(block_number);
    let proposals = zone
        .into_iter()
        .zip(resolved)
        .enumerate()
        .map(|(i, (proposal, commitments))| {
            Ok(BlockProposal {
                proposal_index: i16::try_from(i)
                    .map_err(|_| error(format!("proposal zone index {i} exceeds i16")))?,
                proposal_id: format_hash(&proposal.short_id),
                uncle: proposal.uncle.map(|uncle| ProposalUncle {
                    number: uncle.number,
                    hash: format_hash(&uncle.hash),
                }),
                commitments: commitments.into_iter().map(commitment_response).collect(),
            })
        })
        .collect::<Result<Vec<_>, ApiRouteError>>()?;
    Ok(BlockProposalsResponse {
        number: block_number,
        window: ProposalWindowState {
            from: *commit_window.start(),
            to: *commit_window.end(),
            closed: tip >= *commit_window.end(),
        },
        proposals,
    })
}

/// A resolved commitment as the proposal routes serve it.
fn commitment_response(commitment: ProposalCommitment) -> CommitmentResponse {
    CommitmentResponse {
        tx_hash: format_hash(&commitment.tx_hash),
        block_number: commitment.block_number,
        in_window: commitment.in_window,
        committed_on: commitment.committed_on.map(|hit| CommittedOn {
            block_number: hit.block_number,
            uncle: hit.uncle.map(|uncle| ProposalUncle {
                number: uncle.number,
                hash: format_hash(&uncle.hash),
            }),
        }),
    }
}

/// `/blocks/{id}/proposal-fees`: the fees a block's proposal reward is paid
/// from (BA-13) — every transaction its proposal zone (own proposals and
/// those of the uncles it embeds, [`zone_from_rows`]) proposed FIRST in
/// its commitment window, with the block that committed it.
///
/// CKB pays a block's proposers `proposer_reward_ratio` (40%) of each such
/// fee (ckb `RewardCalculator::proposal_reward`): the commitments are the one
/// resolver's ([`resolve_block_proposals`], the proposal rows' too); per id of
/// the zone the one CKB pays for ([`paid_commitment`]: the latest block's
/// inside the window, the first by index there) counts when this block's
/// proposal is the earliest in its range (`committed_on` none). Fees are the
/// indexer's per-transaction fees. The set is final once the window's last
/// block (`number + farthest`) is indexed; before that `complete` is `false`
/// and the rows are those committed so far. Once the store holds the block
/// that finalizes this block's reward (`number + farthest + 1`), the basis is
/// checked against the node's own figure: the sum of each counted fee's
/// proposer share is `get_block_economic_state`'s `miner_reward.proposal`,
/// else a 500 naming both (READ-Q2 Q2-3).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalFeesResponse {
    pub number: i64,
    pub hash: String,
    pub commit_window: CommitWindowResponse,
    pub complete: bool,
    /// Sum of `transactions[].fee`, shannons.
    pub fees: String,
    pub transactions_count: usize,
    /// The distinct blocks that committed them, ascending.
    pub committed_in: Vec<i64>,
    pub transactions: Vec<ProposalFeeTransaction>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitWindowResponse {
    pub from: i64,
    pub to: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalFeeTransaction {
    pub proposal_id: String,
    pub tx_hash: String,
    pub committed_in: i64,
    pub fee: String,
    /// The embedded uncle that carried the proposal; `null` for the block's own.
    pub uncle: Option<ProposalUncle>,
}

async fn get_block_proposal_fees(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    // Optional so the handler still works in routers built without the
    // read-view middleware.
    read_view: Option<Extension<RequestReadView>>,
) -> ApiResult<ProposalFeesResponse> {
    // The consensus parameters asked before the first store read: their first
    // load asks the node, with no view pinned (`crate::ask_node`), and the view
    // pinned after it is the one every store read below shares. The outcome is
    // kept: an error is the answer only where the parameters are used, as
    // before (a block the store lacks is still a 404 with the node down).
    let consensus = state.consensus().await;
    let (block_num, header) = resolve_canonical_block(&state, &id)
        .await?
        .ok_or_else(|| ApiError::not_found("Block not found"))?;
    let node = state.ckb_store.clone().ok_or_else(|| {
        ApiError::internal(format!(
            "block {block_num} proposal fees are read from the node DB; configure ckb_db_path"
        ))
    })?;
    let consensus = consensus?;
    let (window, ratio) = (
        consensus.tx_proposal_window,
        consensus.proposer_reward_ratio,
    );
    let block_hash: [u8; 32] = header.hash.as_slice().try_into().map_err(|_| {
        ApiError::internal(format!(
            "block {block_num} hash in the store is {} bytes, not 32",
            header.hash.len()
        ))
    })?;
    let store = state.store.clone();
    let zones = state.proposal_zones.clone();
    let (fees, basis) = tokio::task::spawn_blocking(move || {
        read_proposal_fees(&node, &store, &zones, window, ratio, block_num, &header)
    })
    .await
    .map_err(|e| ApiError::internal(format!("block {block_num} proposal fees task: {e}")))??;
    // Everything this answer reads of the store has been read, in one view: the
    // request's view goes before the node is asked (READ-Q3 Q3-2: catch-up is
    // exclusive with pinned scopes, and a node that accepts the call and does
    // not answer held the whole API's view still).
    if let Some(Extension(view)) = read_view {
        view.release();
    }
    // The node's own figure, where both are of one chain: ckb computes a reward
    // over the blocks below the block that finalizes it, so when the store's
    // block at that height (read with the fees, in their view) is the node's
    // `finalized_at`, the two read the same window. A finalizing block the
    // store does not hold (not indexed yet, or a reorg the store has not caught
    // up with) is another view: not compared. The figure is the block detail's
    // kept answer where it is there (one kept answer, one key), else the
    // node's.
    let Some(store_finalizing) = basis.finalizing else {
        return ok(fees);
    };
    let finalizing = block_num + window.farthest() + 1;
    let kept = state
        .cache
        .get::<MiningRewardInfo>(&CacheKeys::mining_reward(&format!(
            "0x{}",
            hex::encode(block_hash)
        )))
        .await;
    let node = match kept {
        Some(info) => Some(kept_proposal_reward(&info).map_err(|detail| {
            ApiError::internal(format!(
                "block {block_num} proposal fees: the kept reward answer: {detail}"
            ))
        })?),
        None => fetch_block_economic_state(&state.node_rpc, &block_hash)
            .await?
            .map(|economic| (economic.finalized_at, economic.miner_reward.proposal)),
    };
    if let Some((finalized_at, proposal)) = node {
        if store_finalizing == finalized_at && proposal != basis.proposer_share {
            return Err(ApiError::internal(format!(
                "block {block_num} 0x{} proposal fees: the basis's proposer share {} \
                 ({ratio} of each of its {} fees, rounded down) is not the node's \
                 proposal reward {proposal} (get_block_economic_state, finalized at \
                 {finalizing} 0x{})",
                hex::encode(block_hash),
                basis.proposer_share,
                fees.transactions_count,
                hex::encode(finalized_at)
            )));
        }
    }
    ok(fees)
}

/// The block detail's kept reward answer as the proposal fees' check reads
/// it: the finalizing block's hash and the proposal part, shannons.
fn kept_proposal_reward(info: &MiningRewardInfo) -> Result<([u8; 32], u64), String> {
    let finalized_at = hex::decode(info.finalized_at.trim_start_matches("0x"))
        .ok()
        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
        .ok_or_else(|| format!("finalized_at {} is not a 32-byte hash", info.finalized_at))?;
    let proposal = info
        .breakdown
        .proposal
        .parse::<u64>()
        .map_err(|e| format!("proposal {} is not shannons: {e}", info.breakdown.proposal))?;
    Ok((finalized_at, proposal))
}

/// What [`read_proposal_fees`] read beside its answer, in the same view: the
/// sum of each counted fee's proposer share, shannons, and the hash of the
/// store's block that finalizes the reward, once the store holds it.
struct ProposalFeeBasis {
    proposer_share: u64,
    finalizing: Option<[u8; 32]>,
}

fn read_proposal_fees(
    node: &CkbChainReader,
    store: &ckbadger_store::CkbadgerStore,
    zones: &ProposalZoneCache,
    window: ProposalWindow,
    ratio: ProposerRewardRatio,
    block_num: i64,
    header: &ckbadger_store::CachedBlockHeader,
) -> Result<(ProposalFeesResponse, ProposalFeeBasis), ApiRouteError> {
    let context = format!(
        "block {block_num} 0x{} proposal fees",
        hex::encode(&header.hash)
    );
    let error = |detail: String| ApiError::internal(format!("{context}: {detail}"));
    let tip = store
        .get_sync_tip_block()
        .map_err(|e| error(e.to_string()))?
        .ok_or_else(|| error("indexed block exists without a canonical tip".into()))?
        .0;
    // The block's zone and what its proposals committed: the one resolver the proposal rows read
    // (READ-Q Q3); per id, the commitment CKB pays for counts toward this block's proposal reward
    // when this block's proposal is the earliest in its range (`committed_on` none).
    let zone = canonical_zone(node, store, zones, tip, block_num).map_err(error)?;
    let resolved = resolve_block_proposals(store, window, block_num, &zone, |n| {
        canonical_zone(node, store, zones, tip, n)
    })
    .map_err(error)?;
    let mut transactions = Vec::new();
    let mut total = 0u128;
    let mut proposer_share = 0u64;
    let mut committed_in = std::collections::BTreeSet::new();
    for (proposal, commitments) in zone.iter().zip(resolved) {
        // CKB pays at most one commitment an id ([`paid_commitment`]), and none when an
        // earlier proposer in its competing range proposed it first (block 1's own, for block 1)
        let Some(commitment) = paid_commitment(window, block_num, &commitments) else {
            continue;
        };
        {
            let (block, index) = (commitment.block_number, commitment.tx_index);
            let entry = store
                .get_tx_index(block, index)
                .map_err(|e| error(e.to_string()))?
                .ok_or_else(|| error(format!("tx index row {block}:{index} missing")))?;
            if entry.tx_hash != commitment.tx_hash {
                return Err(error(format!(
                    "tx index row {block}:{index} holds 0x{}, the hash map puts 0x{} there",
                    hex::encode(entry.tx_hash),
                    hex::encode(commitment.tx_hash)
                )));
            }
            let fee = u64::try_from(entry.fee).map_err(|_| {
                error(format!(
                    "tx 0x{} has negative fee {}",
                    hex::encode(commitment.tx_hash),
                    entry.fee
                ))
            })?;
            total = total
                .checked_add(u128::from(fee))
                .ok_or_else(|| error("fee sum overflow".into()))?;
            proposer_share = ratio
                .share(fee)
                .and_then(|share| {
                    proposer_share
                        .checked_add(share)
                        .ok_or_else(|| "proposer share sum overflows a CKB capacity".to_string())
                })
                .map_err(error)?;
            committed_in.insert(block);
            transactions.push(ProposalFeeTransaction {
                proposal_id: format_hash(&proposal.short_id),
                tx_hash: format_hash(&commitment.tx_hash),
                committed_in: block,
                fee: fee.to_string(),
                uncle: proposal.uncle.clone().map(|uncle| ProposalUncle {
                    number: uncle.number,
                    hash: format_hash(&uncle.hash),
                }),
            });
        }
    }
    let commit_range = window.commit_range(block_num);
    // The block that finalizes this block's reward, read here, in the fees' view.
    let finalizing_number = block_num + window.farthest() + 1;
    let finalizing = if tip >= finalizing_number {
        let header = store
            .get_block_header(finalizing_number)
            .map_err(|e| error(format!("block {finalizing_number} header read: {e}")))?
            .ok_or_else(|| {
                error(format!(
                    "no canonical header at block {finalizing_number} below tip {tip}"
                ))
            })?;
        Some(<[u8; 32]>::try_from(header.hash.as_slice()).map_err(|_| {
            error(format!(
                "block {finalizing_number} hash is {} bytes, not 32",
                header.hash.len()
            ))
        })?)
    } else {
        None
    };
    Ok((
        ProposalFeesResponse {
            number: block_num,
            hash: format_hash(&header.hash),
            commit_window: CommitWindowResponse {
                from: *commit_range.start(),
                to: *commit_range.end(),
            },
            complete: *commit_range.end() <= tip,
            fees: total.to_string(),
            transactions_count: transactions.len(),
            committed_in: committed_in.into_iter().collect(),
            transactions,
        },
        ProposalFeeBasis {
            proposer_share,
            finalizing,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cellbase_pays_names_the_indexed_target_or_fails() {
        let dir = tempfile::tempdir().unwrap();
        let store = ckbadger_store::CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let window = ProposalWindow::new(2, 10).unwrap();
        // Too close to genesis: nothing to pay, no header needed.
        assert!(cellbase_pays(&store, window, 11).unwrap().is_none());
        // A target below an indexed block that is not indexed is an error.
        let (_, error) = cellbase_pays(&store, window, 500).unwrap_err();
        assert!(
            error.0.message.contains("block 489") && error.0.message.contains("block 500"),
            "{}",
            error.0.message
        );
        let mut batch = ckbadger_store::StoreBatch::new(&store);
        batch.put_block_header(
            489,
            &ckbadger_store::CachedBlockHeader {
                hash: vec![0x48; 32],
                timestamp: 1,
                epoch_number: 1,
                epoch_index: 0,
                epoch_length: 1800,
                dao: vec![0; 32],
                transactions_count: 1,
                uncles_count: 0,
                proposals_count: 0,
                compact_target: 0,
                miner_lock_hash: None,
                cycles: None,
                chain_time_ms: 1,
            },
        );
        batch.commit().unwrap();
        let pays = cellbase_pays(&store, window, 500).unwrap().unwrap();
        assert_eq!(pays.number, 489);
        assert_eq!(pays.hash, format!("0x{}", "48".repeat(32)));
    }

    #[test]
    fn genesis_has_no_script_execution_even_for_non_cellbase_transactions() {
        let tx = ckbadger_store::TxIndexEntry {
            tx_hash: [0x11; 32],
            is_cellbase: false,
            timestamp: 0,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 100,
            cycles: None,
            semantic_tags: 0,
        };
        for cycles in [None, Some(0)] {
            let mut entry = tx.clone();
            entry.cycles = cycles;
            assert_eq!(
                resolve_block_cycles(0, None, &[(1, entry)]).unwrap(),
                (Some(0), BlockCyclesStatus::Complete)
            );
        }
        for cycles in [-1, 1] {
            let mut entry = tx.clone();
            entry.cycles = Some(cycles);
            let error = resolve_block_cycles(0, None, &[(1, entry)])
                .unwrap_err()
                .1
                 .0
                .message;
            assert!(error.contains("genesis"), "{error}");
            assert!(error.contains("tx 1"), "{error}");
        }
        let error = resolve_block_cycles(0, Some(1), &[(1, tx)])
            .unwrap_err()
            .1
             .0
            .message;
        assert!(error.contains("genesis"), "{error}");
    }

    fn test_metrics() -> BlockMetricsResponse {
        BlockMetricsResponse {
            max_block_bytes: 597_000,
            max_block_cycles: "3500000000".into(),
            miner_message_text: None,
            size: 640,
            size_without_uncle_proposals: 640,
            user_transactions_size: 0,
            overhead_size: 640,
            total_fees: "0".into(),
            cycles: Some("0".into()),
            cycles_status: BlockCyclesStatus::Complete,
            transaction_sizes: vec![100],
            confirmations: 1,
            parent_timestamp: None,
            raw_header: RawBlockHeaderResponse {
                epoch: "0x0".into(),
                dao: format!("0x{}", "00".repeat(32)),
                proposals_hash: format!("0x{}", "00".repeat(32)),
                extra_hash: format!("0x{}", "00".repeat(32)),
            },
            uncles: vec![],
        }
    }
    fn test_header_info() -> ckb_store_reader::BlockHeaderInfo {
        ckb_store_reader::BlockHeaderInfo {
            parent_hash: [0x11; 32],
            nonce: 0,
            transactions_root: [0x33; 32],
            version: 0,
        }
    }

    /// Regression: block responses must expose the header's real compact_target,
    /// exact difficulty, and proposals/uncles counts (previously hardcoded to 0).
    /// Vector: mainnet block 12,000,000 — compact_target 0x190df964, explorer
    /// difficulty 1320058941807520729.
    #[test]
    fn test_block_response_uses_real_header_fields() {
        let header = ckbadger_store::CachedBlockHeader {
            hash: vec![0x22; 32],
            timestamp: 1_705_733_626_764,
            epoch_number: 9128,
            epoch_index: 909,
            epoch_length: 1691,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 2,
            proposals_count: 3,
            compact_target: 0x190d_f964,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_705_733_626_764,
        };
        let resp = cached_header_to_block_response(
            12_000_000,
            header,
            Some(test_header_info()),
            BlockExtra {
                miner: None,
                mining_reward: None,
                mining_reward_tx_hash: None,
                hardfork_activation: None,
                metrics: test_metrics(),
                reward_breakdown: None,
                reward_paid_at_block: None,
                reward_finalizes_at: Some(11),
                cellbase_pays: None,
            },
        )
        .unwrap();
        assert_eq!(resp.compact_target, "0x190df964");
        assert_eq!(resp.difficulty, "1320058941807520729");
        assert_eq!(resp.proposals_count, 3);
        assert_eq!(resp.uncles_count, 2);
    }

    /// Regression: nonce is a numeric JSON-RPC quantity. Encoding the u128's
    /// little-endian memory bytes reverses the displayed value.
    #[test]
    fn test_block_response_formats_nonce_as_numeric_hex() {
        let header = ckbadger_store::CachedBlockHeader {
            hash: vec![0x22; 32],
            timestamp: 1_705_733_626_764,
            epoch_number: 9128,
            epoch_index: 909,
            epoch_length: 1691,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0x190d_f964,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_705_733_626_764,
        };
        let header_info = ckb_store_reader::BlockHeaderInfo {
            parent_hash: [0x11; 32],
            nonce: 0x8a4c_8eb5_1d72_599e_0000_0001_2028_0402_u128,
            transactions_root: [0x33; 32],
            version: 0,
        };

        let response = cached_header_to_block_response(
            20_008_000,
            header,
            Some(header_info),
            BlockExtra {
                miner: None,
                mining_reward: None,
                mining_reward_tx_hash: None,
                hardfork_activation: None,
                metrics: test_metrics(),
                reward_breakdown: None,
                reward_paid_at_block: None,
                reward_finalizes_at: Some(11),
                cellbase_pays: None,
            },
        )
        .unwrap();

        assert_eq!(response.nonce, "0x8a4c8eb51d72599e0000000120280402");
    }

    #[test]
    fn invalid_cached_block_timestamp_is_an_error() {
        let header = ckbadger_store::CachedBlockHeader {
            hash: vec![0x22; 32],
            timestamp: i64::MAX,
            epoch_number: 1,
            epoch_index: 0,
            epoch_length: 100,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0x190d_f964,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: i64::MAX,
        };
        let error = cached_header_to_block_response(
            42,
            header,
            Some(test_header_info()),
            BlockExtra {
                miner: None,
                mining_reward: None,
                mining_reward_tx_hash: None,
                hardfork_activation: None,
                metrics: test_metrics(),
                reward_breakdown: None,
                reward_paid_at_block: None,
                reward_finalizes_at: Some(11),
                cellbase_pays: None,
            },
        )
        .unwrap_err();
        assert!(error.1 .0.message.contains("cached block 42"));
        assert!(error.1 .0.message.contains("invalid timestamp"));
    }

    /// Convert compact target to difficulty string (in human-readable format like "1.49 EH")
    fn compact_target_to_difficulty(compact: u32) -> String {
        let exponent = compact >> 24;
        let mantissa = compact & 0x00ff_ffff;

        if exponent <= 3 {
            let target = mantissa >> (8 * (3 - exponent));
            if target == 0 {
                return "0".to_string();
            }
            format!("{}", u64::MAX / target as u64)
        } else {
            let shift = 8 * (exponent - 3);
            if shift >= 256 {
                return "0".to_string();
            }

            let effective_bits = 256 - shift;
            if effective_bits > 64 {
                let excess_bits = effective_bits - 64;
                let base_difficulty = (1u128 << 64) / mantissa as u128;
                let difficulty = base_difficulty << excess_bits.min(64);

                if difficulty >= 1_000_000_000_000_000_000 {
                    format!("{:.2} EH", difficulty as f64 / 1e18)
                } else if difficulty >= 1_000_000_000_000_000 {
                    format!("{:.2} PH", difficulty as f64 / 1e15)
                } else if difficulty >= 1_000_000_000_000 {
                    format!("{:.2} TH", difficulty as f64 / 1e12)
                } else {
                    format!("{}", difficulty)
                }
            } else {
                let difficulty = (1u64 << effective_bits) / mantissa as u64;
                format!("{}", difficulty)
            }
        }
    }

    #[test]
    fn test_compact_target_to_difficulty_zero() {
        assert_eq!(compact_target_to_difficulty(0), "0");
    }

    #[test]
    fn test_compact_target_to_difficulty_small_exponent() {
        // exponent=3, mantissa=0x010000 -> target=0x010000 >> 0 = 65536
        let result = compact_target_to_difficulty(0x03010000);
        // difficulty = u64::MAX / 65536
        let expected = (u64::MAX / 65536).to_string();
        assert_eq!(result, expected);
    }

    #[test]
    fn test_compact_target_to_difficulty_large_shift() {
        // Shift >= 256 should return "0"
        let result = compact_target_to_difficulty(0xFF010000);
        assert_eq!(result, "0");
    }

    #[test]
    fn test_block_response_serialization() {
        let response = BlockResponse {
            number: 100,
            hash: "0xabc".to_string(),
            parent_hash: "0xdef".to_string(),
            timestamp: "2024-01-01T00:00:00Z".to_string(),
            transactions_count: 5,
            proposals_count: 2,
            uncles_count: 0,
            epoch: "10/1800".to_string(),
            epoch_number: 50,
            epoch_index: 10,
            epoch_length: 1800,
            difficulty: "1.23 EH".to_string(),
            nonce: "0x0".to_string(),
            transactions_root: "0x".to_string(),
            miner_address: None,
            miner_message: None,
            miner_pool: None,
            mining_reward: None,
            mining_reward_tx_hash: None,
            hardfork_activation: None,
            compact_target: "0x0".to_string(),
            version: 0,
            metrics: test_metrics(),
            reward_breakdown: None,
            reward_paid_at_block: None,
            reward_finalizes_at: Some(111),
            cellbase_pays: None,
        };

        let json = serde_json::to_value(&response).unwrap();
        assert_eq!(json["number"], 100);
        assert_eq!(json["transactionsCount"], 5);
        assert_eq!(json["epochNumber"], 50);
    }

    #[test]
    fn test_list_params_defaults() {
        let params: ListParams = serde_json::from_str("{}").unwrap();
        assert_eq!(params.limit, 50);
        assert!(params.cursor.is_none());
    }

    #[test]
    fn test_block_fee_stats_response_serialization() {
        let resp = BlockFeeStatsResponse {
            block_number: 100,
            total_size: 5000,
            total_cycles: Some(1000000),
            avg_fee_rate: Some("1.50".to_string()),
            min_fee_rate: Some("0.50".to_string()),
            max_fee_rate: Some("3.00".to_string()),
            transaction_count: 10,
            cycles_pending: false,
            cycles_status: BlockCyclesStatus::Complete,
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["blockNumber"], 100);
        assert_eq!(json["transactionCount"], 10);
        assert_eq!(json["cyclesPending"], false);
    }

    #[test]
    fn test_block_fee_stats_cycles_pending_serialization() {
        let resp = BlockFeeStatsResponse {
            block_number: 200,
            total_size: 3000,
            total_cycles: None,
            avg_fee_rate: None,
            min_fee_rate: None,
            max_fee_rate: None,
            transaction_count: 5,
            cycles_pending: true,
            cycles_status: BlockCyclesStatus::Pending,
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["cyclesPending"], true);
        assert!(json["avgFeeRate"].is_null());
        assert!(json["minFeeRate"].is_null());
        assert!(json["maxFeeRate"].is_null());

        // Deserialize without cyclesPending field should default to false
        let without_pending = r#"{"blockNumber":300,"totalSize":100,"totalCycles":50,"avgFeeRate":"1.00","minFeeRate":"0.50","maxFeeRate":"1.50","transactionCount":2,"cyclesStatus":"complete"}"#;
        let deserialized: BlockFeeStatsResponse = serde_json::from_str(without_pending).unwrap();
        assert!(!deserialized.cycles_pending);
    }

    #[test]
    fn test_parse_hex_u128() {
        assert_eq!(parse_hex_u128("0x0", "test").unwrap(), 0);
        assert_eq!(parse_hex_u128("0xa", "test").unwrap(), 10);
        assert_eq!(parse_hex_u128("0xff", "test").unwrap(), 255);
        assert_eq!(parse_hex_u128("ff", "test").unwrap(), 255);
    }

    #[test]
    fn test_parse_hex_u128_invalid() {
        let result = parse_hex_u128("0xZZZZ", "bad_field");
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(
            err.contains("bad_field"),
            "error should name the field: {}",
            err
        );
        assert!(
            err.contains("0xZZZZ"),
            "error should include the value: {}",
            err
        );
    }
}
