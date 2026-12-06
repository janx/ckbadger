use axum::{
    extract::{Path, Query, State},
    routing::{get, post},
    Extension, Json, Router,
};
use ckb_store_reader::RpcTransactionView;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::time::Instant;

use crate::consensus::ProposalWindow;
use crate::cycles::{cycles_replay_paused_by_deep_fork, CyclesStatus, CyclesStatusResponse};
use crate::response::{
    default_limit, encode_cursor, hash_type_to_str, ok, ApiError, ApiResult, ApiRouteError,
    CursorPaginatedResponse, ScriptResponse,
};
use crate::routes::identities::{dotcell_record_response, DotCellRecordResponse};
use crate::routes::proposal_window::{
    block_proposal_zone, cellbase_reward_target, earliest_proposal_in_window, ZoneProposal,
};
use crate::routes::tx_lookup::{fetch_transaction_lookup, pending_transaction_resource_error};
use crate::utils::{
    address::encode_lock_address, parse_hash32, parse_optional_block_tx_cursor,
    validate_block_number,
};
use crate::{AppState, RequestReadView, RequestWait};
use ckbadger_store::{ResolvedTx, TxActions};
use tracing::instrument;

/// Transactions of one block whose actions a filtered block page reads with
/// one `activities` multi_get.
const BLOCK_FILTER_CHUNK: usize = 128;

/// (block_number, tx_hash, tx_index, tx_index_entry, block_hash)
type TxListEntry = (i64, Vec<u8>, i32, ckbadger_store::TxIndexEntry);
type TxIoBundle = (
    Vec<TransactionInputResponse>,
    Vec<TransactionOutputResponse>,
    u128,
    u128,
    u128,
    u128,
    Vec<String>,
    bool,
    Vec<DotCellNameWitnessResponse>,
);

#[derive(Debug, Clone)]
struct PendingTxIoBundle {
    inputs: Vec<TransactionInputResponse>,
    outputs: Vec<TransactionOutputResponse>,
    inputs_capacity: u128,
    outputs_capacity: u128,
    inputs_used_capacity: u128,
    outputs_used_capacity: u128,
    fee: u128,
    witnesses: Vec<String>,
    witnesses_available: bool,
    dotcell_names: Vec<DotCellNameWitnessResponse>,
}

/// A transaction's size as CKB counts it: the molecule size plus the 4-byte
/// offset slot the transaction occupies in the block's transactions table.
///
/// This is the size the node's tx-pool, wallets, and the official explorer all
/// report, and it is the fee-rate denominator. The API serves it as `txSize` /
/// `size` so that the size and the fee rate in one response are reproducible
/// from each other — reporting the bare molecule size while dividing by this
/// one made `fee / txSize` disagree with the served `feeRate`.
///
/// The store keeps molecule sizes; conversion happens once, here, at the
/// response boundary.
pub(crate) fn tx_serialized_size_in_block(molecule_size: i32) -> i32 {
    molecule_size
        .checked_add(4)
        .unwrap_or_else(|| panic!("transaction molecule size overflows i32: {molecule_size}"))
}

/// Fee rate in shannons per 1000 bytes, floored, over the same size the API
/// serves as `txSize`. Single definition for every fee rate the API returns
/// (transaction detail, pending detail, block fee-stats).
pub(crate) fn tx_fee_rate(fee: u128, size_in_block: i32) -> String {
    tx_fee_rate_value(fee, size_in_block).to_string()
}

/// [`tx_fee_rate`] as a number, for callers that order by it.
pub(crate) fn tx_fee_rate_value(fee: u128, size_in_block: i32) -> u128 {
    let denominator = u128::try_from(size_in_block).unwrap_or_else(|_| {
        panic!("fee-rate call sites guard size_in_block > 0, got {size_in_block}")
    });
    fee * 1000 / denominator
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/transactions", get(list_transactions))
        .route(
            "/transactions/pool",
            get(super::pool_transactions::list_pool_transactions),
        )
        .route("/transactions/{hash}", get(get_transaction))
        .route("/transactions/{hash}/detail", get(get_transaction_detail))
        .route("/transactions/{hash}/cell-deps", get(get_cell_deps))
        .route("/transactions/{hash}/cycles", get(get_cycles_status))
        .route(
            "/transactions/{hash}/lifecycle",
            get(get_transaction_lifecycle),
        )
        .route(
            "/transactions/{hash}/calculate-cycles",
            post(trigger_cycles_calculation),
        )
}

#[derive(Debug, Deserialize)]
pub struct ListParams {
    #[serde(default = "default_limit")]
    limit: i64,
    block_number: Option<i64>,
    cursor: Option<String>,
    activity_type: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionResponse {
    /// Sum of positive participant CKB deltas; cellbase excluded.
    pub value: String,
    pub output_capacity: String,
    pub activity: Option<super::activities::GlobalActivityResponse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal_origin: Option<ProposalOrigin>,
    pub hash: String,
    pub block_number: i64,
    pub block_hash: String,
    pub index: i32,
    pub inputs_count: i32,
    pub outputs_count: i32,
    pub fee: String,
    pub tx_size: Option<i32>,
    pub cycles: Option<i64>,
    pub cycles_status: String,
    pub is_cellbase: bool,
    pub timestamp: String,
    /// For a cellbase, the block whose reward it pays, `{ number, hash }`
    /// (TX-23 / TX-25 / R-6a): the block page's `cellbasePays`, read by the
    /// same [`super::blocks::cellbase_pays`]; `null` for every other
    /// transaction and for cellbases too close to genesis to pay any reward.
    pub pays: Option<super::blocks::BlockRefResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalOrigin {
    pub block_number: i64,
    pub distance: i64,
    pub uncle: Option<ProposalOriginUncle>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalOriginUncle {
    pub number: i64,
    pub hash: String,
}

/// Where a committed transaction's cycles stand, from the store's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TxCyclesStatus {
    Done,
    Pending,
    /// The replay failed (`-1`); it will not be retried on its own.
    Failed,
}

/// The single reading of a stored `cycles` value.
pub(crate) fn tx_cycles_status(cycles: Option<i64>) -> TxCyclesStatus {
    match cycles {
        Some(c) if c > 0 => TxCyclesStatus::Done,
        Some(-1) => TxCyclesStatus::Failed,
        _ => TxCyclesStatus::Pending,
    }
}

pub(crate) fn display_cycles(
    cycles: Option<i64>,
    execution_exempt: bool,
    tx_hash: &[u8],
) -> Result<(Option<i64>, String), ApiRouteError> {
    if cycles.is_some_and(|cycles| cycles < -1) {
        return Err(ApiError::internal(format!(
            "invalid stored cycles {cycles:?} for transaction 0x{}",
            hex::encode(tx_hash)
        )));
    }
    if execution_exempt {
        if cycles.is_some_and(|value| value != 0) {
            return Err(ApiError::internal(format!(
                "execution-exempt transaction 0x{} has nonzero stored cycles {cycles:?}",
                hex::encode(tx_hash)
            )));
        }
        return Ok((Some(0), "complete".into()));
    }
    Ok(match tx_cycles_status(cycles) {
        TxCyclesStatus::Done => (cycles, "complete".into()),
        TxCyclesStatus::Failed => (None, "failed".into()),
        TxCyclesStatus::Pending => (None, "pending".into()),
    })
}

fn required_tx_block_hash(state: &AppState, block_number: i64) -> Result<Vec<u8>, ApiRouteError> {
    state
        .store
        .get_block_header(block_number)
        .map_err(|error| {
            ApiError::internal(format!(
                "transaction block {block_number} header read: {error}"
            ))
        })?
        .map(|header| header.hash)
        .ok_or_else(|| {
            ApiError::internal(format!(
                "transaction block {block_number} is missing its indexed header"
            ))
        })
}

fn required_tx_timestamp(
    timestamp_ms: i64,
    block_number: i64,
    tx_index: i32,
) -> Result<String, ApiRouteError> {
    chrono::DateTime::from_timestamp_millis(timestamp_ms)
        .map(|timestamp| timestamp.to_rfc3339())
        .ok_or_else(|| {
            ApiError::internal(format!(
            "transaction block={block_number} index={tx_index} has invalid timestamp {timestamp_ms}"
        ))
        })
}

/// The responses of a page of resolved transactions: their `TxActions` read
/// with one `activities` multi_get ([`ckbadger_store::CkbadgerStore::tx_actions_of`]),
/// then one [`transaction_response`] a row.
pub(crate) fn transaction_responses(
    state: &AppState,
    txs: &[ResolvedTx<'_>],
    window: Option<ProposalWindow>,
    reward_window: Option<ProposalWindow>,
) -> Result<Vec<TransactionResponse>, ApiRouteError> {
    let actions = state
        .store
        .tx_actions_of(txs)
        .map_err(|error| ApiError::internal(format!("transaction page actions: {error:#}")))?;
    txs.iter()
        .zip(&actions)
        .map(|(tx, actions)| {
            transaction_response(state, *tx, actions.as_ref(), window, reward_window)
        })
        .collect()
}

/// One transaction row. `actions` is the transaction's `TxActions` (a page
/// reads them at once, [`transaction_responses`]): present exactly when the
/// transaction is not a cellbase. `reward_window` is the consensus proposal
/// window, which a cellbase row needs for its `pays`; a cellbase row without
/// it is an error, never a `null`.
pub(crate) fn transaction_response(
    state: &AppState,
    tx: ResolvedTx<'_>,
    actions: Option<&TxActions>,
    window: Option<ProposalWindow>,
    reward_window: Option<ProposalWindow>,
) -> Result<TransactionResponse, ApiRouteError> {
    let ResolvedTx {
        block_number: block,
        tx_index: index,
        entry,
        block_hash,
    } = tx;
    let (value, activity) = match (entry.is_cellbase, actions) {
        (true, None) => ("0".into(), None),
        (false, Some(actions)) => {
            let activity = super::activities::build_global_activity_response(
                &state.store,
                &state.ckb_network,
                actions,
                super::activities::Draw::Row,
                &mut crate::utils::ScriptNamer::new(&state.store),
                &mut std::collections::HashMap::new(),
            )
            .map_err(|error| ApiError::internal(error.to_string()))?;
            (actions.ckb_moved().to_string(), Some(activity))
        }
        (is_cellbase, actions) => {
            return Err(ApiError::internal(format!(
                "transaction block={block} index={index} tx=0x{}: a {} transaction {} actions",
                hex::encode(entry.tx_hash),
                if is_cellbase {
                    "cellbase"
                } else {
                    "non-cellbase"
                },
                if actions.is_some() { "with" } else { "without" }
            )))
        }
    };
    // One batched read of every output payload, not one point read each.
    let payloads = state
        .append_only_store
        .get_tx_output_payloads(&entry.tx_hash, entry.outputs_count)
        .map_err(|error| ApiError::internal(error.to_string()))?;
    let mut output_capacity = 0u128;
    for (output, cell) in payloads.into_iter().enumerate() {
        let cell = cell.ok_or_else(|| {
            ApiError::internal(format!(
                "missing canonical output payload 0x{}:{output}",
                hex::encode(entry.tx_hash)
            ))
        })?;
        let capacity = u128::try_from(cell.capacity)
            .map_err(|_| ApiError::internal("negative output capacity"))?;
        output_capacity = output_capacity
            .checked_add(capacity)
            .ok_or_else(|| ApiError::internal("output capacity overflow"))?;
    }
    let proposal_origin = if entry.is_cellbase || block == 0 {
        None
    } else if let Some(window) = window {
        let reader = state.ckb_store.as_ref().ok_or_else(|| {
            ApiError::internal("block transaction proposal origin requires CKB RocksDB reader")
        })?;
        let hit = find_proposal_window_hit(&state.store, reader, window, block, &entry.tx_hash)?
            .ok_or_else(|| ApiError::internal(format!("committed transaction 0x{} at block {block} has no proposal in consensus window", hex::encode(entry.tx_hash))))?;
        Some(ProposalOrigin {
            block_number: hit.block_number,
            distance: block - hit.block_number,
            uncle: hit.uncle.map(|(number, hash)| ProposalOriginUncle {
                number,
                hash: format!("0x{}", hex::encode(hash)),
            }),
        })
    } else {
        None
    };
    let (cycles, cycles_status) = display_cycles(
        entry.cycles,
        entry.is_cellbase || block == 0,
        &entry.tx_hash,
    )?;
    let pays = if entry.is_cellbase {
        let window = reward_window.ok_or_else(|| {
            ApiError::internal(format!(
                "cellbase row 0x{} at block {block} was built without the consensus window \
                 its `pays` needs",
                hex::encode(entry.tx_hash)
            ))
        })?;
        super::blocks::cellbase_pays(&state.store, window, block)?
    } else {
        None
    };
    Ok(TransactionResponse {
        pays,
        value,
        activity,
        output_capacity: output_capacity.to_string(),
        proposal_origin,
        hash: format!("0x{}", hex::encode(entry.tx_hash)),
        block_number: block,
        block_hash: format!("0x{}", hex::encode(block_hash)),
        index,
        inputs_count: i32::from(entry.inputs_count),
        outputs_count: i32::from(entry.outputs_count),
        fee: entry.fee.to_string(),
        tx_size: Some(tx_serialized_size_in_block(entry.tx_size)),
        cycles,
        cycles_status,
        is_cellbase: entry.is_cellbase,
        timestamp: required_tx_timestamp(entry.timestamp, block, index)?,
    })
}

/// The kinds `/transactions` and `/transactions/pool` list by: every global
/// activity bucket (the classification the daily kind counts use, so each kind
/// a page names lists what its count counts), `user` (every transaction but the
/// cellbase: the kinds together) and `cellbase`.
pub(crate) fn transaction_activity_filter(
    filter: Option<&str>,
) -> Result<Option<&str>, ApiRouteError> {
    match filter {
        None | Some("") | Some("all") => Ok(None),
        Some(
            value @ ("user" | "ckb" | "script" | "cellbase" | "dao" | "token" | "object"
            | "identity" | "protocol"),
        ) => Ok(Some(value)),
        Some(value) => Err(ApiError::bad_request(format!(
            "invalid activity_type '{value}'; expected user, ckb, script, cellbase, dao, token, \
             object, identity, or protocol"
        ))),
    }
}

/// The user transactions, every committed transaction but the cellbase, newest first, strictly
/// older than `cursor`: exactly the `activities` rows (which hold no cellbase), each with its
/// `tx_index` entry. One `activities` walk, then one `tx_index` read for the page.
fn list_user_transactions_page(
    store: &ckbadger_store::CkbadgerStore,
    limit: usize,
    cursor: Option<(i64, i32)>,
) -> anyhow::Result<Vec<(TxListEntry, Option<TxActions>)>> {
    let (rows, entries): (Vec<TxActions>, Vec<_>) = store
        .list_tx_actions_recent_with_entries(limit, cursor)?
        .into_iter()
        .unzip();
    ckbadger_store::ensure_no_cellbase_activity(&rows)?;
    Ok(rows
        .into_iter()
        .zip(entries)
        .map(|(actions, entry)| {
            (
                (
                    actions.block_number,
                    actions.block_hash.clone(),
                    actions.tx_index,
                    entry,
                ),
                Some(actions),
            )
        })
        .collect())
}

/// Cellbase has no persisted TxActions row: scan the existing canonical index.
fn list_canonical_cellbase_page(
    store: &ckbadger_store::CkbadgerStore,
    limit: usize,
    cursor: Option<(i64, i32)>,
) -> anyhow::Result<Vec<TxListEntry>> {
    let mut from = Some(cursor.map(|(block, _)| block).unwrap_or(i64::MAX));
    let mut rows = Vec::with_capacity(limit);
    while let Some(block_cursor) = from {
        let blocks = store.list_blocks_desc(Some(block_cursor), 128)?;
        if blocks.is_empty() {
            break;
        }
        for (block, header) in &blocks {
            if cursor
                .is_some_and(|(last_block, last_index)| *block == last_block && last_index == 0)
            {
                continue;
            }
            // Consensus fixes cellbase at position zero; do not scan every
            // transaction in a block to discover the same position again.
            let entry = store.get_tx_index(*block, 0)?.ok_or_else(|| {
                anyhow::anyhow!("canonical block {block} lacks its cellbase transaction index")
            })?;
            anyhow::ensure!(
                entry.is_cellbase,
                "canonical block {block} transaction zero is not cellbase"
            );
            anyhow::ensure!(
                store.get_tx_location(&entry.tx_hash)? == Some((*block, 0)),
                "cellbase canonical location mismatch at {block}:0"
            );
            rows.push((*block, header.hash.clone(), 0, entry));
            if rows.len() == limit {
                return Ok(rows);
            }
        }
        let last_block = blocks.last().expect("nonempty block chunk").0;
        from = if last_block == 0 {
            None
        } else {
            Some(last_block - 1)
        };
    }
    Ok(rows)
}

async fn list_transactions(
    State(state): State<Arc<AppState>>,
    Query(params): Query<ListParams>,
) -> ApiResult<CursorPaginatedResponse<TransactionResponse>> {
    let limit = params.limit.clamp(1, 100);
    let activity_filter =
        transaction_activity_filter(params.activity_type.as_deref())?.map(str::to_owned);
    // Cellbase rows name the block whose reward they pay (`pays`).
    let reward_window = state.consensus().await?.tx_proposal_window;

    // Validate before any store access: `get_block_header` encodes the number
    // into a store key, and a negative one trips an assert that aborts the
    // process under `panic = "abort"`.
    let block_number = params
        .block_number
        .map(|bn| validate_block_number(bn, "block_number"))
        .transpose()?;

    if block_number.is_none() {
        if let Some(filter) = activity_filter.clone() {
            let cursor = parse_optional_block_tx_cursor(params.cursor.as_deref(), "cursor")?;
            let store = state.store.clone();
            type FilteredRow = (TxListEntry, Option<TxActions>);
            let rows = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<FilteredRow>> {
                if filter == "cellbase" {
                    return Ok(
                        list_canonical_cellbase_page(&store, limit as usize + 1, cursor)?
                            .into_iter()
                            .map(|row| (row, None))
                            .collect(),
                    );
                }
                if filter == "user" {
                    return list_user_transactions_page(&store, limit as usize + 1, cursor);
                }
                let bucket =
                    ckbadger_store::GlobalBucket::from_filter(&filter).ok_or_else(|| {
                        anyhow::anyhow!("transaction filter '{filter}' names no activity bucket")
                    })?;
                // The rows come completed (block hash included) with the
                // `tx_index` entries their completion read.
                Ok(store
                    .list_tx_actions_page_by_bucket_with_entries(
                        bucket,
                        cursor,
                        limit as usize + 1,
                    )?
                    .into_iter()
                    .map(|(actions, entry)| {
                        (
                            (
                                actions.block_number,
                                actions.block_hash.clone(),
                                actions.tx_index,
                                entry,
                            ),
                            Some(actions),
                        )
                    })
                    .collect())
            })
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(e.to_string()))?;
            let has_more = rows.len() > limit as usize;
            let page: Vec<_> = rows.into_iter().take(limit as usize).collect();
            let next_cursor = if has_more {
                page.last()
                    .map(|((block, _, index, _), _)| encode_cursor(*block, *index))
            } else {
                None
            };
            let rows = page
                .iter()
                .map(|((block, hash, index, entry), actions)| {
                    transaction_response(
                        &state,
                        ResolvedTx {
                            block_number: *block,
                            tx_index: *index,
                            entry,
                            block_hash: hash,
                        },
                        actions.as_ref(),
                        None,
                        Some(reward_window),
                    )
                })
                .collect::<Result<_, _>>()?;
            return ok(CursorPaginatedResponse::without_total(
                rows,
                limit,
                next_cursor,
            ));
        }
    }

    let count_store = state.store.clone();
    let (total, selected_block_hash) =
        tokio::task::spawn_blocking(move || -> Result<(i64, Option<Vec<u8>>), ApiRouteError> {
            Ok(if let Some(block_number) = block_number {
                match count_store
                    .get_block_header(block_number)
                    .map_err(|error| {
                        ApiError::internal(format!("block {block_number} header read: {error}"))
                    })? {
                    Some(header) => (i64::from(header.transactions_count), Some(header.hash)),
                    None => {
                        let has_index = !count_store
                            .list_block_txs_after(block_number, -1, 1)
                            .map_err(|error| {
                                ApiError::internal(format!(
                                    "block {block_number} transaction index read: {error}"
                                ))
                            })?
                            .is_empty();
                        if has_index {
                            return Err(ApiError::internal(format!(
                                "block {block_number} transaction index exists without header"
                            )));
                        }
                        return Err(ApiError::not_found(format!(
                            "block {block_number} not found"
                        )));
                    }
                }
            } else {
                (
                    count_store
                        .get_sync_status()
                        .map_err(|e| ApiError::internal(format!("sync status unavailable: {}", e)))?
                        .total_transactions,
                    None,
                )
            })
        })
        .await
        .map_err(|error| ApiError::internal(format!("transaction count task: {error}")))??;

    let store = state.store.clone();

    if let Some(block_number) = block_number {
        // List transactions for a specific block (ascending order)
        let cursor = parse_optional_block_tx_cursor(params.cursor.as_deref(), "cursor")?;
        // Cursor is the tx_idx of the last item on the previous page.
        // We want txs AFTER that index. Use -1 for first page (returns from idx 0).
        let after_tx_idx = cursor.map(|(_, idx)| idx).unwrap_or(-1);
        let fetch_limit = (limit + 1) as usize;

        // The rows carry their proposal evidence, which needs the node's
        // store: without it the page cannot be served, so nothing is read.
        if state.ckb_store.is_none() {
            return Err(ApiError::internal(
                "block transaction evidence requires CKB RocksDB reader",
            ));
        }
        let block_hash = selected_block_hash.expect("block filter established header");
        let store_c = store.clone();
        let filter = activity_filter.clone();
        let hash_c = block_hash.clone();
        let page_txs = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let txs = if filter.is_some() {
                store_c
                    .list_block_txs(block_number)?
                    .into_iter()
                    .filter(|(index, _)| *index > after_tx_idx)
                    .collect::<Vec<_>>()
            } else {
                store_c.list_block_txs_after(block_number, after_tx_idx, fetch_limit)?
            };
            // The actions of BLOCK_FILTER_CHUNK transactions at a time, one
            // `activities` read each: a filter scans until it has a page.
            let mut rows = Vec::with_capacity(fetch_limit);
            for chunk in txs.chunks(BLOCK_FILTER_CHUNK) {
                let page: Vec<ResolvedTx<'_>> = chunk
                    .iter()
                    .map(|(index, entry)| ResolvedTx {
                        block_number,
                        tx_index: *index,
                        entry,
                        block_hash: &hash_c,
                    })
                    .collect();
                let actions = store_c.tx_actions_of(&page)?;
                for ((index, entry), actions) in chunk.iter().zip(actions) {
                    let matches = match (&filter, &actions) {
                        (None, _) => true,
                        (Some(filter), None) => filter == "cellbase",
                        (Some(filter), Some(actions)) => {
                            super::activities::matches_global_activity_filter(
                                actions,
                                Some(filter.as_str()),
                            )
                        }
                    };
                    if matches {
                        rows.push((*index, entry.clone(), actions));
                    }
                    if rows.len() == fetch_limit {
                        return Ok(rows);
                    }
                }
            }
            Ok(rows)
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;

        let has_more = page_txs.len() as i64 > limit;
        let page: Vec<_> = page_txs.into_iter().take(limit as usize).collect();

        let next_cursor = if has_more {
            page.last()
                .map(|(tx_idx, _, _)| encode_cursor(block_number, *tx_idx))
        } else {
            None
        };

        let window = state.consensus().await?.tx_proposal_window;
        let txs: Vec<TransactionResponse> = page
            .iter()
            .map(|(tx_idx, entry, actions)| -> Result<_, ApiRouteError> {
                transaction_response(
                    &state,
                    ResolvedTx {
                        block_number,
                        tx_index: *tx_idx,
                        entry,
                        block_hash: &block_hash,
                    },
                    actions.as_ref(),
                    Some(window),
                    Some(window),
                )
            })
            .collect::<Result<_, _>>()?;

        ok(if activity_filter.is_some() {
            CursorPaginatedResponse::without_total(txs, limit, next_cursor)
        } else {
            CursorPaginatedResponse::new(txs, total, limit, next_cursor)
        })
    } else {
        // List latest transactions (DESC order across blocks)
        let cursor = parse_optional_block_tx_cursor(params.cursor.as_deref(), "cursor")?;
        let (cursor_block, cursor_index) = cursor.unwrap_or((i64::MAX, i32::MAX));

        let store_c = store.clone();
        let fetch_limit = (limit + 1) as usize;

        let txs_result =
            tokio::task::spawn_blocking(move || -> Result<Vec<TxListEntry>, anyhow::Error> {
                let mut results = Vec::with_capacity(fetch_limit);
                // Fetch blocks in small batches to avoid loading many more blocks than needed.
                // Most blocks have 1-3 transactions, so fetch_limit blocks is usually enough.
                let block_batch_size = fetch_limit.max(4);
                let mut next_block_cursor = Some(cursor_block);

                while results.len() < fetch_limit {
                    let from_block = match next_block_cursor {
                        Some(b) => b,
                        None => break, // no more blocks
                    };
                    let blocks =
                        store_c.list_blocks_desc(Some(from_block), block_batch_size + 1)?;
                    if blocks.is_empty() {
                        break;
                    }

                    // Determine next cursor for the next batch (if we need more blocks)
                    next_block_cursor = if blocks.len() > block_batch_size {
                        blocks.last().map(|(bn, _)| *bn)
                    } else {
                        None
                    };

                    for (block_num, header) in &blocks {
                        // For the cursor block, only fetch txs before the cursor index
                        let block_txs = if *block_num == cursor_block {
                            store_c.list_block_txs_before(*block_num, cursor_index, fetch_limit)?
                        } else {
                            store_c.list_block_txs(*block_num)?
                        };
                        for (tx_idx, entry) in block_txs.into_iter().rev() {
                            results.push((*block_num, header.hash.clone(), tx_idx, entry));
                            if results.len() >= fetch_limit {
                                break;
                            }
                        }
                        if results.len() >= fetch_limit {
                            break;
                        }
                    }
                }
                Ok(results)
            })
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(e.to_string()))?;

        let has_more = txs_result.len() as i64 > limit;
        let page: Vec<_> = txs_result.into_iter().take(limit as usize).collect();

        let next_cursor = if has_more {
            page.last()
                .map(|(block_num, _, tx_idx, _)| encode_cursor(*block_num, *tx_idx))
        } else {
            None
        };

        let resolved: Vec<ResolvedTx<'_>> = page
            .iter()
            .map(|(block_num, block_hash, tx_idx, entry)| ResolvedTx {
                block_number: *block_num,
                tx_index: *tx_idx,
                entry,
                block_hash,
            })
            .collect();
        let txs = transaction_responses(&state, &resolved, None, Some(reward_window))?;

        ok(CursorPaginatedResponse::new(txs, total, limit, next_cursor))
    }
}

#[instrument(skip(state), level = "debug")]
async fn get_transaction(
    State(state): State<Arc<AppState>>,
    Path(hash): Path<String>,
) -> ApiResult<TransactionResponse> {
    let hash_bytes = parse_hash32(&hash, "transaction hash")?;
    // Asked before the first store read: the consensus parameters' first load
    // asks the node with no view pinned (`crate::ask_node`), and the view
    // pinned after it is the one every store read below shares. The outcome is
    // kept for where it is used: a transaction the store lacks answers without
    // it, as before.
    let reward_window = state
        .consensus()
        .await
        .map(|consensus| consensus.tx_proposal_window);

    let store = state.store.clone();
    let hash_c = hash_bytes.clone();
    let tx_result = tokio::task::spawn_blocking(move || store.get_tx_by_hash(&hash_c))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;

    match tx_result {
        Some((block_num, tx_idx, entry)) => {
            let block_hash = required_tx_block_hash(&state, block_num)?;
            let reward_window = reward_window?;
            let tx = ResolvedTx {
                block_number: block_num,
                tx_index: tx_idx,
                entry: &entry,
                block_hash: &block_hash,
            };
            let mut rows = transaction_responses(&state, &[tx], None, Some(reward_window))?;
            ok(rows.pop().expect("one transaction, one response"))
        }
        None => {
            let ckb_block_number =
                lookup_tx_block_number_in_ckb_store(state.ckb_store.as_ref(), &hash_bytes)?;
            Err(missing_tx_lookup_error(&hash_bytes, ckb_block_number))
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionInputResponse {
    pub previous_output: Option<PreviousOutput>,
    pub since: String,
    pub capacity: Option<String>,
    /// Exact occupied bytes, matching output commonKnowledgeSize.
    #[serde(rename = "commonKnowledgeSize")]
    pub used_capacity: Option<String>,
    pub lock: Option<ScriptResponse>,
    pub r#type: Option<ScriptResponse>,
    /// The spent cell's owner address (every lock has one); `null` only for
    /// the cellbase's null input, which spends no cell.
    pub address: Option<String>,
    pub cell_type: Option<String>,
    pub display: Option<super::transaction_cells::CellDisplay>,
    /// The lock's args decoded by its family's layout (TX-20); `null` for a
    /// lock family without a known layout, for args that do not fit it, and
    /// for the cellbase's null input.
    pub lock_args_decoded: Option<serde_json::Value>,
    /// Why `lockArgsDecoded` is null although the lock's registry entry
    /// declares an args layout (R-8); `null` otherwise.
    pub lock_args_decode_error: Option<String>,
    /// A Nervos DAO cell's phase as its own data states it ([`dao_phase`]);
    /// absent from every other cell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dao_phase: Option<DaoPhaseResponse>,
}

/// A Nervos DAO cell's phase, as its own data states it by the DAO's rule
/// (RFC 0023, `docs/DAO_CALCULATIONS.md`): a deposit cell holds 8 zero bytes;
/// a withdrawing cell (a withdrawal request, phase 1) holds the block number of
/// the deposit it withdraws; a Nervos DAO-typed cell of any other data length
/// is neither, in no DAO lifecycle, and can never be spent (lane X7).
/// Serialized as `{"phase":"deposit"}`,
/// `{"phase":"withdrawing","depositBlock":"…"}` or
/// `{"phase":"unspendable","dataLength":<n>}`: the page pairs a withdrawing
/// output with the deposit input at its index by it (the DAO's own pairing).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum DaoPhaseResponse {
    Deposit,
    Withdrawing {
        #[serde(rename = "depositBlock")]
        deposit_block: String,
    },
    Unspendable {
        #[serde(rename = "dataLength")]
        data_length: usize,
    },
}

/// What a Nervos DAO cell's phase is read from on the transaction detail.
pub(crate) enum DaoPhaseSource<'a> {
    /// The cell's own data, where the route holds it already: a committed
    /// transaction's outputs (its `outputs_data`) and every cell of a pending one
    /// (the pool resolver's).
    Data(&'a [u8]),
    /// A committed transaction's consumed cell: the indexer's record of it in the
    /// domain store, a deposit by its out point (`dao_deposits`) and a withdrawal
    /// request by its own (`dao_by_withdraw_tx`, then its deposit's record for the
    /// block). The indexer decided both with `DaoParser` from the same data when
    /// the cell was created, and checks a request's data against its deposit's
    /// block (`apply_withdraw_request`). The stored cell payload keeps the data's
    /// size and hash only, and reading the cell's creating transaction from the
    /// node store cost about 150 ms a cell (lane J6, fourth round: the 62-holder
    /// request took 13 s); these are point reads of ckbadger's own store, through
    /// its one resolver (`resolve_dao_cell_record`, the cell page's and the
    /// holdings route's too).
    ///
    /// A bulk build writes these records once, when it finalizes (their write
    /// policy is `FinalSnapshot`; `docs/prompts/BULK_SYNC.md` Class B), while the
    /// transactions are indexed batch by batch and the API serves from the start:
    /// until then a consumed cell's record is not written YET. The store says so
    /// itself: the bulk build session marker (`bulk_build_session_in_progress` in
    /// `sync_meta`), set when the build starts and cleared once it has finalized.
    /// `bulk_build_open` is that marker, read once a request on its pinned view,
    /// and only when a consumed Nervos DAO cell is met.
    Recorded {
        store: &'a ckbadger_store::CkbadgerStore,
        bulk_build_open: &'a std::cell::Cell<Option<bool>>,
    },
}

/// The one reading of a Nervos DAO cell's phase on the transaction detail,
/// its inputs, outputs and pending cells alike. `None` for a cell whose type is
/// not the Nervos DAO (its class is `cell_type`'s, the one class vocabulary).
/// From data: the indexer's one rule (`DaoParser::phase`, which the bulk build,
/// the live DAO writer, the activity builder and the cell page's data decode
/// read), any data but 8 bytes a cell in no DAO lifecycle. From the records
/// (a consumed cell, always one in the lifecycle: the chain cannot spend one
/// outside it): while a bulk build
/// has not finalized, the `initializing` state (503: the records are not
/// written yet; the page retries behind its "waiting to sync" banner); after
/// it, a Nervos DAO cell the
/// store records neither as a deposit nor as a request is a broken invariant (the
/// indexer refuses the same, `DAO-typed input resolves to no lifecycle entry`),
/// refused with the cell's out point, never answered "no phase", as is a record
/// the resolver refuses (both ways; a request its deposit does not name back).
pub(crate) fn dao_phase(
    cell_type: Option<&str>,
    source: DaoPhaseSource<'_>,
    tx_hash: &[u8],
    index: u32,
) -> Result<Option<DaoPhaseResponse>, ApiRouteError> {
    use ckbadger_indexer::parser::dao::{DaoParser, DaoPhase};
    use ckbadger_indexer::parser::registry::ProtocolScript;
    if cell_type != Some(ProtocolScript::Dao.slug()) {
        return Ok(None);
    }
    let out_point = format!("0x{}:{index}", hex::encode(tx_hash));
    let withdrawing = |block: u64| DaoPhaseResponse::Withdrawing {
        deposit_block: block.to_string(),
    };
    match source {
        DaoPhaseSource::Data(data) => Ok(Some(match DaoParser::phase(data) {
            DaoPhase::Deposit => DaoPhaseResponse::Deposit,
            DaoPhase::Withdrawing { deposit_block } => withdrawing(deposit_block),
            DaoPhase::Unspendable { data_len } => DaoPhaseResponse::Unspendable {
                data_length: data_len,
            },
        })),
        DaoPhaseSource::Recorded {
            store,
            bulk_build_open,
        } => {
            let open = match bulk_build_open.get() {
                Some(open) => open,
                None => {
                    let open = store
                        .get_bulk_build_session_marker()
                        .map_err(|e| {
                            ApiError::internal(format!(
                                "Nervos DAO cell {out_point}: the bulk build session marker could \
                                 not be read: {e:#}"
                            ))
                        })?
                        .is_some();
                    bulk_build_open.set(Some(open));
                    open
                }
            };
            if open {
                return Err(ApiError::initializing(format!(
                    "The indexer's bulk sync has not written its Nervos DAO records yet: this \
                     transaction spends a Nervos DAO cell ({out_point}), and its page is served \
                     once the bulk sync finalizes."
                )));
            }
            let index = i16::try_from(index).map_err(|_| {
                ApiError::internal(format!(
                    "Nervos DAO cell {out_point}: its index exceeds a stored out point's"
                ))
            })?;
            match store
                .resolve_dao_cell_record(tx_hash, index)
                .map_err(|e| ApiError::internal(format!("{e:#}")))?
            {
                Some(ckbadger_store::DaoCellRecord::Deposit { .. }) => {
                    Ok(Some(DaoPhaseResponse::Deposit))
                }
                Some(ckbadger_store::DaoCellRecord::Request { entry, .. }) => {
                    let block = u64::try_from(entry.deposit_block_number).map_err(|_| {
                        ApiError::internal(format!(
                            "Nervos DAO cell {out_point}: its deposit is recorded at block {}",
                            entry.deposit_block_number
                        ))
                    })?;
                    Ok(Some(withdrawing(block)))
                }
                None => Err(ApiError::internal(format!(
                    "Nervos DAO cell {out_point} is consumed here, and the store records it \
                     neither as a deposit nor as a withdrawal request, though no bulk build is \
                     open: the indexer writes the record of every Nervos DAO cell it indexes"
                ))),
            }
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviousOutput {
    pub tx_hash: String,
    pub index: i32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionOutputResponse {
    pub display: Option<super::transaction_cells::CellDisplay>,
    pub capacity: String,
    #[serde(rename = "commonKnowledgeSize")]
    pub used_capacity: String,
    #[serde(
        rename = "virtualCommonKnowledgeSize",
        skip_serializing_if = "Option::is_none"
    )]
    pub virtual_used_capacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell_type: Option<String>,
    pub lock: Option<ScriptResponse>,
    pub r#type: Option<ScriptResponse>,
    /// The output's owner address: every lock has one.
    pub address: String,
    pub status: Option<String>,
    pub consumed_by_tx: Option<String>,
    /// Change (TX-22, lanes E7 and E7b): plain CKB given back to a spender
    /// that comes out of the transaction with less CKB than it put in. The
    /// output carries no type script, its lock is a lock of the transaction's
    /// own inputs, and that lock's outputs hold less capacity than its inputs:
    /// the lock is one of the fee payers. Decided once, in
    /// [`settle_fee_payers_and_change`].
    pub is_change: bool,
    /// The lock's args decoded by its family's layout (TX-20); `null` for a
    /// lock family without a known layout, and for args that do not fit it.
    pub lock_args_decoded: Option<serde_json::Value>,
    /// Why `lockArgsDecoded` is null although the lock's registry entry
    /// declares an args layout (R-8); `null` otherwise.
    pub lock_args_decode_error: Option<String>,
    /// R-9 (SC-K5): this output's data is a registry family version's binary
    /// — which script and version it is. Absent for every other output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_cell: Option<super::scripts::CodeCellIdentity>,
    /// A Nervos DAO cell's phase as its own data states it ([`dao_phase`]);
    /// absent from every other cell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dao_phase: Option<DaoPhaseResponse>,
}

/// Name the script and version each output's data is the code of
/// ([`super::scripts::code_cell_identity`]); `outputs_data[i]` is output
/// `i`'s data.
fn identify_code_cells(
    state: &Arc<AppState>,
    outputs: &mut [TransactionOutputResponse],
    outputs_data: &[&[u8]],
    tx: &str,
) -> Result<(), ApiRouteError> {
    if outputs.len() != outputs_data.len() {
        return Err(ApiError::internal(format!(
            "transaction {tx}: {} outputs but {} outputs_data",
            outputs.len(),
            outputs_data.len()
        )));
    }
    let mut memo = super::scripts::FamilyVersionNumbers::default();
    for (index, (output, data)) in outputs.iter_mut().zip(outputs_data).enumerate() {
        output.code_cell = super::scripts::code_cell_identity(state, data, &mut memo).map_err(
            |(status, Json(mut error))| {
                error.message = format!(
                    "transaction {tx} output {index} code cell: {}",
                    error.message
                );
                (status, Json(error))
            },
        )?;
    }
    Ok(())
}

/// Decode every input and output lock's args through the one lock-args
/// decoder activity lock calls use ([`super::activities::decode_lock_args`]);
/// args that do not fit their registry layout get the reason, not an error.
fn decode_detail_lock_args(
    network: ckbadger_indexer::parser::registry::Network,
    inputs: &mut [TransactionInputResponse],
    outputs: &mut [TransactionOutputResponse],
    tx: &str,
) -> Result<(), ApiRouteError> {
    let decode = |lock: Option<&ScriptResponse>, at: &str| {
        let Some(lock) = lock else {
            return Ok(super::activities::DecodedLockArgs::default());
        };
        let code_hash =
            decode_hex_bytes_with_context(&lock.code_hash, "lock code hash", at, Some(32))?;
        let hash_type =
            ckbadger_common::hash_type_from_label(&lock.hash_type).ok_or_else(|| {
                ApiError::internal(format!(
                    "{at}: lock hash type {} is no CKB hash type",
                    lock.hash_type
                ))
            })?;
        let args = decode_hex_bytes_with_context(&lock.args, "lock args", at, None)?;
        // By the pair the lock runs (resync fix round S2).
        super::activities::decode_lock_args(network, &code_hash, i16::from(hash_type), &args)
            .map_err(|e| ApiError::internal(format!("{at}: {e}")))
    };
    for (index, input) in inputs.iter_mut().enumerate() {
        let read = decode(input.lock.as_ref(), &format!("{tx} input {index}"))?;
        input.lock_args_decoded = read.decoded;
        input.lock_args_decode_error = read.error;
    }
    for (index, output) in outputs.iter_mut().enumerate() {
        let read = decode(output.lock.as_ref(), &format!("{tx} output {index}"))?;
        output.lock_args_decoded = read.decoded;
        output.lock_args_decode_error = read.error;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionDetailResponse {
    pub hash: String,
    pub status: String,
    /// Where an uncommitted transaction stands: `pending`, `proposed`, or
    /// `committed_awaiting_index` (the node has it in a block, this process's
    /// store has not indexed it yet). Absent once the store has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pool_status: Option<String>,
    /// How completely an uncommitted transaction could be interpreted, with the
    /// reasons when it could not be interpreted fully.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interpretation: Option<crate::pool::InterpretationResponse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_since: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<i32>,
    pub inputs_count: i32,
    pub outputs_count: i32,
    pub fee: String,
    pub fee_rate: Option<String>,
    pub tx_size: Option<i32>,
    pub cycles: Option<i64>,
    pub cycles_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirmations: Option<i64>,
    pub is_cellbase: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs_capacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outputs_capacity: Option<String>,
    #[serde(
        rename = "inputsCommonKnowledgeSize",
        skip_serializing_if = "Option::is_none"
    )]
    pub inputs_used_capacity: Option<String>,
    #[serde(
        rename = "outputsCommonKnowledgeSize",
        skip_serializing_if = "Option::is_none"
    )]
    pub outputs_used_capacity: Option<String>,
    pub inputs: Vec<TransactionInputResponse>,
    pub outputs: Vec<TransactionOutputResponse>,
    pub script_groups: Vec<super::transaction_structure::ScriptGroupResponse>,
    pub witness_details: Vec<super::transaction_structure::WitnessResponse>,
    pub witnesses: Vec<String>,
    pub witnesses_available: bool,
    /// The `.cell` names this transaction creates, each with the records
    /// payload decoded from the witness at its own output index. Absent when
    /// the transaction creates none (or its witnesses are unavailable).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dotcell_names: Vec<DotCellNameWitnessResponse>,
    /// Headers the transaction reads ("read, not consumed"): a DAO withdrawal
    /// reads its deposit and request blocks. In `header_deps` order.
    pub header_deps: Vec<HeaderDepResponse>,
    /// A cellbase's decoded witness 0 (miner lock and client message); `null`
    /// for every other transaction.
    pub cellbase_witness: Option<super::transaction_structure::CellbaseWitnessResponse>,
    /// For a cellbase, the block whose reward it pays, `{ number, hash }`
    /// (TX-23 / R-6a); `null` otherwise.
    pub pays: Option<super::blocks::BlockRefResponse>,
    /// Who paid the fee (TX-18): every input lock whose inputs hold more than
    /// the transaction returns to it, largest outflow first. Empty when no
    /// lock's balance fell — a cellbase, or a DAO withdrawal whose fee comes
    /// out of its compensation.
    pub fee_paid_by: Vec<FeePayerResponse>,
    /// Present only when the detail is asked for it (`activity=true`; lane A2):
    /// exactly what `/transactions/{hash}/activity` answers for the hash, read
    /// in the same request's view — a cellbase's too — and `null` exactly where
    /// that route answers "not found": no committed activity exists yet (a
    /// transaction in the pool, or committed and awaiting its index). Absent
    /// otherwise, so a reader that does not ask pays nothing for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<Option<super::activities::GlobalActivityResponse>>,
}

/// One lock that paid (part of) a transaction's fee.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeePayerResponse {
    pub lock_hash: String,
    /// The paying lock's address: every lock has one.
    pub address: String,
    /// Its inputs' capacity minus its outputs' capacity in this transaction,
    /// shannons (> 0).
    pub outflow: String,
}

/// The one rule for TX-18's fee payer and TX-22's change, over a detail's own
/// resolved inputs and outputs. A lock's net flow is its outputs' capacity
/// minus its inputs'; the payers are the locks whose net flow is negative.
/// Change is plain CKB given back to a spender that comes out of the
/// transaction with less CKB than it put in (lane E7; lane E7b, the owner's
/// ruling: a lock exactly even has none): an output is change when it has no
/// type script and its lock is an input lock whose net flow is negative, so
/// exactly the plain outputs of the payers. A lock whose outputs hold more
/// than its inputs also received CKB here, and nothing on chain says which of
/// its cells (or which part of one) holds what it received: none of its
/// outputs is change. The cellbase's null input spends no cell (no lock, no
/// capacity); any other input without both is an error.
fn settle_fee_payers_and_change(
    inputs: &[TransactionInputResponse],
    outputs: &mut [TransactionOutputResponse],
    tx: &str,
) -> Result<Vec<FeePayerResponse>, ApiRouteError> {
    let error = |detail: String| ApiError::internal(format!("transaction {tx}: {detail}"));
    let capacity = |raw: &str, what: &str| -> Result<u128, ApiRouteError> {
        raw.parse::<u128>()
            .map_err(|_| error(format!("{what} capacity {raw:?} is not a shannon amount")))
    };
    // lock hash -> (inputs, outputs, address)
    let mut flows: std::collections::BTreeMap<String, (u128, u128, String)> =
        std::collections::BTreeMap::new();
    for (index, input) in inputs.iter().enumerate() {
        match (&input.lock, &input.capacity, &input.address) {
            (Some(lock), Some(raw), Some(address)) => {
                let hash = super::transaction_structure::script_hash(lock)
                    .map_err(|e| error(format!("input {index} lock hash: {e}")))?;
                let flow = flows.entry(hash).or_insert((0, 0, address.clone()));
                flow.0 = flow
                    .0
                    .checked_add(capacity(raw, &format!("input {index}"))?)
                    .ok_or_else(|| error("input capacity overflow".into()))?;
            }
            (None, None, None) => {}
            _ => {
                return Err(error(format!(
                    "input {index} is resolved without all of its lock, capacity and address"
                )))
            }
        }
    }
    // Each output's lock hash, an input lock's for the flows; the marks wait
    // for every output's capacity to be summed.
    let mut output_locks = Vec::with_capacity(outputs.len());
    for (index, output) in outputs.iter().enumerate() {
        let lock = output
            .lock
            .as_ref()
            .ok_or_else(|| error(format!("output {index} has no lock")))?;
        let hash = super::transaction_structure::script_hash(lock)
            .map_err(|e| error(format!("output {index} lock hash: {e}")))?;
        let value = capacity(&output.capacity, &format!("output {index}"))?;
        if let Some(flow) = flows.get_mut(&hash) {
            flow.1 = flow
                .1
                .checked_add(value)
                .ok_or_else(|| error("output capacity overflow".into()))?;
        }
        output_locks.push(hash);
    }
    for (output, hash) in outputs.iter_mut().zip(&output_locks) {
        output.is_change = output.r#type.is_none()
            && flows
                .get(hash)
                .is_some_and(|(spent, returned, _)| returned < spent);
    }
    let mut payers: Vec<(u128, String, String)> = flows
        .into_iter()
        .filter(|(_, (spent, returned, _))| spent > returned)
        .map(|(hash, (spent, returned, address))| (spent - returned, hash, address))
        .collect();
    payers.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    Ok(payers
        .into_iter()
        .map(|(outflow, lock_hash, address)| FeePayerResponse {
            lock_hash,
            address,
            outflow: outflow.to_string(),
        })
        .collect())
}

/// One header dependency of a transaction.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeaderDepResponse {
    pub block_hash: String,
    /// The block's number in this store. Always set for a committed
    /// transaction (its header deps are canonical); `null` only for an
    /// uncommitted one whose header dep block is not indexed yet.
    pub block_number: Option<i64>,
}

/// Resolve header deps (`0x` block hashes) to their block numbers. A
/// committed transaction's header dep that is not a canonical block is an
/// error; an uncommitted one's may not be indexed yet.
fn header_deps_response(
    store: &ckbadger_store::CkbadgerStore,
    header_deps: &[String],
    committed: bool,
    tx: &str,
) -> Result<Vec<HeaderDepResponse>, ApiRouteError> {
    header_deps
        .iter()
        .map(|raw| {
            let hash = decode_hex_bytes_with_context(raw, "header dep", tx, Some(32))?;
            let block_number = store
                .get_block_number_by_hash(&hash)
                .map_err(|e| ApiError::internal(format!("{tx} header dep {raw}: {e}")))?;
            if committed && block_number.is_none() {
                return Err(ApiError::internal(format!(
                    "committed transaction {tx} reads header {raw}, which is not an indexed canonical block"
                )));
            }
            Ok(HeaderDepResponse {
                block_hash: format!("0x{}", hex::encode(&hash)),
                block_number,
            })
        })
        .collect()
}

/// Witness 0 of a cellbase, decoded; `None` for any other transaction.
fn cellbase_witness_response(
    is_cellbase: bool,
    witnesses: &[String],
    tx: &str,
) -> Result<Option<super::transaction_structure::CellbaseWitnessResponse>, ApiRouteError> {
    if !is_cellbase {
        return Ok(None);
    }
    let Some(raw) = witnesses.first() else {
        return Ok(None);
    };
    let bytes = decode_hex_bytes_with_context(raw, "cellbase witness", tx, None)?;
    Ok(super::transaction_structure::cellbase_witness(&bytes))
}

/// A `.cell` name created by a transaction, with the records its creating
/// witness carries (spec §1.3: `WitnessArgs.output_type` at the name cell's
/// own output index, hash-verified against `data[1..33]`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DotCellNameWitnessResponse {
    pub output_index: usize,
    pub label: String,
    pub name: String,
    pub identity_id: String,
    pub records_hash: String,
    pub records: Vec<DotCellRecordResponse>,
}

/// The same string-encoded transaction, in the indexer's RPC type: the direct
/// reader and the node lookup mirror the indexer's `rpc::TransactionView`
/// field for field, and the `.cell` parser takes the indexer's.
pub(crate) fn indexer_tx_view(tx: &RpcTransactionView) -> ckbadger_indexer::rpc::TransactionView {
    use ckbadger_indexer::rpc::{CellDep, CellInput, CellOutput, OutPoint, Script};

    let out_point = |p: &ckb_store_reader::RpcOutPoint| OutPoint {
        tx_hash: p.tx_hash.clone(),
        index: p.index.clone(),
    };
    let script = |s: &ckb_store_reader::RpcScript| Script {
        code_hash: s.code_hash.clone(),
        hash_type: s.hash_type.clone(),
        args: s.args.clone(),
    };
    ckbadger_indexer::rpc::TransactionView {
        hash: tx.hash.clone(),
        version: tx.version.clone(),
        cell_deps: tx
            .cell_deps
            .iter()
            .map(|dep| CellDep {
                out_point: out_point(&dep.out_point),
                dep_type: dep.dep_type.clone(),
            })
            .collect(),
        header_deps: tx.header_deps.clone(),
        inputs: tx
            .inputs
            .iter()
            .map(|input| CellInput {
                since: input.since.clone(),
                previous_output: out_point(&input.previous_output),
            })
            .collect(),
        outputs: tx
            .outputs
            .iter()
            .map(|output| CellOutput {
                capacity: output.capacity.clone(),
                lock: script(&output.lock),
                type_: output.type_.as_ref().map(script),
            })
            .collect(),
        outputs_data: tx.outputs_data.clone(),
        witnesses: tx.witnesses.clone(),
    }
}

/// The `.cell` names a transaction creates: each output the protocol's one
/// read (`protocol_cell::read_classified_cell`, through
/// [`super::transaction_cells::read_cell`], with the witness at the output's
/// own index) reads as a `.cell` name, as both sync paths index it. The ring
/// root is left out: it is protocol infrastructure, not a name with an
/// identity. A cell under the Cells Account type script the read cannot read
/// (no witness at its index, records that do not hash to its records hash,
/// data that is no name, another network's namespace) is an ordinary cell:
/// not listed, never an error (re-sync round C, rule 7).
fn dotcell_names_for_tx(
    tx: &RpcTransactionView,
    network: ckbadger_indexer::parser::registry::Network,
) -> Result<Vec<DotCellNameWitnessResponse>, ApiRouteError> {
    use ckbadger_indexer::parser::protocol_cell::{CellProtocolFacts, ProtocolCellRead};
    let context = |index: usize, what: &str| format!("tx {} output {index} {what}", tx.hash);
    let mut names = Vec::new();
    for (index, (output, data_hex)) in tx.outputs.iter().zip(&tx.outputs_data).enumerate() {
        let Some(type_script) = output.type_.as_ref() else {
            continue;
        };
        let code_hash = decode_hex_bytes_with_context(
            &type_script.code_hash,
            "type.code_hash",
            &context(index, "type"),
            None,
        )?;
        let hash_type = parse_hash_type_label_to_i16(&type_script.hash_type)?;
        if !ckbadger_indexer::parser::DotCellParser::is_account_type_script(
            network, &code_hash, hash_type,
        ) {
            continue;
        }
        let data =
            decode_hex_bytes_with_context(data_hex, "output.data", &context(index, "data"), None)?;
        let own_witness = tx
            .witnesses
            .get(index)
            .map(|witness| {
                decode_hex_bytes_with_context(witness, "witness", &context(index, "witness"), None)
            })
            .transpose()?;
        let script = ScriptResponse {
            code_hash: type_script.code_hash.clone(),
            hash_type: type_script.hash_type.clone(),
            args: type_script.args.clone(),
        };
        let read =
            super::transaction_cells::read_cell(&script, &data, network, own_witness.as_deref())
                .map_err(|e| ApiError::internal(format!("{}: {e:#}", context(index, "read"))))?;
        let ProtocolCellRead::Item(CellProtocolFacts::DotCell(facts)) = read else {
            continue;
        };
        if facts.name.is_root() {
            continue;
        }
        names.push(DotCellNameWitnessResponse {
            output_index: index,
            name: format!("{}.cell", facts.name.label),
            identity_id: format!("0x{}", hex::encode(facts.name.id)),
            records_hash: format!("0x{}", hex::encode(facts.name.records_hash)),
            records: facts.records.iter().map(dotcell_record_response).collect(),
            label: facts.name.label,
        });
    }
    Ok(names)
}

#[cfg(test)]
fn hash_type_byte_to_i16(byte: u8) -> i16 {
    match byte {
        0 => 0,
        1 => 1,
        2 => 2,
        4 => 4,
        _ => 0,
    }
}

/// The owner address of a cell a transaction shows, through the API's one
/// lock -> address encoding, [`encode_lock_address`]: every lock has one. A
/// lock that is no CKB script at all (a code hash that is not 32 bytes, an
/// unknown hash type) is a broken state of the store or the pool mirror: an
/// error naming the cell (`cell`) and its lock hash, never `address: null`.
fn cell_owner_address(
    cell: &str,
    lock_hash: &[u8],
    code_hash: &[u8],
    hash_type: i16,
    args: &[u8],
    network: &str,
) -> Result<String, ApiRouteError> {
    encode_lock_address(lock_hash, code_hash, hash_type, args, network)
        .map_err(|e| ApiError::internal(format!("{cell}: {e:#}")))
}

fn parse_hash_type_label_to_i16(hash_type: &str) -> Result<i16, ApiRouteError> {
    ckbadger_common::hash_type_from_label(hash_type)
        .map(i16::from)
        .ok_or_else(|| {
            ApiError::internal(format!(
                "unknown script hash_type label in CKB store: '{}'",
                hash_type
            ))
        })
}

fn decode_hex_bytes_with_context(
    raw: &str,
    field: &str,
    context: &str,
    expected_len: Option<usize>,
) -> Result<Vec<u8>, ApiRouteError> {
    let bytes = hex::decode(raw.strip_prefix("0x").unwrap_or(raw)).map_err(|e| {
        ApiError::internal(format!(
            "invalid hex for {} while {}: value='{}', error={}",
            field, context, raw, e
        ))
    })?;
    if let Some(expected) = expected_len {
        if bytes.len() != expected {
            return Err(ApiError::internal(format!(
                "invalid byte length for {} while {}: expected {}, got {}",
                field,
                context,
                expected,
                bytes.len()
            )));
        }
    }
    Ok(bytes)
}

fn parse_u64_hex_field_with_context(
    raw: &str,
    field: &str,
    context: &str,
) -> Result<u64, ApiRouteError> {
    u64::from_str_radix(raw.strip_prefix("0x").unwrap_or(raw), 16).map_err(|e| {
        ApiError::internal(format!(
            "invalid hex u64 for {} while {}: value='{}', error={}",
            field, context, raw, e
        ))
    })
}

/// Compute an UNCOMMITTED transaction's fee from its fully resolved cells.
///
/// Committed transactions serve the stored fee — the indexer write path is the
/// single calculation path there. For an uncommitted one this is the only
/// source: `(Σ inputs + Σ DAO compensation) − Σ outputs`, where the
/// compensation is what the spent withdraw-request cells pay out (exactly the
/// live-sync correction `correct_dao_withdrawal_fees` applies). A negative
/// result is a broken invariant, never a zero.
fn compute_tx_fee_from_io(
    inputs_capacity: u128,
    dao_compensation: u128,
    outputs_capacity: u128,
    is_cellbase: bool,
    block_number: Option<i64>,
    tx_hash: &[u8],
) -> Result<u128, ApiRouteError> {
    if is_cellbase {
        return Ok(0);
    }

    inputs_capacity
        .checked_add(dao_compensation)
        .and_then(|effective_inputs| effective_inputs.checked_sub(outputs_capacity))
        .ok_or_else(|| {
            ApiError::internal(format!(
                "transaction inputs/outputs invariant broken at block {}: tx_hash=0x{}, inputs_capacity={}, dao_compensation={}, outputs_capacity={}",
                block_number.map_or_else(|| "(in pool)".to_string(), |number| number.to_string()),
                hex::encode(tx_hash),
                inputs_capacity,
                dao_compensation,
                outputs_capacity
            ))
        })
}

fn occupied_capacity_bytes(
    lock_args_len: usize,
    type_args_len: Option<usize>,
    data_size: usize,
) -> usize {
    let type_size = type_args_len.map_or(0, |len| 32 + 1 + len);
    8 + 32 + 1 + lock_args_len + type_size + data_size
}

/// `pays` of a cellbase the node committed at `number` but this store has
/// not indexed: the target [`cellbase_reward_target`] names, hashed by the
/// node's canonical header at that height. A node without that header is an
/// error naming both blocks (the target is below a block the node committed).
async fn node_cellbase_pays(
    source: &crate::pool::HttpPoolSource,
    window: ProposalWindow,
    number: i64,
    tx: &str,
) -> Result<Option<super::blocks::BlockRefResponse>, ApiRouteError> {
    use crate::pool::PoolSource;
    let Some(target) = cellbase_reward_target(window, number) else {
        return Ok(None);
    };
    let height = u64::try_from(target).map_err(|_| {
        ApiError::internal(format!(
            "cellbase {tx} at block {number}: reward target {target} is negative"
        ))
    })?;
    let header = source
        .get_header_by_number(height)
        .await
        .map_err(|e| {
            ApiError::internal(format!(
                "cellbase {tx} at block {number}: node header of its reward target \
                 block {target}: {e}"
            ))
        })?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "cellbase {tx} at block {number}: the node has no canonical header for \
                 its reward target block {target}"
            ))
        })?;
    Ok(Some(super::blocks::BlockRefResponse {
        number: target,
        hash: format!("0x{}", hex::encode(header.hash)),
    }))
}

/// `/transactions/{hash}/detail`'s one parameter (lane A2: the transaction page
/// reads once): `activity=true` asks for the transaction's activity beside its
/// detail ([`TransactionDetailResponse::activity`]).
#[derive(Debug, Deserialize)]
pub struct DetailParams {
    activity: Option<String>,
}

impl DetailParams {
    /// Whether the detail is asked for its activity. The parameter's one value
    /// is `true`; any other value is refused, never read as "no".
    fn activity(&self) -> Result<bool, ApiRouteError> {
        match self.activity.as_deref() {
            None => Ok(false),
            Some("true") => Ok(true),
            Some(other) => Err(ApiError::bad_request(format!(
                "invalid activity '{other}'; expected true (leave the parameter out to read the \
                 detail without its activity)"
            ))),
        }
    }
}

#[instrument(skip(state, read_view), level = "debug")]
async fn get_transaction_detail(
    State(state): State<Arc<AppState>>,
    Path(hash): Path<String>,
    Query(params): Query<DetailParams>,
    // Optional so the handler still works in routers built without the
    // read-view middleware (unit tests mounting `routes()` directly).
    read_view: Option<Extension<RequestReadView>>,
) -> ApiResult<TransactionDetailResponse> {
    let network = state.network();
    let hash_bytes = parse_hash32(&hash, "transaction hash")?;
    let with_activity = params.activity()?;
    // Asked before the first store read: the consensus parameters' first load
    // asks the node with no view pinned (`crate::ask_node`), and the view
    // pinned after it is the one the committed branch's store reads share. The
    // outcome is kept for where it is used, a cellbase's `pays`: every other
    // detail answers without it, as before.
    let window = state
        .consensus()
        .await
        .map(|consensus| consensus.tx_proposal_window);

    let store = state.store.clone();
    let hash_c = hash_bytes.clone();
    let tx_result = tokio::task::spawn_blocking(move || store.get_tx_by_hash(&hash_c))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let Some((block_number, tx_idx, entry)) = tx_result else {
        let tx_lookup = fetch_transaction_lookup(&state.node_rpc, &hash)
            .await
            .map_err(ApiError::internal)?;

        let Some(tx_lookup) = tx_lookup else {
            let ckb_block_number =
                lookup_tx_block_number_in_ckb_store(state.ckb_store.as_ref(), &hash_bytes)?;
            return Err(missing_tx_lookup_error(&hash_bytes, ckb_block_number));
        };

        // A transaction the node has committed but this process's store has not
        // indexed yet is served provisionally too. That window is seconds long,
        // and a pool row that links here must not become a dead link for them.
        if !tx_lookup.is_pending_like() && !tx_lookup.is_committed() {
            let ckb_block_number =
                lookup_tx_block_number_in_ckb_store(state.ckb_store.as_ref(), &hash_bytes)?;
            return Err(missing_tx_lookup_error(&hash_bytes, ckb_block_number));
        }

        let Some(rpc_tx) = tx_lookup.transaction.as_ref() else {
            return Err(ApiError::internal(format!(
                "pending transaction {} missing JSON transaction body from RPC",
                hash
            )));
        };
        // A committed response always names its committing block: the tx page
        // links it while the store catches up.
        if tx_lookup.is_committed()
            && (tx_lookup.block_number.is_none() || tx_lookup.block_hash.is_none())
        {
            return Err(ApiError::internal(format!(
                "node reported transaction {hash} committed without its block number/hash"
            )));
        }

        // The one store value this branch reads (immutable once derived), read
        // before letting go of the request's view: everything below talks to
        // the node, and holding the view across node round trips would stall
        // the secondary's catch-up for as long as the node takes to answer.
        let virtual_occupied = state.genesis_baseline()?.virtual_occupied;
        if let Some(Extension(view)) = read_view {
            view.release();
        }

        // One resolver, one order: a parent the mirror's snapshot holds, then
        // the parent transaction as the node returns it — so a chained
        // unconfirmed spend and a just-committed transaction's (spent) inputs
        // resolve here exactly as they do in the mirror.
        let pool_source = crate::pool::HttpPoolSource::new(state.node_rpc.clone());
        let pool_snapshot = state.pool_mirror.load();
        let network = state.network();
        let previous_outputs = crate::pool::resolve_previous_outputs(
            &pool_source,
            rpc_tx,
            pool_snapshot.as_ref(),
            network,
        )
        .await
        .map_err(|e| {
            ApiError::internal(format!(
                "failed to resolve inputs of uncommitted transaction {hash}: {e}"
            ))
        })?;
        let resolved =
            crate::pool::resolve_pool_tx(rpc_tx, &previous_outputs, network).map_err(|e| {
                ApiError::internal(format!(
                    "failed to read uncommitted transaction {hash}: {e}"
                ))
            })?;

        // A parent the node does not know is a state that passes (it was
        // evicted, or has not propagated yet): say so and let the caller retry,
        // rather than serving inputs, a fee and an interpretation that are
        // missing a piece.
        let unresolved = resolved.unresolved_inputs();
        if !unresolved.is_empty() {
            let outpoints = unresolved
                .iter()
                .map(|(tx_hash, index)| format!("0x{}:{index}", hex::encode(tx_hash)))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(ApiError::service_unavailable(format!(
                "inputs of uncommitted transaction {hash} are not resolvable yet: the node does \
                 not know the transaction that created {outpoints}; retry"
            )));
        }

        let interpretation = crate::pool::interpretation_of(&resolved);
        // The mirror is authoritative for the pool status when it tracks this
        // transaction (only it knows `committed_awaiting_index`); otherwise the
        // node's own status stands.
        let pool_status = pool_snapshot
            .records
            .get(&resolved.tx_hash)
            .map(|record| record.pool_status.as_str().to_string())
            .unwrap_or_else(|| {
                if tx_lookup.is_committed() {
                    crate::pool::PoolStatus::COMMITTED_AWAITING_INDEX.to_string()
                } else {
                    tx_lookup.status_str().to_string()
                }
            });

        let mut io = build_inputs_outputs_from_pool_tx(
            rpc_tx,
            &resolved,
            &state.ckb_network,
            state.network(),
            tx_lookup.block_number,
            virtual_occupied,
        )?;

        for (index, (input, resolved_input)) in
            io.inputs.iter_mut().zip(&resolved.inputs).enumerate()
        {
            if let Some(cell) = &resolved_input.cell {
                // The mirror made the one read with the cell's own witness.
                input.display = super::transaction_cells::from_parts(
                    &state.store,
                    state.network(),
                    input.r#type.as_ref(),
                    &cell.data,
                    super::transaction_cells::ProtocolRead::Item(cell.protocol_item.as_ref()),
                    false,
                )
                .map_err(|e| {
                    ApiError::internal(format!(
                        "transaction {hash} pool input {index} display: {e:#}"
                    ))
                })?;
            }
        }
        for (index, (output, cell)) in io.outputs.iter_mut().zip(&resolved.outputs).enumerate() {
            output.display = super::transaction_cells::from_parts(
                &state.store,
                state.network(),
                output.r#type.as_ref(),
                &cell.data,
                super::transaction_cells::ProtocolRead::Item(cell.protocol_item.as_ref()),
                false,
            )
            .map_err(|e| {
                ApiError::internal(format!(
                    "transaction {hash} pool output {index} display: {e:#}"
                ))
            })?;
        }

        let pending_since = tx_lookup.time_added_to_pool.and_then(|timestamp| {
            chrono::DateTime::from_timestamp_millis(timestamp as i64).map(|dt| dt.to_rfc3339())
        });

        // The fee has ONE source: the fully resolved inputs (plus the exact DAO
        // compensation they pay out) minus the outputs. The node's pool-entry
        // fee is absent for committed transactions and is not a second path.
        let fee_value = io.fee;
        let fee = fee_value.to_string();

        let pending_tx_size = tx_lookup
            .tx_size
            .filter(|size| *size > 0)
            .map(tx_serialized_size_in_block);
        let fee_rate = pending_tx_size.map(|size| tx_fee_rate(fee_value, size));

        let pool_cycles = tx_lookup
            .cycles
            .map(i64::try_from)
            .transpose()
            .map_err(|_| {
                ApiError::internal(format!("pool transaction {hash} cycles exceed i64"))
            })?;
        let pool_is_cellbase = resolved.is_cellbase;
        let (cycles, cycles_status) = display_cycles(
            pool_cycles,
            pool_is_cellbase || tx_lookup.block_number == Some(0),
            &hash_bytes,
        )?;
        let mut script_groups =
            super::transaction_structure::script_groups(&io.inputs, &io.outputs)
                .map_err(|e| ApiError::internal(e.to_string()))?;
        super::transaction_structure::apply_group_cycles(
            &mut script_groups,
            pool_is_cellbase || tx_lookup.block_number == Some(0),
            None,
        )
        .map_err(|e| ApiError::internal(e.to_string()))?;
        let outputs_data: Vec<&[u8]> = resolved
            .outputs
            .iter()
            .map(|cell| cell.data.as_slice())
            .collect();
        super::transaction_structure::attach_content_witnesses(
            network,
            &mut script_groups,
            &io.witnesses,
            &outputs_data,
        )
        .map_err(|e| {
            ApiError::internal(format!(
                "uncommitted transaction {hash} content witnesses: {e:#}"
            ))
        })?;
        let fee_paid_by = settle_fee_payers_and_change(&io.inputs, &mut io.outputs, &hash)?;
        decode_detail_lock_args(network, &mut io.inputs, &mut io.outputs, &hash)?;
        identify_code_cells(&state, &mut io.outputs, &outputs_data, &hash)?;
        // A cellbase is never pending; one the node has committed and this
        // store has not indexed yet still names the block it pays. This
        // branch reads the node only (the store may lag the target as well),
        // so the target's hash is the node's canonical header at that height.
        let pays = match (pool_is_cellbase, tx_lookup.block_number) {
            (true, Some(number)) => {
                node_cellbase_pays(&pool_source, window?, number, &hash).await?
            }
            _ => None,
        };
        let mut witness_details =
            super::transaction_structure::witness_details(&io.witnesses, pool_is_cellbase)
                .map_err(|e| ApiError::internal(e.to_string()))?;
        super::transaction_structure::name_cobuild_actions(
            network,
            &mut witness_details,
            &io.inputs,
            &io.outputs,
        )
        .map_err(|e| ApiError::internal(format!("transaction {hash} CoBuild actions: {e:#}")))?;
        return ok(TransactionDetailResponse {
            pays,
            fee_paid_by,
            hash: format!("0x{}", hex::encode(&hash_bytes)),
            status: tx_lookup.status_str().to_string(),
            pool_status: Some(pool_status),
            interpretation: Some(crate::pool::InterpretationResponse::from(&interpretation)),
            pending_since,
            // Present only while the node reports a committing block this
            // process's store has not indexed yet.
            block_number: tx_lookup.block_number,
            block_hash: tx_lookup
                .block_hash
                .map(|hash| format!("0x{}", hex::encode(hash))),
            index: None,
            inputs_count: rpc_tx.inputs.len() as i32,
            outputs_count: rpc_tx.outputs.len() as i32,
            fee,
            fee_rate,
            tx_size: pending_tx_size,
            cycles,
            cycles_status,
            confirmations: None,
            is_cellbase: pool_is_cellbase,
            timestamp: None,
            inputs_capacity: Some(io.inputs_capacity.to_string()),
            outputs_capacity: Some(io.outputs_capacity.to_string()),
            inputs_used_capacity: Some(io.inputs_used_capacity.to_string()),
            outputs_used_capacity: Some(io.outputs_used_capacity.to_string()),
            script_groups,
            witness_details,
            header_deps: header_deps_response(&state.store, &rpc_tx.header_deps, false, &hash)?,
            cellbase_witness: cellbase_witness_response(pool_is_cellbase, &io.witnesses, &hash)?,
            inputs: io.inputs,
            outputs: io.outputs,
            witnesses: io.witnesses,
            witnesses_available: io.witnesses_available,
            dotcell_names: io.dotcell_names,
            // No committed activity exists yet: the activity route answers
            // "not found" for this hash.
            activity: with_activity.then_some(None),
        });
    };

    let tx_hash_hex = format!("0x{}", hex::encode(&hash_bytes));
    let is_cellbase = entry.is_cellbase;
    let tx_size = entry.tx_size;
    let (cycles, cycles_status) =
        display_cycles(entry.cycles, is_cellbase || block_number == 0, &hash_bytes)?;
    let inputs_count = entry.inputs_count as i32;
    let outputs_count = entry.outputs_count as i32;

    let block_hash = required_tx_block_hash(&state, block_number)?;
    let timestamp = required_tx_timestamp(entry.timestamp, block_number, tx_idx)?;

    // Get tip block for confirmations
    let tip_block = state
        .store
        .get_sync_status()
        .map_err(|e| ApiError::internal(format!("sync status unavailable: {}", e)))?
        .tip_block_number;

    let confirmations = if tip_block >= block_number {
        tip_block - block_number + 1
    } else {
        tracing::warn!(
            tip_block,
            block_number,
            "tip_block < block_number for committed tx; secondary reader may be stale"
        );
        0
    };

    let final_tx_size = if tx_size > 0 {
        Some(tx_serialized_size_in_block(tx_size))
    } else {
        None
    };

    // Read full transaction from CKB node's RocksDB for inputs/outputs
    let (
        mut inputs,
        mut outputs,
        inputs_capacity,
        outputs_capacity,
        inputs_occupied_capacity,
        outputs_occupied_capacity,
        witnesses,
        witnesses_available,
        dotcell_names,
        outputs_data,
        header_deps,
    ) = {
        let ckb_store = state.ckb_store.as_ref().ok_or_else(|| {
            ApiError::internal(format!(
                "transaction {tx_hash_hex} details unavailable: CKB RocksDB reader is not open"
            ))
        })?;
        let tx_hash_arr: [u8; 32] = hash_bytes
            .as_slice()
            .try_into()
            .expect("validated transaction hash");
        let tx_view = ckb_store.get_transaction(&tx_hash_arr).map_err(ApiError::node_store)?.ok_or_else(|| ApiError::internal(format!(
            "canonical transaction {tx_hash_hex} at block {block_number}:{tx_idx} is missing from CKB RocksDB"
        )))?;
        let (
            inputs,
            outputs,
            inputs_capacity,
            outputs_capacity,
            inputs_occupied_capacity,
            outputs_occupied_capacity,
            witnesses,
            witnesses_available,
            dotcell_names,
        ) = build_inputs_outputs_from_ckb(
            &tx_view,
            ckb_store,
            &state.store,
            &state.append_only_store,
            &state.ckb_network,
            state.network(),
            block_number,
            state.genesis_baseline()?.virtual_occupied,
        )?;
        let outputs_data: Vec<ckb_types::bytes::Bytes> = tx_view
            .outputs_data()
            .into_iter()
            .map(|data| data.raw_data())
            .collect();
        let header_deps: Vec<String> = tx_view
            .header_deps_iter()
            .map(|hash| format!("0x{}", hex::encode(hash.raw_data())))
            .collect();
        (
            inputs,
            outputs,
            inputs_capacity,
            outputs_capacity,
            inputs_occupied_capacity,
            outputs_occupied_capacity,
            witnesses,
            witnesses_available,
            dotcell_names,
            outputs_data,
            header_deps,
        )
    };

    // The consumed outputs' consumers are resolved together, after the loop.
    let mut consumed_outputs = Vec::new();
    for (index, output) in outputs.iter_mut().enumerate() {
        let index =
            i16::try_from(index).map_err(|_| ApiError::internal("output index exceeds i16"))?;
        let outpoint = ckbadger_store::keys::encode_outpoint(&hash_bytes, index);
        if state
            .store
            .get_cf(state.store.cf_live_cells(), &outpoint)
            .map_err(|e| ApiError::internal(e.to_string()))?
            .is_some()
        {
            output.status = Some("live".into());
        } else if let Some(consumed) = state
            .store
            .get_consumed_cell_info(&hash_bytes, index, &state.append_only_store)
            .map_err(|e| ApiError::internal(e.to_string()))?
        {
            output.status = Some("consumed".into());
            consumed_outputs.push((index, consumed.consumer_position()));
        } else {
            return Err(ApiError::internal(format!(
                "missing canonical output state for {tx_hash_hex}:{index}"
            )));
        }
    }
    let consumers = state
        .store
        .consumer_tx_hashes(
            &consumed_outputs
                .iter()
                .map(|(_, position)| *position)
                .collect::<Vec<_>>(),
        )
        .map_err(|e| ApiError::internal(format!("{tx_hash_hex}: {e:#}")))?;
    for ((index, _), consumer) in consumed_outputs.into_iter().zip(consumers) {
        outputs[index as usize].consumed_by_tx = Some(format!("0x{}", hex::encode(consumer)));
    }

    // The fee persisted by the indexer is the single source of truth; the
    // write path already accounts for DAO phase-2 compensation, so there is
    // no read-time recomputation from inputs/outputs.
    let fee_value = u128::try_from(entry.fee).map_err(|_| {
        ApiError::internal(format!(
            "negative stored fee for committed tx 0x{} at block {}: {}",
            hex::encode(&hash_bytes),
            block_number,
            entry.fee
        ))
    })?;
    let fee = fee_value.to_string();

    let fee_rate = final_tx_size.map(|size| tx_fee_rate(fee_value, size));

    let mut script_groups = super::transaction_structure::script_groups(&inputs, &outputs)
        .map_err(|e| ApiError::internal(format!("transaction {tx_hash_hex} groups: {e}")))?;
    let group_result = if is_cellbase || block_number == 0 {
        None
    } else {
        state
            .store
            .get_tx_cycles_result(&hash_bytes)
            .map_err(|e| ApiError::internal(format!("transaction {tx_hash_hex} cycles: {e}")))?
    };
    super::transaction_structure::apply_group_cycles(
        &mut script_groups,
        is_cellbase || block_number == 0,
        group_result.as_ref(),
    )
    .map_err(|e| ApiError::internal(format!("transaction {tx_hash_hex} group cycles: {e}")))?;
    super::transaction_structure::attach_content_witnesses(
        network,
        &mut script_groups,
        &witnesses,
        &outputs_data,
    )
    .map_err(|e| {
        ApiError::internal(format!(
            "transaction {tx_hash_hex} content witnesses: {e:#}"
        ))
    })?;

    let header_deps = header_deps_response(&state.store, &header_deps, true, &tx_hash_hex)?;
    let cellbase_witness = cellbase_witness_response(is_cellbase, &witnesses, &tx_hash_hex)?;
    let fee_paid_by = settle_fee_payers_and_change(&inputs, &mut outputs, &tx_hash_hex)?;
    decode_detail_lock_args(network, &mut inputs, &mut outputs, &tx_hash_hex)?;
    let output_data_slices: Vec<&[u8]> = outputs_data.iter().map(|data| data.as_ref()).collect();
    identify_code_cells(&state, &mut outputs, &output_data_slices, &tx_hash_hex)?;
    let pays = if is_cellbase {
        super::blocks::cellbase_pays(&state.store, window?, block_number)?
    } else {
        None
    };
    let mut witness_details =
        super::transaction_structure::witness_details(&witnesses, is_cellbase)
            .map_err(|e| ApiError::internal(e.to_string()))?;
    super::transaction_structure::name_cobuild_actions(
        network,
        &mut witness_details,
        &inputs,
        &outputs,
    )
    .map_err(|e| ApiError::internal(format!("transaction {tx_hash_hex} CoBuild actions: {e:#}")))?;
    // Asked for, its activity, read in this request's view: the activity
    // route's one computation, so the two never disagree.
    let activity = if with_activity {
        let activity =
            super::activities::committed_transaction_activity(&state, block_number, tx_idx, &entry)
                .map_err(|e| {
                    ApiError::internal(format!("transaction {tx_hash_hex} activity: {e:#}"))
                })?;
        Some(Some(activity))
    } else {
        None
    };
    ok(TransactionDetailResponse {
        activity,
        pays,
        fee_paid_by,
        hash: tx_hash_hex,
        status: "committed".to_string(),
        // A transaction the local store has indexed is no longer provisional.
        pool_status: None,
        interpretation: None,
        pending_since: None,
        block_number: Some(block_number),
        block_hash: Some(format!("0x{}", hex::encode(&block_hash))),
        index: Some(tx_idx),
        inputs_count,
        outputs_count,
        fee,
        fee_rate,
        tx_size: final_tx_size,
        cycles,
        cycles_status,
        confirmations: Some(confirmations),
        is_cellbase,
        timestamp: Some(timestamp),
        inputs_capacity: Some(inputs_capacity.to_string()),
        outputs_capacity: Some(outputs_capacity.to_string()),
        inputs_used_capacity: Some(inputs_occupied_capacity.to_string()),
        outputs_used_capacity: Some(outputs_occupied_capacity.to_string()),
        script_groups,
        witness_details,
        header_deps,
        cellbase_witness,
        inputs,
        outputs,
        witnesses,
        witnesses_available,
        dotcell_names,
    })
}

/// Build the `/tx/{hash}` response's inputs and outputs from a transaction the
/// shared pool resolver has already resolved — every input of it: the caller
/// answers 503 while any is not.
///
/// The previous store-based lookup (live cell, else consumed cell) is gone: an
/// uncommitted transaction's inputs are resolved in exactly ONE place — the
/// pool resolver's fixed order of snapshot parent, then the parent transaction
/// from the node — so the pending view and the address-page pool rows can
/// never disagree about what a transaction spends.
///
/// `block_number` is the committing block of a committed-awaiting-index
/// transaction and `None` for one still in the pool: only block 0's cells can
/// be the genesis burn cell.
fn build_inputs_outputs_from_pool_tx(
    rpc_tx: &RpcTransactionView,
    resolved: &crate::pool::ResolvedPoolTx,
    network: &str,
    read_network: ckbadger_indexer::parser::registry::Network,
    block_number: Option<i64>,
    virtual_occupied: i128,
) -> Result<PendingTxIoBundle, ApiRouteError> {
    let mut inputs_capacity: u128 = 0;
    let mut inputs_occupied_capacity: u128 = 0;
    let mut dao_compensation: u128 = 0;

    let inputs = resolved
        .inputs
        .iter()
        .map(|input| -> Result<TransactionInputResponse, ApiRouteError> {
            let index = if resolved.is_cellbase && input.cell.is_none() {
                // The cellbase pseudo-input's 0xffffffff, rendered exactly as
                // the committed path renders it (`as i32`, i.e. -1), so the
                // same transaction reads the same before and after indexing.
                input.previous_output_index as i32
            } else {
                i32::try_from(input.previous_output_index).map_err(|_| {
                    ApiError::internal(format!(
                        "previous output index {} exceeds i32 for tx 0x{}",
                        input.previous_output_index,
                        hex::encode(resolved.tx_hash)
                    ))
                })?
            };
            let previous_output = Some(PreviousOutput {
                tx_hash: format!("0x{}", hex::encode(input.previous_tx_hash)),
                index,
            });

            let Some(cell) = input.cell.as_ref() else {
                if !resolved.is_cellbase {
                    return Err(ApiError::internal(format!(
                        "unresolved input 0x{}:{} reached the response builder for tx 0x{}",
                        hex::encode(input.previous_tx_hash),
                        input.previous_output_index,
                        hex::encode(resolved.tx_hash)
                    )));
                }
                // The cellbase pseudo-input spends no cell.
                return Ok(TransactionInputResponse {
                    lock_args_decoded: None,
                    lock_args_decode_error: None,
                    display: None,
                    previous_output,
                    since: input.since.clone(),
                    capacity: None,
                    used_capacity: None,
                    lock: None,
                    r#type: None,
                    address: None,
                    cell_type: None,
                    dao_phase: None,
                });
            };

            inputs_capacity += cell.capacity as u128;
            if let Some(compensation) = cell.dao_compensation {
                dao_compensation += u128::try_from(compensation).map_err(|_| {
                    ApiError::internal(format!(
                        "negative DAO compensation {compensation} for input 0x{}:{} of tx 0x{}",
                        hex::encode(input.previous_tx_hash),
                        input.previous_output_index,
                        hex::encode(resolved.tx_hash)
                    ))
                })?;
            }
            let occupied_bytes = occupied_capacity_bytes(
                cell.lock_args.len(),
                cell.type_code_hash
                    .as_ref()
                    .map(|_| cell.type_args.as_deref().unwrap_or(&[]).len()),
                cell.data.len(),
            );
            inputs_occupied_capacity += occupied_bytes as u128;

            let lock_hash_type_str = hash_type_to_str(cell.lock_hash_type).ok_or_else(|| {
                ApiError::internal(format!(
                    "unknown lock hash_type {} for resolved pool input",
                    cell.lock_hash_type
                ))
            })?;
            let lock = Some(ScriptResponse {
                code_hash: format!("0x{}", hex::encode(&cell.lock_code_hash)),
                hash_type: lock_hash_type_str.to_string(),
                args: format!("0x{}", hex::encode(&cell.lock_args)),
            });

            let type_script = cell
                .type_code_hash
                .as_ref()
                .map(|type_code_hash| -> Result<ScriptResponse, ApiRouteError> {
                    // The node returned the script itself, so the hash_type is
                    // known exactly — no store lookup, no "unknown" label.
                    let hash_type = cell.type_hash_type.ok_or_else(|| {
                        ApiError::internal(
                            "resolved pool input has a type code_hash without a hash_type"
                                .to_string(),
                        )
                    })?;
                    let hash_type_str = hash_type_to_str(hash_type).ok_or_else(|| {
                        ApiError::internal(format!(
                            "unknown type hash_type {hash_type} for resolved pool input"
                        ))
                    })?;
                    Ok(ScriptResponse {
                        code_hash: format!("0x{}", hex::encode(type_code_hash)),
                        hash_type: hash_type_str.to_string(),
                        args: format!(
                            "0x{}",
                            hex::encode(cell.type_args.as_deref().unwrap_or(&[]))
                        ),
                    })
                })
                .transpose()?;

            let cell_type =
                super::transaction_structure::cell_type(read_network, type_script.as_ref())?;
            let dao_phase = dao_phase(
                Some(&cell_type),
                DaoPhaseSource::Data(&cell.data),
                &input.previous_tx_hash,
                input.previous_output_index,
            )?;
            Ok(TransactionInputResponse {
                lock_args_decoded: None,
                lock_args_decode_error: None,
                display: None,
                previous_output,
                since: input.since.clone(),
                capacity: Some(cell.capacity.to_string()),
                used_capacity: Some(occupied_bytes.to_string()),
                lock,
                cell_type: Some(cell_type),
                dao_phase,
                r#type: type_script,
                address: Some(cell_owner_address(
                    &format!(
                        "input 0x{}:{} of tx 0x{}",
                        hex::encode(input.previous_tx_hash),
                        input.previous_output_index,
                        hex::encode(resolved.tx_hash)
                    ),
                    &cell.lock_script_hash,
                    &cell.lock_code_hash,
                    cell.lock_hash_type,
                    &cell.lock_args,
                    network,
                )?),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let mut outputs_capacity: u128 = 0;
    let mut outputs_occupied_capacity: u128 = 0;
    let outputs = resolved
        .outputs
        .iter()
        .enumerate()
        .map(
            |(output_index, cell)| -> Result<TransactionOutputResponse, ApiRouteError> {
                outputs_capacity += cell.capacity as u128;
                let occupied = occupied_capacity_bytes(
                    cell.lock_args.len(),
                    cell.type_code_hash
                        .as_ref()
                        .map(|_| cell.type_args.as_deref().unwrap_or(&[]).len()),
                    cell.data.len(),
                );
                outputs_occupied_capacity += occupied as u128;

                let lock_hash_type_str =
                    hash_type_to_str(cell.lock_hash_type).ok_or_else(|| {
                        ApiError::internal(format!(
                            "unknown lock hash_type {} for pool output",
                            cell.lock_hash_type
                        ))
                    })?;
                let type_script = cell
                    .type_code_hash
                    .as_ref()
                    .map(|type_code_hash| -> Result<ScriptResponse, ApiRouteError> {
                        let hash_type = cell.type_hash_type.ok_or_else(|| {
                            ApiError::internal(
                                "pool output has a type code_hash without a hash_type".to_string(),
                            )
                        })?;
                        let hash_type_str = hash_type_to_str(hash_type).ok_or_else(|| {
                            ApiError::internal(format!(
                                "unknown type hash_type {hash_type} for pool output"
                            ))
                        })?;
                        Ok(ScriptResponse {
                            code_hash: format!("0x{}", hex::encode(type_code_hash)),
                            hash_type: hash_type_str.to_string(),
                            args: format!(
                                "0x{}",
                                hex::encode(cell.type_args.as_deref().unwrap_or(&[]))
                            ),
                        })
                    })
                    .transpose()?;

                let is_satoshi = block_number == Some(0)
                    && ckbadger_common::burn_policy::burn_policy(network)
                        .is_some_and(|p| cell.lock_args.as_slice() == p.lock_args);
                let (cell_type, virtual_occupied_capacity) = if is_satoshi {
                    (
                        Some("genesis_special_burn".to_string()),
                        Some(virtual_occupied.to_string()),
                    )
                } else {
                    (
                        Some(super::transaction_structure::cell_type(
                            read_network,
                            type_script.as_ref(),
                        )?),
                        None,
                    )
                };

                let dao_phase = dao_phase(
                    cell_type.as_deref(),
                    DaoPhaseSource::Data(&cell.data),
                    &resolved.tx_hash,
                    u32::try_from(output_index).map_err(|_| {
                        ApiError::internal(format!(
                            "pending transaction 0x{} has an output index {output_index} past u32",
                            hex::encode(resolved.tx_hash)
                        ))
                    })?,
                )?;
                Ok(TransactionOutputResponse {
                    display: None,
                    status: Some("pending".into()),
                    consumed_by_tx: None,
                    is_change: false,
                    code_cell: None,
                    lock_args_decoded: None,
                    lock_args_decode_error: None,
                    capacity: cell.capacity.to_string(),
                    used_capacity: occupied.to_string(),
                    virtual_used_capacity: virtual_occupied_capacity,
                    cell_type,
                    dao_phase,
                    lock: Some(ScriptResponse {
                        code_hash: format!("0x{}", hex::encode(&cell.lock_code_hash)),
                        hash_type: lock_hash_type_str.to_string(),
                        args: format!("0x{}", hex::encode(&cell.lock_args)),
                    }),
                    r#type: type_script,
                    address: cell_owner_address(
                        &format!(
                            "output {output_index} of tx 0x{}",
                            hex::encode(resolved.tx_hash)
                        ),
                        &cell.lock_script_hash,
                        &cell.lock_code_hash,
                        cell.lock_hash_type,
                        &cell.lock_args,
                        network,
                    )?,
                })
            },
        )
        .collect::<Result<Vec<_>, _>>()?;

    let fee = compute_tx_fee_from_io(
        inputs_capacity,
        dao_compensation,
        outputs_capacity,
        resolved.is_cellbase,
        block_number,
        &resolved.tx_hash,
    )?;

    Ok(PendingTxIoBundle {
        inputs,
        outputs,
        inputs_capacity,
        outputs_capacity,
        inputs_used_capacity: inputs_occupied_capacity,
        outputs_used_capacity: outputs_occupied_capacity,
        fee,
        witnesses: resolved.witnesses.clone(),
        witnesses_available: true,
        dotcell_names: dotcell_names_for_tx(rpc_tx, read_network)?,
    })
}

fn required_committed_input_cell(
    domain_store: &ckbadger_store::CkbadgerStore,
    cells_store: &ckbadger_store::CkbadgerStore,
    tx_hash: &[u8],
    output_index: i16,
    context: &str,
) -> Result<ckbadger_store::types::PositionedCellInfo, ApiRouteError> {
    if let Some(cell) = domain_store
        .get_cell(tx_hash, output_index, cells_store)
        .map_err(|error| {
            ApiError::internal(format!(
                "live input cell read failed while {context}: {error}"
            ))
        })?
    {
        return Ok(cell);
    }
    domain_store
        .get_consumed_cell(tx_hash, output_index, cells_store)
        .map_err(|error| {
            ApiError::internal(format!(
                "consumed input cell read failed while {context}: {error}"
            ))
        })?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "missing indexed input cell while {context}: outpoint=0x{}:{}",
                hex::encode(tx_hash),
                output_index
            ))
        })
}

fn required_output_data_size(
    outputs_data: &[String],
    output_index: usize,
    context: &str,
) -> Result<usize, ApiRouteError> {
    let data = outputs_data.get(output_index).ok_or_else(|| {
        ApiError::internal(format!(
            "missing output data for {context}, output_index={output_index}"
        ))
    })?;
    decode_hex_bytes_with_context(data, "output.data", context, None).map(|bytes| bytes.len())
}

/// Build inputs/outputs from CKB node's RocksDB transaction view.
#[allow(clippy::too_many_arguments)]
fn build_inputs_outputs_from_ckb(
    tx_view: &ckb_types::core::TransactionView,
    reader: &ckb_store_reader::CkbChainReader,
    core_store: &ckbadger_store::CkbadgerStore,
    cells_store: &ckbadger_store::CkbadgerStore,
    network: &str,
    read_network: ckbadger_indexer::parser::registry::Network,
    block_number: i64,
    virtual_occupied: i128,
) -> Result<TxIoBundle, ApiRouteError> {
    let rpc_tx = ckb_store_reader::convert_transaction_view(tx_view);
    let witnesses = rpc_tx.witnesses.clone();
    let dotcell_names = dotcell_names_for_tx(&rpc_tx, read_network)?;

    let mut inputs_capacity: u128 = 0;
    let mut inputs_occupied_capacity: u128 = 0;
    // whether a bulk build is open, read once, at the first consumed Nervos DAO cell
    let bulk_build_open = std::cell::Cell::new(None);

    let inputs: Vec<TransactionInputResponse> = rpc_tx
        .inputs
        .iter()
        .map(|input| -> Result<TransactionInputResponse, ApiRouteError> {
            let prev_tx_hash_hex = &input.previous_output.tx_hash;
            let prev_index_hex = &input.previous_output.index;
            let input_context = format!(
                "building input for tx=0x{} prev_outpoint=({}, {})",
                hex::encode(tx_view.hash().raw_data()),
                prev_tx_hash_hex,
                prev_index_hex
            );
            let prev_index = u32::from_str_radix(
                prev_index_hex.strip_prefix("0x").unwrap_or(prev_index_hex),
                16,
            )
            .map_err(|e| {
                ApiError::internal(format!(
                    "invalid previous_output.index while {}: value='{}', error={}",
                    input_context, prev_index_hex, e
                ))
            })?;

            let since = &input.since;

            // Try to look up the previous output cell for capacity/lock info
            let prev_tx_hash_bytes = decode_hex_bytes_with_context(
                prev_tx_hash_hex,
                "input.previous_output.tx_hash",
                &input_context,
                Some(32),
            )?;

            // Cellbase input: prev_tx_hash is all zeros, index is 0xffffffff.
            // No previous cell exists to look up.
            let is_cellbase_input = prev_tx_hash_bytes.iter().all(|&b| b == 0);

            let (capacity, used_capacity, lock, type_script, address) = if is_cellbase_input {
                (None, None, None, None, None)
            } else {
                // Try live cells first, then consumed cells in our store
                let prev_index_i16 = i16::try_from(prev_index).map_err(|_| {
                    ApiError::internal(format!(
                        "output index {} exceeds i16 range while {}",
                        prev_index, input_context
                    ))
                })?;
                let cell_info = required_committed_input_cell(
                    core_store,
                    cells_store,
                    &prev_tx_hash_bytes,
                    prev_index_i16,
                    &input_context,
                )?;

                let info = cell_info;
                let cap = info.capacity as u128;
                inputs_capacity += cap;

                let occ = occupied_capacity_bytes(
                    info.lock_args.len(),
                    info.type_code_hash
                        .as_ref()
                        .map(|_| info.type_args.as_deref().unwrap_or(&[]).len()),
                    info.data_size as usize,
                );
                inputs_occupied_capacity += occ as u128;

                let lock_hash_type_str =
                    hash_type_to_str(info.lock_hash_type).ok_or_else(|| {
                        ApiError::internal(format!(
                            "unknown lock hash_type {} for input cell",
                            info.lock_hash_type
                        ))
                    })?;
                let lock_resp = ScriptResponse {
                    code_hash: format!("0x{}", hex::encode(info.lock_code_hash)),
                    hash_type: lock_hash_type_str.to_string(),
                    args: format!("0x{}", hex::encode(&info.lock_args)),
                };
                let type_resp = info
                    .type_code_hash
                    .as_ref()
                    .map(|type_code_hash| -> Result<ScriptResponse, ApiRouteError> {
                        Ok(ScriptResponse {
                            code_hash: format!("0x{}", hex::encode(type_code_hash)),
                            hash_type: info
                                .type_hash_type
                                .and_then(hash_type_to_str)
                                .ok_or_else(|| {
                                    ApiError::internal(format!(
                                        "missing or invalid stored type hash_type {:?} while {}",
                                        info.type_hash_type, input_context
                                    ))
                                })?
                                .to_string(),
                            args: format!(
                                "0x{}",
                                hex::encode(info.type_args.as_deref().unwrap_or(&[]))
                            ),
                        })
                    })
                    .transpose()?;

                let addr = cell_owner_address(
                    &input_context,
                    &info.lock_script_hash(),
                    &info.lock_code_hash,
                    info.lock_hash_type,
                    &info.lock_args,
                    network,
                )?;

                (
                    Some(cap.to_string()),
                    Some(occ.to_string()),
                    Some(lock_resp),
                    type_resp,
                    Some(addr),
                )
            };

            let cell_type = if capacity.is_some() {
                Some(super::transaction_structure::cell_type(
                    read_network,
                    type_script.as_ref(),
                )?)
            } else {
                None
            };
            let display =
                if super::transaction_cells::has_display(read_network, type_script.as_ref())
                    .map_err(|e| ApiError::internal(format!("{input_context}: {e}")))?
                {
                    let hash: [u8; 32] = prev_tx_hash_bytes
                        .as_slice()
                        .try_into()
                        .expect("validated input hash");
                    let previous = reader
                        .get_transaction(&hash)
                        .map_err(ApiError::node_store)?
                        .ok_or_else(|| {
                            ApiError::internal(format!(
                                "missing CKB RocksDB input transaction while {input_context}"
                            ))
                        })?;
                    let data = previous
                        .outputs_data()
                        .get(prev_index as usize)
                        .ok_or_else(|| {
                            ApiError::internal(format!(
                                "missing CKB RocksDB input data while {input_context}"
                            ))
                        })?
                        .raw_data();
                    // The witness at the consumed cell's own index in the
                    // transaction that created it: the one read's (a `.cell`
                    // name's records).
                    let own_witness = previous
                        .witnesses()
                        .get(prev_index as usize)
                        .map(|witness| witness.raw_data());
                    super::transaction_cells::from_parts(
                        core_store,
                        read_network,
                        type_script.as_ref(),
                        &data,
                        super::transaction_cells::ProtocolRead::OwnWitness(own_witness.as_deref()),
                        true,
                    )
                    .map_err(|e| ApiError::internal(format!("{input_context} display: {e:#}")))?
                } else {
                    None
                };
            // a consumed Nervos DAO cell's phase is the indexer's record of it (no read of
            // its creating transaction: lane J6, fourth round)
            let dao_phase = dao_phase(
                cell_type.as_deref(),
                DaoPhaseSource::Recorded {
                    store: core_store,
                    bulk_build_open: &bulk_build_open,
                },
                &prev_tx_hash_bytes,
                prev_index,
            )?;

            Ok(TransactionInputResponse {
                lock_args_decoded: None,
                lock_args_decode_error: None,
                display,
                previous_output: Some(PreviousOutput {
                    tx_hash: prev_tx_hash_hex.clone(),
                    index: prev_index as i32,
                }),
                since: since.clone(),
                cell_type,
                dao_phase,
                capacity,
                used_capacity,
                lock,
                r#type: type_script,
                address,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let mut outputs_capacity: u128 = 0;
    let mut outputs_occupied_capacity: u128 = 0;

    let tx_hash: Vec<u8> = tx_view.hash().raw_data().to_vec();
    let outputs: Vec<TransactionOutputResponse> = rpc_tx
        .outputs
        .iter()
        .enumerate()
        .map(
            |(output_idx, output)| -> Result<TransactionOutputResponse, ApiRouteError> {
                let output_context = format!(
                    "building output for tx=0x{} output_index={}",
                    hex::encode(&tx_hash),
                    output_idx
                );
                let cap_hex = &output.capacity;
                let cap =
                    parse_u64_hex_field_with_context(cap_hex, "output.capacity", &output_context)?;
                outputs_capacity += cap as u128;

                let lock = &output.lock;
                let code_hash_bytes = decode_hex_bytes_with_context(
                    &lock.code_hash,
                    "output.lock.code_hash",
                    &output_context,
                    Some(32),
                )?;
                let ht = parse_hash_type_label_to_i16(&lock.hash_type)?;
                let args_bytes = decode_hex_bytes_with_context(
                    &lock.args,
                    "output.lock.args",
                    &output_context,
                    None,
                )?;

                let lock_resp = ScriptResponse {
                    code_hash: lock.code_hash.clone(),
                    hash_type: lock.hash_type.clone(),
                    args: lock.args.clone(),
                };

                let lock_hash = crate::utils::address::compute_script_hash(
                    &code_hash_bytes,
                    u8::try_from(ht).map_err(|_| {
                        ApiError::internal(format!(
                            "lock hash_type {ht} is no byte while {output_context}"
                        ))
                    })?,
                    &args_bytes,
                );
                let address = cell_owner_address(
                    &output_context,
                    &lock_hash,
                    &code_hash_bytes,
                    ht,
                    &args_bytes,
                    network,
                )?;

                let type_resp = output.type_.as_ref().map(|t| ScriptResponse {
                    code_hash: t.code_hash.clone(),
                    hash_type: t.hash_type.clone(),
                    args: t.args.clone(),
                });

                let type_args_len = output
                    .type_
                    .as_ref()
                    .map(|t| {
                        decode_hex_bytes_with_context(
                            &t.args,
                            "output.type.args",
                            &output_context,
                            None,
                        )
                        .map(|v| v.len())
                    })
                    .transpose()?;

                let data_size =
                    required_output_data_size(&rpc_tx.outputs_data, output_idx, &output_context)?;

                let occ = occupied_capacity_bytes(args_bytes.len(), type_args_len, data_size);
                outputs_occupied_capacity += occ as u128;

                let is_satoshi = block_number == 0
                    && ckbadger_common::burn_policy::burn_policy(network)
                        .is_some_and(|p| args_bytes.as_slice() == p.lock_args);
                let (cell_type, virtual_occupied_capacity) = if is_satoshi {
                    (
                        Some("genesis_special_burn".to_string()),
                        Some(virtual_occupied.to_string()),
                    )
                } else {
                    (
                        Some(super::transaction_structure::cell_type(
                            read_network,
                            type_resp.as_ref(),
                        )?),
                        None,
                    )
                };

                let own_witness = rpc_tx
                    .witnesses
                    .get(output_idx)
                    .map(|witness| {
                        decode_hex_bytes_with_context(witness, "witness", &output_context, None)
                    })
                    .transpose()?;
                let data = decode_hex_bytes_with_context(
                    &rpc_tx.outputs_data[output_idx],
                    "output.data",
                    &output_context,
                    None,
                )?;
                let display = super::transaction_cells::from_parts(
                    core_store,
                    read_network,
                    type_resp.as_ref(),
                    &data,
                    super::transaction_cells::ProtocolRead::OwnWitness(own_witness.as_deref()),
                    true,
                )
                .map_err(|e| ApiError::internal(format!("{output_context} display: {e:#}")))?;
                let dao_phase = dao_phase(
                    cell_type.as_deref(),
                    DaoPhaseSource::Data(&data),
                    &tx_hash,
                    u32::try_from(output_idx).map_err(|_| {
                        ApiError::internal(format!("{output_context}: output index past u32"))
                    })?,
                )?;

                Ok(TransactionOutputResponse {
                    display,
                    status: None,
                    consumed_by_tx: None,
                    is_change: false,
                    code_cell: None,
                    lock_args_decoded: None,
                    lock_args_decode_error: None,
                    capacity: cap.to_string(),
                    used_capacity: occ.to_string(),
                    virtual_used_capacity: virtual_occupied_capacity,
                    cell_type,
                    dao_phase,
                    lock: Some(lock_resp),
                    r#type: type_resp,
                    address,
                })
            },
        )
        .collect::<Result<Vec<_>, _>>()?;

    Ok((
        inputs,
        outputs,
        inputs_capacity,
        outputs_capacity,
        inputs_occupied_capacity,
        outputs_occupied_capacity,
        witnesses,
        true,
        dotcell_names,
    ))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellDepResponse {
    pub out_point_tx_hash: String,
    pub out_point_index: i32,
    pub dep_type: String,
    pub resolved_cells: Vec<super::transaction_structure::ResolvedDependencyCell>,
    pub script_hashes: Vec<String>,
    /// Union of the members' `outputLockScriptHashes` (TX-14).
    pub output_lock_script_hashes: Vec<String>,
}

async fn get_cell_deps(
    State(state): State<Arc<AppState>>,
    Path(hash): Path<String>,
) -> ApiResult<Vec<CellDepResponse>> {
    let hash_bytes = parse_hash32(&hash, "transaction hash")?;
    let mut tx_hash = [0u8; 32];
    tx_hash.copy_from_slice(&hash_bytes);

    if state
        .store
        .get_tx_location(&hash_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .is_none()
        && state.pool_mirror.load().records.contains_key(&tx_hash)
    {
        return Err(ApiError::bad_request(format!(
            "Cell deps for pending transaction {hash} are not committed"
        )));
    }

    // Cell deps are read from the CKB node's own RocksDB. Without that reader
    // the endpoint has no data source at all, so fail loudly instead of
    // shipping a silent `[]` that is indistinguishable from "no deps".
    let Some(store) = state.ckb_store.as_ref() else {
        return Err(ApiError::internal(format!(
            "cell deps for {} unavailable: CKB RocksDB reader is not open; check the configured CKB db path",
            hash
        )));
    };

    if let Some(tx_view) = store
        .get_transaction(&tx_hash)
        .map_err(ApiError::node_store)?
    {
        return ok(super::transaction_structure::resolved_dependencies(
            &tx_view,
            store,
            &state.store,
        )
        .map_err(|e| ApiError::internal(format!("cell deps for {hash}: {e}")))?);
    }

    if state
        .store
        .get_tx_location(&hash_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .is_some()
    {
        Err(ApiError::internal(format!(
            "canonical transaction {hash} missing from CKB RocksDB"
        )))
    } else if state.pool_mirror.load().records.contains_key(&tx_hash) {
        Err(ApiError::bad_request(format!(
            "Cell deps for pending transaction {hash} are not committed"
        )))
    } else {
        Err(ApiError::not_found("Transaction not found"))
    }
}

async fn get_cycles_status(
    State(state): State<Arc<AppState>>,
    Path(hash): Path<String>,
) -> ApiResult<CyclesStatusResponse> {
    let hash_bytes = parse_hash32(&hash, "transaction hash")?;
    if let Some(response) = stored_cycles_response(load_tx_cycles_state(&state, &hash_bytes).await?)
    {
        return ok(response);
    }
    if !state.cycles_client.is_enabled() {
        return ok(CyclesStatusResponse {
            status: CyclesStatus::Failed,
            cycles: None,
            error: Some("Cycles task dispatch unavailable: worker not connected".into()),
        });
    }
    ok(cycles_enqueue_response(
        state.cycles_client.enqueue_task(&hash).await,
    ))
}

async fn trigger_cycles_calculation(
    State(state): State<Arc<AppState>>,
    Path(hash): Path<String>,
    read_view: Option<Extension<RequestReadView>>,
    wait: RequestWait,
) -> ApiResult<CyclesStatusResponse> {
    let hash_bytes = parse_hash32(&hash, "transaction hash")?;
    if let Some(response) = stored_cycles_response(load_tx_cycles_state(&state, &hash_bytes).await?)
    {
        return ok(response);
    }
    if let Err(error) = state.cycles_client.enqueue_task(&hash).await {
        return ok(CyclesStatusResponse {
            status: CyclesStatus::Failed,
            cycles: None,
            error: Some(error),
        });
    }
    // Completion is the canonical indexer-written group record, not an IPC
    // notification whose RocksDB secondary view may not yet be visible. Drop
    // this request's pin before waiting for catch-up to reveal that record.
    if let Some(Extension(view)) = read_view {
        view.release();
    }
    ok(wait_cycles_result(&state, &hash_bytes, &wait).await?)
}

#[derive(Debug, Clone)]
enum StoredCycles {
    Complete(i64),
    Failed { total: Option<i64>, error: String },
    Paused { total: Option<i64>, fork_point: u64 },
    Pending,
}

fn stored_cycles_response(state: Option<StoredCycles>) -> Option<CyclesStatusResponse> {
    Some(match state {
        Some(StoredCycles::Complete(cycles)) => CyclesStatusResponse {
            status: CyclesStatus::Done,
            cycles: Some(cycles),
            error: None,
        },
        Some(StoredCycles::Failed { total, error }) => CyclesStatusResponse {
            status: CyclesStatus::Failed,
            cycles: total,
            error: Some(error),
        },
        Some(StoredCycles::Paused { total, fork_point }) => CyclesStatusResponse {
            status: CyclesStatus::Paused,
            cycles: total,
            error: Some(format!(
                "Indexer paused on a deep fork above block {fork_point}"
            )),
        },
        Some(StoredCycles::Pending) => return None,
        None => CyclesStatusResponse {
            status: CyclesStatus::NotFound,
            cycles: None,
            error: Some("Transaction not found".into()),
        },
    })
}

async fn load_tx_cycles_state(
    state: &Arc<AppState>,
    hash_bytes: &[u8],
) -> Result<Option<StoredCycles>, ApiRouteError> {
    let state = state.clone();
    let hash = hash_bytes.to_vec();
    tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        // Every poll pins only its bounded multi-CF read, never the sleep.
        let _view = ckbadger_store::read_view::acquire_read();
        let store = &state.store;
        let Some((block, _, entry)) = store.get_tx_by_hash(&hash)? else {
            return Ok(None);
        };
        anyhow::ensure!(
            !entry.cycles.is_some_and(|cycles| cycles < -1),
            "invalid stored cycles {:?} for transaction 0x{}",
            entry.cycles,
            hex::encode(&hash)
        );
        if entry.is_cellbase || block == 0 {
            anyhow::ensure!(
                entry.cycles.is_none_or(|cycles| cycles == 0),
                "execution-exempt transaction 0x{} at block {block} has nonzero stored cycles {:?}",
                hex::encode(&hash),
                entry.cycles
            );
            return Ok(Some(StoredCycles::Complete(0)));
        }
        Ok(Some(match store.get_tx_group_cycles_record(&hash)? {
            Some(ckbadger_common::cycles_task::TxGroupCyclesRecord::Complete(result)) => {
                StoredCycles::Complete(result.cycles)
            }
            Some(ckbadger_common::cycles_task::TxGroupCyclesRecord::Failed { failure, .. }) => {
                StoredCycles::Failed {
                    total: entry.cycles.filter(|cycles| *cycles > 0),
                    error: failure.to_string(),
                }
            }
            None if entry.cycles == Some(-1) => anyhow::bail!(
                "failed cycles sentinel lacks group failure record: tx=0x{}, block={block}",
                hex::encode(&hash)
            ),
            None => match cycles_replay_paused_by_deep_fork(&state, block)? {
                Some(fork_point) => StoredCycles::Paused {
                    total: entry.cycles.filter(|cycles| *cycles > 0),
                    fork_point,
                },
                None => StoredCycles::Pending,
            },
        }))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))
}

async fn wait_cycles_result(
    state: &Arc<AppState>,
    hash_bytes: &[u8],
    wait: &RequestWait,
) -> Result<CyclesStatusResponse, ApiRouteError> {
    let deadline = Instant::now() + state.cycles_client.wait_timeout();
    loop {
        if let Some(response) =
            stored_cycles_response(load_tx_cycles_state(state, hash_bytes).await?)
        {
            return Ok(response);
        }
        if Instant::now() >= deadline {
            return Ok(CyclesStatusResponse {
                status: CyclesStatus::Calculating,
                cycles: None,
                error: None,
            });
        }
        wait.sleep(state.cycles_client.poll_interval()).await;
    }
}

fn cycles_enqueue_response(enqueue_result: Result<(), String>) -> CyclesStatusResponse {
    match enqueue_result {
        Ok(()) => CyclesStatusResponse {
            status: CyclesStatus::Queued,
            cycles: None,
            error: None,
        },
        Err(e) => CyclesStatusResponse {
            status: CyclesStatus::Failed,
            cycles: None,
            error: Some(e),
        },
    }
}

/// The block the node stores the transaction in; `Ok(None)` without a node
/// reader or when the node does not store it, an error when the read fails.
fn lookup_tx_block_number_in_ckb_store(
    ckb_store: Option<&Arc<ckb_store_reader::CkbChainReader>>,
    hash_bytes: &[u8],
) -> Result<Option<u64>, ApiRouteError> {
    if hash_bytes.len() != 32 {
        return Ok(None);
    }

    let Some(store) = ckb_store else {
        return Ok(None);
    };
    let mut tx_hash = [0u8; 32];
    tx_hash.copy_from_slice(hash_bytes);
    Ok(store
        .get_transaction_with_block_number(&tx_hash)
        .map_err(ApiError::node_store)?
        .map(|(_, block_number)| block_number))
}

fn missing_tx_lookup_error(hash_bytes: &[u8], ckb_block_number: Option<u64>) -> ApiRouteError {
    let tx_hash_hex = format!("0x{}", hex::encode(hash_bytes));
    match ckb_block_number {
        Some(block_number) => ApiError::internal(format!(
            "transaction exists in CKB RocksDB but tx index mapping is missing: tx_hash={}, block_number={}; fix indexer write/read logic, then rebuild ckbadger RocksDB and re-sync from genesis",
            tx_hash_hex, block_number
        )),
        None => ApiError::not_found("Transaction not found"),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LifecyclePhase {
    Pending,
    Committed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LifecycleBlockInfo {
    pub block_number: i64,
    pub block_hash: String,
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionLifecycleResponse {
    pub hash: String,
    pub phase: LifecyclePhase,
    pub proposal_id: String,
    /// Main-chain block whose proposal zone carried this transaction's short id.
    /// For a proposal that arrived through an embedded uncle this is still the
    /// containing main-chain block — that is the block the commitment window is
    /// measured against — and `proposed_in_uncle` names the uncle itself.
    pub proposed_in: Option<LifecycleBlockInfo>,
    /// The embedded uncle that actually listed the short id, when the containing
    /// block's own proposal zone did not. `None` for directly proposed txs.
    pub proposed_in_uncle: Option<LifecycleUncleInfo>,
    pub committed_in: Option<LifecycleBlockInfo>,
    pub commitment_distance: Option<i64>,
    pub commitment_window: CommitmentWindow,
    pub is_cellbase: bool,
    pub confirmations: Option<i64>,
}

/// Identity of an uncle block that carried a transaction's proposal.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LifecycleUncleInfo {
    /// The uncle's own header block number (not the containing block's).
    pub block_number: i64,
    pub block_hash: String,
}

/// Where a committed transaction's proposal was found inside the
/// `[commit - 10, commit - 2]` window.
struct ProposalWindowHit {
    /// Main-chain block whose proposal zone (own or uncle-borne) carried the short id.
    block_number: i64,
    block_hash: Vec<u8>,
    timestamp: i64,
    /// `(uncle block number, uncle block hash)` when the short id came from an
    /// uncle embedded in `block_number`.
    uncle: Option<(i64, Vec<u8>)>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitmentWindow {
    pub close: i64,
    pub far: i64,
}

impl From<ProposalWindow> for CommitmentWindow {
    fn from(window: ProposalWindow) -> Self {
        Self {
            close: window.closest(),
            far: window.farthest(),
        }
    }
}

fn find_proposal_window_hit(
    store: &ckbadger_store::CkbadgerStore,
    ckb_store: &ckb_store_reader::CkbChainReader,
    window: ProposalWindow,
    commit_block_number: i64,
    hash_bytes: &[u8],
) -> Result<Option<ProposalWindowHit>, ApiRouteError> {
    let short_hash = &hash_bytes[..10];
    let mut headers = std::collections::HashMap::new();
    let zone_of = |bn: i64| -> Result<Option<Vec<ZoneProposal>>, ApiRouteError> {
        let context = format!(
            "transaction 0x{} proposal block {bn}",
            hex::encode(hash_bytes)
        );
        let header = store
            .get_block_header(bn)
            .map_err(|error| ApiError::internal(format!("{context} header read: {error}")))?
            .ok_or_else(|| ApiError::internal(format!("{context}: missing header")))?;
        let hash: [u8; 32] = header.hash.as_slice().try_into().map_err(|_| {
            ApiError::internal(format!(
                "{context}: invalid header hash length {}",
                header.hash.len()
            ))
        })?;
        let block = ckb_store
            .get_block(&hash)
            .map_err(ApiError::node_store)?
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "{context}: block 0x{} missing from node DB",
                    hex::encode(hash)
                ))
            })?;
        headers.insert(bn, (header.hash, header.timestamp));
        Ok(Some(block_proposal_zone(&block)))
    };
    let Some(hit) = earliest_proposal_in_window(window, commit_block_number, short_hash, zone_of)?
    else {
        return Ok(None);
    };
    let (block_hash, timestamp) = headers.remove(&hit.block_number).ok_or_else(|| {
        ApiError::internal(format!(
            "proposal hit missing its header: block={}",
            hit.block_number
        ))
    })?;
    Ok(Some(ProposalWindowHit {
        block_number: hit.block_number,
        block_hash,
        timestamp,
        uncle: hit.uncle.map(|uncle| (uncle.number, uncle.hash.to_vec())),
    }))
}

#[instrument(skip(state), level = "debug")]
async fn get_transaction_lifecycle(
    State(state): State<Arc<AppState>>,
    Path(hash): Path<String>,
) -> ApiResult<TransactionLifecycleResponse> {
    let hash_bytes = parse_hash32(&hash, "transaction hash")?;
    let window = state.consensus().await?.tx_proposal_window;

    let short_hash = if hash_bytes.len() >= 10 {
        hash_bytes[..10].to_vec()
    } else {
        return Err(ApiError::bad_request("Transaction hash too short"));
    };

    // Query transaction info from store
    let store = state.store.clone();
    let hash_c = hash_bytes.clone();
    let tx_result = tokio::task::spawn_blocking(move || store.get_tx_by_hash(&hash_c))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let (commit_block_number, is_cellbase, commit_timestamp) = match tx_result {
        Some((block_num, _, entry)) => (block_num, entry.is_cellbase, entry.timestamp),
        None => {
            if let Some(tx_lookup) = fetch_transaction_lookup(&state.node_rpc, &hash)
                .await
                .map_err(ApiError::internal)?
            {
                if tx_lookup.is_pending_like() {
                    return Err(ApiError::bad_request(pending_transaction_resource_error(
                        &hash,
                        tx_lookup.status_str(),
                        "Lifecycle data",
                    )));
                }
            }
            return ok(TransactionLifecycleResponse {
                hash: format!("0x{}", hex::encode(&hash_bytes)),
                phase: LifecyclePhase::Pending,
                proposal_id: format!("0x{}", hex::encode(&short_hash)),
                proposed_in: None,
                proposed_in_uncle: None,
                committed_in: None,
                commitment_distance: None,
                commitment_window: CommitmentWindow::from(window),
                is_cellbase: false,
                confirmations: None,
            });
        }
    };

    let commit_block_hash = required_tx_block_hash(&state, commit_block_number)?;

    let hash_hex = format!("0x{}", hex::encode(&hash_bytes));
    let proposal_id_hex = format!("0x{}", hex::encode(&short_hash));

    let commit_ts_str = required_tx_timestamp(commit_timestamp, commit_block_number, 0)?;

    // Get sync tip
    let tip = state
        .store
        .get_sync_status()
        .map_err(|e| ApiError::internal(format!("sync status unavailable: {}", e)))?
        .tip_block_number;

    let compute_confirmations = |block_num: i64| -> i64 {
        if tip >= block_num {
            tip - block_num + 1
        } else {
            tracing::warn!(
                tip,
                block_num,
                "tip < block_num for committed tx; secondary reader may be stale"
            );
            0
        }
    };

    if is_cellbase {
        return ok(TransactionLifecycleResponse {
            hash: hash_hex,
            phase: LifecyclePhase::Committed,
            proposal_id: proposal_id_hex,
            proposed_in: None,
            proposed_in_uncle: None,
            committed_in: Some(LifecycleBlockInfo {
                block_number: commit_block_number,
                block_hash: format!("0x{}", hex::encode(&commit_block_hash)),
                timestamp: commit_ts_str,
            }),
            commitment_distance: None,
            commitment_window: CommitmentWindow::from(window),
            is_cellbase: true,
            confirmations: Some(compute_confirmations(commit_block_number)),
        });
    }

    // Look for proposal block in CKB node's RocksDB
    // A tx committed in block C must be proposed in block P where:
    // C - farthest <= P <= C - closest (blocks below genesis do not exist).
    let ckb_store = state.ckb_store.clone().ok_or_else(|| {
        ApiError::internal(format!(
            "transaction {hash} proposal lookup requires the CKB node DB reader"
        ))
    })?;
    let store = state.store.clone();
    let proposed_in = tokio::task::spawn_blocking(
        move || -> Result<Option<ProposalWindowHit>, ApiRouteError> {
            find_proposal_window_hit(&store, &ckb_store, window, commit_block_number, &hash_bytes)
        },
    )
    .await
    .map_err(|error| {
        ApiError::internal(format!("transaction {hash} proposal lookup task: {error}"))
    })??;

    let (proposed_in_info, proposed_in_uncle, commitment_distance) = match proposed_in {
        Some(hit) => {
            let ts = required_tx_timestamp(hit.timestamp, hit.block_number, 0)?;
            (
                Some(LifecycleBlockInfo {
                    block_number: hit.block_number,
                    block_hash: format!("0x{}", hex::encode(&hit.block_hash)),
                    timestamp: ts,
                }),
                hit.uncle
                    .map(|(uncle_number, uncle_hash)| LifecycleUncleInfo {
                        block_number: uncle_number,
                        block_hash: format!("0x{}", hex::encode(&uncle_hash)),
                    }),
                Some(commit_block_number - hit.block_number),
            )
        }
        None => (None, None, None),
    };

    ok(TransactionLifecycleResponse {
        hash: hash_hex,
        phase: LifecyclePhase::Committed,
        proposal_id: proposal_id_hex,
        proposed_in: proposed_in_info,
        proposed_in_uncle,
        committed_in: Some(LifecycleBlockInfo {
            block_number: commit_block_number,
            block_hash: format!("0x{}", hex::encode(&commit_block_hash)),
            timestamp: commit_ts_str,
        }),
        commitment_distance,
        commitment_window: CommitmentWindow::from(window),
        is_cellbase: false,
        confirmations: Some(compute_confirmations(commit_block_number)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pending transaction that spends one ordinary cell into the one output
    /// `lock` (code hash, hash type, args), read through the pool builder.
    fn pool_io_of_one_output(
        lock: (Vec<u8>, i16, Vec<u8>),
    ) -> Result<PendingTxIoBundle, ApiRouteError> {
        pool_io((vec![0x41; 32], 1, vec![0x22; 20]), lock)
    }

    /// A pool transaction 0x7a… of one input (spending 0x6b…:0, under
    /// `input_lock`) and one output (under `output_lock`), through the pool
    /// builder.
    fn pool_io(
        input_lock: (Vec<u8>, i16, Vec<u8>),
        output_lock: (Vec<u8>, i16, Vec<u8>),
    ) -> Result<PendingTxIoBundle, ApiRouteError> {
        let cell = |capacity: i64, (code_hash, hash_type, args): (Vec<u8>, i16, Vec<u8>)| {
            crate::pool::ResolvedCell::new(
                capacity,
                code_hash,
                hash_type,
                args,
                None,
                vec![],
                ckbadger_indexer::parser::registry::Network::Mainnet,
                None,
            )
            .expect("a resolved pool cell")
        };
        let resolved = crate::pool::ResolvedPoolTx {
            tx_hash: [0x7a; 32],
            inputs: vec![crate::pool::ResolvedInput {
                previous_tx_hash: [0x6b; 32],
                previous_output_index: 0,
                since: "0x0".into(),
                cell: Some(cell(100_000_001_000, input_lock)),
            }],
            outputs: vec![cell(100_000_000_000, output_lock)],
            witnesses: vec![],
            dotbit_action: None,
            is_cellbase: false,
        };
        let rpc_tx = RpcTransactionView {
            hash: format!("0x{}", hex::encode([0x7a; 32])),
            version: "0x0".into(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![],
            outputs_data: vec![],
            witnesses: vec![],
        };
        build_inputs_outputs_from_pool_tx(
            &rpc_tx,
            &resolved,
            "mainnet",
            ckbadger_indexer::parser::registry::Network::Mainnet,
            None,
            0,
        )
    }

    /// A2 (the 2026-11-12 review's finding 8, harvested): the transaction
    /// detail's cell builders turned EVERY failure to encode a cell's lock as
    /// an address into `address: null` with `.ok()`. A lock that is no CKB
    /// script at all (here a mirrored pool cell whose lock code hash is 31
    /// bytes) is a broken state of the mirror or the store, and was served as
    /// a cell with a lock and no address. It is an error naming the cell and
    /// its lock hash. (Every lock that IS a CKB script has an address.)
    #[test]
    fn a_tx_cell_whose_lock_is_no_ckb_script_is_an_error_naming_the_cell_not_a_null_address() {
        let secp = hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8")
            .unwrap();
        let ordinary = pool_io_of_one_output((secp.clone(), 1, vec![0x11; 20])).unwrap();
        assert_eq!(
            ordinary.outputs[0].address,
            crate::utils::script_to_address(&secp, 1, &[0x11; 20], "mainnet").unwrap(),
        );

        let broken_lock = (vec![0x41; 31], 1, vec![0x11; 20]);
        let lock_hash =
            crate::utils::address::compute_script_hash(&broken_lock.0, 1, &broken_lock.2);
        let message = match pool_io_of_one_output(broken_lock) {
            Ok(io) => panic!(
                "a cell whose lock code hash is 31 bytes was served with address {:?}",
                io.outputs[0].address
            ),
            Err((_, body)) => body.0.message,
        };
        for expected in [
            format!("output 0 of tx 0x{}", hex::encode([0x7a; 32])),
            "lock script cannot be encoded as an address".to_string(),
            format!("lock_hash=0x{}", hex::encode(lock_hash)),
        ] {
            assert!(
                message.contains(&expected),
                "missing `{expected}` in: {message}"
            );
        }
    }

    /// A2 at its pool INPUT site (round 3 of lane "rvom harvest, no re-sync",
    /// item 5: the reader found A2 tested at the pool output only): a mirrored
    /// input cell whose lock is no CKB script (a 31-byte code hash) is an error
    /// naming the input, never `address: null`.
    #[test]
    fn a_pool_input_whose_lock_is_no_ckb_script_is_an_error_naming_the_input() {
        let secp = hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8")
            .unwrap();
        let ordinary = (secp, 1, vec![0x11; 20]);
        let broken_lock = (vec![0x41; 31], 1, vec![0x11; 20]);
        let lock_hash =
            crate::utils::address::compute_script_hash(&broken_lock.0, 1, &broken_lock.2);
        let message = match pool_io(broken_lock, ordinary) {
            Ok(io) => panic!(
                "an input whose lock code hash is 31 bytes was served with address {:?}",
                io.inputs[0].address
            ),
            Err((_, body)) => body.0.message,
        };
        for expected in [
            format!(
                "input 0x{}:0 of tx 0x{}",
                hex::encode([0x6b; 32]),
                hex::encode([0x7a; 32])
            ),
            "lock script cannot be encoded as an address".to_string(),
            format!("lock_hash=0x{}", hex::encode(lock_hash)),
        ] {
            assert!(
                message.contains(&expected),
                "missing `{expected}` in: {message}"
            );
        }
    }

    /// secp256k1-blake160, hash_type `type`, args 0x11 × 600, mainnet: 1,025
    /// characters. From an independent BIP-350 encoder with no length cap
    /// (`lane-A-bip350-reference.py` of the 2026-11-12 review's lane A), not
    /// from the encoder under test.
    const SECP_ARGS_600_OF_11_MAINNET: &str = "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg9zd4mt";

    /// RE-PINNED (A1; it was
    /// `a_pool_cell_whose_lock_has_no_address_form_is_served_with_a_null_address`,
    /// which served a lock with 600 bytes of args as `address: null` on main's
    /// ruling of 71725c86, "no address form"; RFC 0021 sets no length limit,
    /// 1,023 characters is the `bech32` crate's): at both pool sites, input
    /// and output, a lock with 600 bytes of args is served with its reference
    /// address, beside the address of an ordinary lock.
    #[test]
    fn a_pool_cell_whose_lock_has_600_bytes_of_args_is_served_with_its_address() {
        let secp = hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8")
            .unwrap();
        let long = (secp.clone(), 1, vec![0x11; 600]);
        let ordinary = (secp.clone(), 1, vec![0x11; 20]);
        let address = crate::utils::script_to_address(&secp, 1, &[0x11; 20], "mainnet").unwrap();
        let io = pool_io(long.clone(), ordinary.clone()).unwrap();
        assert_eq!(
            io.inputs[0].address.as_deref(),
            Some(SECP_ARGS_600_OF_11_MAINNET)
        );
        assert_eq!(io.outputs[0].address, address);
        let io = pool_io(ordinary, long).unwrap();
        assert_eq!(io.inputs[0].address, Some(address));
        assert_eq!(io.outputs[0].address, SECP_ARGS_600_OF_11_MAINNET);
    }

    /// Lane "address without a length limit": every lock has an address, so
    /// a resolved input carries its address with its lock and its capacity,
    /// and a fee payer always has one. An input sent with a lock and a
    /// capacity and no address is a broken state of the builders: refused
    /// naming the input, never a payer with a null address.
    #[test]
    fn a_resolved_input_without_its_address_is_refused_not_a_payer_without_one() {
        let lock = ScriptResponse {
            code_hash: format!("0x{}", "9b".repeat(32)),
            hash_type: "type".into(),
            args: format!("0x{}", "11".repeat(20)),
        };
        let input = |address: Option<String>| TransactionInputResponse {
            lock_args_decoded: None,
            lock_args_decode_error: None,
            display: None,
            previous_output: None,
            since: "0x0".into(),
            capacity: Some("100".into()),
            used_capacity: Some("61".into()),
            lock: Some(lock.clone()),
            r#type: None,
            address,
            cell_type: Some("plain".into()),
            dao_phase: None,
        };
        let address =
            crate::utils::script_to_address(&[0x9b; 32], 1, &[0x11; 20], "mainnet").unwrap();
        let payers =
            settle_fee_payers_and_change(&[input(Some(address.clone()))], &mut [], "0xab").unwrap();
        assert_eq!(payers.len(), 1);
        assert_eq!(
            serde_json::to_value(&payers[0]).unwrap()["address"],
            address
        );
        let (_, body) = settle_fee_payers_and_change(&[input(None)], &mut [], "0xab")
            .expect_err("an input with a lock and no address is refused");
        assert!(
            body.0.message.contains(
                "transaction 0xab: input 0 is resolved without all of its lock, capacity and address"
            ),
            "{}",
            body.0.message
        );
    }

    /// Regression: the `txSize` a response serves and the `feeRate` it serves
    /// must be reproducible from each other. They were not — `feeRate` used the
    /// protocol's serialized-size-in-block while `txSize` reported the bare
    /// molecule size, so a client (and the frontend, in three places) recomputing
    /// `fee / txSize` got a different rate than the API's own field, and the
    /// size disagreed with the node and official explorer by 4 bytes.
    ///
    /// Vector: mainnet tx 0xdf615176… — molecule 981 bytes, fee 2074 shannons.
    /// The node/explorer size is 985 and the protocol fee rate is 2105.
    #[test]
    fn fee_rate_is_reproducible_from_the_served_tx_size() {
        let molecule_size = 981i32;
        let fee: u128 = 2074;

        let served_size = tx_serialized_size_in_block(molecule_size);
        assert_eq!(served_size, 985, "must match the node/explorer size");

        let served_rate = tx_fee_rate(fee, served_size);
        assert_eq!(served_rate, "2105");
        assert_eq!(
            served_rate,
            (fee * 1000 / u128::try_from(served_size).unwrap()).to_string(),
            "feeRate must equal fee * 1000 / txSize using the served txSize"
        );
    }

    #[test]
    fn test_transaction_response_serialization() {
        let resp = TransactionResponse {
            pays: None,
            output_capacity: "0".into(),
            activity: None,
            proposal_origin: None,
            value: "0".to_string(),
            hash: "0xabc".to_string(),
            block_number: 100,
            block_hash: "0xdef".to_string(),
            index: 0,
            inputs_count: 1,
            outputs_count: 2,
            fee: "1000".to_string(),
            tx_size: Some(200),
            cycles: Some(5000),
            cycles_status: "complete".into(),
            is_cellbase: false,
            timestamp: "2024-01-01T00:00:00Z".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["blockNumber"], 100);
        assert_eq!(json["inputsCount"], 1);
        assert_eq!(json["outputsCount"], 2);
        assert_eq!(json["isCellbase"], false);
    }

    #[test]
    fn test_list_params_defaults() {
        let params: ListParams = serde_json::from_str("{}").unwrap();
        assert_eq!(params.limit, 50);
        assert!(params.block_number.is_none());
        assert!(params.cursor.is_none());
    }

    #[test]
    fn committed_input_requires_indexed_cell_payload() {
        let dir = tempfile::tempdir().unwrap();
        let store = ckbadger_store::CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let error =
            required_committed_input_cell(&store, &store, &[0x11; 32], 0, "tx=0x22 input=0")
                .unwrap_err();
        assert!(error.1 .0.message.contains("missing indexed input cell"));
    }

    #[test]
    fn committed_output_data_is_required_and_may_be_empty() {
        assert_eq!(
            required_output_data_size(&["0x".to_string()], 0, "tx 0x01").unwrap(),
            0
        );
        assert_eq!(
            required_output_data_size(&["0x1234".to_string()], 0, "tx 0x01").unwrap(),
            2
        );
        assert!(required_output_data_size(&[], 0, "tx 0x01")
            .unwrap_err()
            .1
             .0
            .message
            .contains("missing output data"));
    }

    #[test]
    fn test_hash_type_to_str() {
        assert_eq!(hash_type_to_str(0), Some("data"));
        assert_eq!(hash_type_to_str(1), Some("type"));
        assert_eq!(hash_type_to_str(2), Some("data1"));
        assert_eq!(hash_type_to_str(4), Some("data2"));
        assert_eq!(hash_type_to_str(99), None);
    }

    #[test]
    fn test_hash_type_byte_to_i16() {
        assert_eq!(hash_type_byte_to_i16(0), 0);
        assert_eq!(hash_type_byte_to_i16(1), 1);
        assert_eq!(hash_type_byte_to_i16(2), 2);
        assert_eq!(hash_type_byte_to_i16(4), 4);
        assert_eq!(hash_type_byte_to_i16(255), 0);
    }

    #[test]
    fn test_parse_hash_type_label_to_i16() {
        assert_eq!(parse_hash_type_label_to_i16("data").unwrap(), 0);
        assert_eq!(parse_hash_type_label_to_i16("type").unwrap(), 1);
        assert_eq!(parse_hash_type_label_to_i16("data1").unwrap(), 2);
        assert_eq!(parse_hash_type_label_to_i16("data2").unwrap(), 4);
    }

    #[test]
    fn test_parse_hash_type_label_to_i16_rejects_unknown() {
        let err = parse_hash_type_label_to_i16("unknown").unwrap_err();
        assert!(err
            .1
             .0
            .message
            .contains("unknown script hash_type label in CKB store"));
    }

    #[test]
    fn test_decode_hex_bytes_with_context_rejects_invalid_hex() {
        let err =
            decode_hex_bytes_with_context("0xzz", "lock.args", "unit-test", None).unwrap_err();
        assert!(err
            .1
             .0
            .message
            .contains("invalid hex for lock.args while unit-test"));
    }

    #[test]
    fn test_decode_hex_bytes_with_context_rejects_len_mismatch() {
        let err = decode_hex_bytes_with_context("0x1234", "lock.code_hash", "unit-test", Some(32))
            .unwrap_err();
        assert!(err
            .1
             .0
            .message
            .contains("invalid byte length for lock.code_hash while unit-test"));
    }

    #[test]
    fn test_parse_u64_hex_field_with_context_rejects_invalid_hex() {
        let err = parse_u64_hex_field_with_context("0x-not-hex", "output.capacity", "unit-test")
            .unwrap_err();
        assert!(err
            .1
             .0
            .message
            .contains("invalid hex u64 for output.capacity while unit-test"));
    }

    #[test]
    fn test_transaction_input_response_serializes_type_script() {
        let input = TransactionInputResponse {
            lock_args_decoded: None,
            lock_args_decode_error: None,
            display: None,
            used_capacity: Some("61".into()),
            cell_type: Some("plain".into()),
            previous_output: Some(PreviousOutput {
                tx_hash: "0x01".to_string(),
                index: 0,
            }),
            since: "0x0".to_string(),
            capacity: Some("100".to_string()),
            lock: Some(ScriptResponse {
                code_hash: "0x02".to_string(),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            }),
            r#type: Some(ScriptResponse {
                code_hash: "0x03".to_string(),
                hash_type: "data1".to_string(),
                args: "0x11".to_string(),
            }),
            address: Some("ckb1qyqszqgpqyqszqgpqyqszqgpqyqszqgpl6m0j".to_string()),
            dao_phase: None,
        };

        let json = serde_json::to_value(&input).unwrap();
        assert_eq!(json["type"]["codeHash"], "0x03");
        assert_eq!(json["type"]["hashType"], "data1");
    }

    #[test]
    fn test_transaction_detail_response_serializes_witness_fields() {
        let detail = TransactionDetailResponse {
            pays: None,
            fee_paid_by: vec![],
            hash: "0xabc".to_string(),
            status: "committed".to_string(),
            pool_status: None,
            interpretation: None,
            pending_since: None,
            block_number: Some(100),
            block_hash: Some("0xdef".to_string()),
            index: Some(0),
            inputs_count: 1,
            outputs_count: 1,
            fee: "42".to_string(),
            fee_rate: Some("1000".to_string()),
            tx_size: Some(123),
            cycles: Some(456),
            cycles_status: "complete".into(),
            confirmations: Some(7),
            is_cellbase: false,
            timestamp: Some("2024-01-01T00:00:00Z".to_string()),
            inputs_capacity: Some("100".to_string()),
            outputs_capacity: Some("58".to_string()),
            inputs_used_capacity: Some("10".to_string()),
            outputs_used_capacity: Some("9".to_string()),
            inputs: vec![],
            outputs: vec![],
            script_groups: vec![],
            witness_details: vec![],
            witnesses: vec!["0x".to_string(), "0x1234".to_string()],
            witnesses_available: true,
            dotcell_names: vec![],
            header_deps: vec![],
            cellbase_witness: None,
            activity: None,
        };

        let json = serde_json::to_value(&detail).unwrap();
        assert_eq!(json["status"], "committed");
        assert_eq!(json["witnessesAvailable"], true);
        assert_eq!(json["witnesses"][0], "0x");
        assert_eq!(json["witnesses"][1], "0x1234");
        // not asked for its activity (lane A2): no key at all
        assert!(json.get("activity").is_none(), "{json}");
        // asked for it where none exists yet: the key, null
        let json = serde_json::to_value(TransactionDetailResponse {
            activity: Some(None),
            ..detail
        })
        .unwrap();
        assert!(json["activity"].is_null() && json.get("activity").is_some());
    }

    #[test]
    fn detail_params_ask_for_the_activity_by_true_alone() {
        let params = |value: Option<&str>| DetailParams {
            activity: value.map(str::to_string),
        };
        assert!(!params(None).activity().unwrap());
        assert!(params(Some("true")).activity().unwrap());
        for refused in ["false", "1", "yes", "True", ""] {
            let (status, body) = params(Some(refused)).activity().unwrap_err();
            assert_eq!(
                status,
                axum::http::StatusCode::BAD_REQUEST,
                "activity={refused}"
            );
            assert!(
                body.0.message.contains("invalid activity"),
                "activity={refused}"
            );
        }
    }

    #[test]
    fn test_commitment_window_from_consensus_window() {
        let window = CommitmentWindow::from(ProposalWindow::new(3, 12).unwrap());
        assert_eq!(window.close, 3);
        assert_eq!(window.far, 12);
    }

    #[test]
    fn test_cell_dep_response_serialization() {
        let resp = CellDepResponse {
            resolved_cells: vec![],
            script_hashes: vec![],
            output_lock_script_hashes: vec![],
            out_point_tx_hash: "0xabc".to_string(),
            out_point_index: 0,
            dep_type: "code".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["outPointTxHash"], "0xabc");
        assert_eq!(json["depType"], "code");
    }

    #[test]
    fn test_lifecycle_phase_serialization() {
        let pending = serde_json::to_value(&LifecyclePhase::Pending).unwrap();
        assert_eq!(pending, "pending");
        let committed = serde_json::to_value(&LifecyclePhase::Committed).unwrap();
        assert_eq!(committed, "committed");
    }

    #[test]
    fn stored_complete_cycles_keep_exact_value_including_zero() {
        for cycles in [0, 42] {
            let response = stored_cycles_response(Some(StoredCycles::Complete(cycles))).unwrap();
            assert_eq!(response.status, CyclesStatus::Done);
            assert_eq!(response.cycles, Some(cycles));
            assert!(response.error.is_none());
        }
        assert!(stored_cycles_response(Some(StoredCycles::Pending)).is_none());
    }

    #[test]
    fn stored_failed_cycles_and_missing_transactions_are_explicit() {
        for total in [Some(333), None] {
            let failed = stored_cycles_response(Some(StoredCycles::Failed {
                total,
                error: "script verification failed".into(),
            }))
            .unwrap();
            assert_eq!(failed.status, CyclesStatus::Failed);
            assert_eq!(failed.cycles, total);
            assert_eq!(failed.error.as_deref(), Some("script verification failed"));
        }
        let missing = stored_cycles_response(None).unwrap();
        assert_eq!(missing.status, CyclesStatus::NotFound);
        assert_eq!(missing.cycles, None);
    }

    #[test]
    fn test_cycles_enqueue_response_queued() {
        let response = cycles_enqueue_response(Ok(()));
        assert_eq!(response.status, CyclesStatus::Queued);
        assert_eq!(response.cycles, None);
        assert!(response.error.is_none());
    }

    #[test]
    fn test_cycles_enqueue_response_failed() {
        let response = cycles_enqueue_response(Err("enqueue failed".to_string()));
        assert_eq!(response.status, CyclesStatus::Failed);
        assert_eq!(response.cycles, None);
        assert_eq!(response.error.unwrap_or_default(), "enqueue failed");
    }

    #[test]
    fn test_missing_tx_lookup_error_returns_not_found_when_ckb_not_found() {
        let hash = vec![0xabu8; 32];
        let (status, body) = missing_tx_lookup_error(&hash, None);
        assert_eq!(status, axum::http::StatusCode::NOT_FOUND);
        assert_eq!(body.0.error, "not_found");
        assert_eq!(body.0.message, "Transaction not found");
    }

    #[test]
    fn test_missing_tx_lookup_error_returns_internal_with_context_when_ckb_found() {
        let hash = vec![0xcdu8; 32];
        let (status, body) = missing_tx_lookup_error(&hash, Some(42));
        assert_eq!(status, axum::http::StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(body.0.error, "internal_error");
        assert!(body.0.message.contains("tx index mapping is missing"));
        assert!(body.0.message.contains("tx_hash=0x"));
        assert!(body.0.message.contains("block_number=42"));
    }

    #[test]
    fn test_occupied_capacity_bytes_without_type_script() {
        let occ = occupied_capacity_bytes(20, None, 64);
        assert_eq!(occ, 8 + 32 + 1 + 20 + 64);
    }

    #[test]
    fn test_occupied_capacity_bytes_includes_type_script_size() {
        let occ = occupied_capacity_bytes(20, Some(16), 64);
        assert_eq!(occ, 8 + 32 + 1 + 20 + (32 + 1 + 16) + 64);
    }

    #[test]
    fn test_compute_tx_fee_from_io_for_regular_tx() {
        let fee = compute_tx_fee_from_io(1_000, 0, 950, false, Some(10), &[0x11; 32]).unwrap();
        assert_eq!(fee, 50);
    }

    #[test]
    fn test_compute_tx_fee_from_io_adds_dao_compensation_to_inputs() {
        // Outputs exceed raw inputs because the withdrawal pays compensation.
        let fee = compute_tx_fee_from_io(1_000, 150, 1_100, false, None, &[0x22; 32]).unwrap();
        assert_eq!(fee, 50);
        // Compensation smaller than the fee: raw inputs still exceed outputs,
        // and the compensation must STILL be counted, not dropped.
        let fee = compute_tx_fee_from_io(1_000, 10, 950, false, None, &[0x22; 32]).unwrap();
        assert_eq!(fee, 60);
    }

    #[test]
    fn test_compute_tx_fee_from_io_errors_when_non_dao_outputs_exceed_inputs() {
        let err =
            compute_tx_fee_from_io(1_000, 0, 1_100, false, Some(10), &[0x33; 32]).unwrap_err();
        assert_eq!(err.0, axum::http::StatusCode::INTERNAL_SERVER_ERROR);
        assert!(err.1 .0.message.contains("inputs/outputs invariant broken"));
    }

    /// A script replay that failed is persisted as the `-1` marker and must be
    /// served as `failed` — never as a `done` cycle count. Guards the surface
    /// that reported an aborted Nervos DAO script group as an authoritative
    /// total.
    #[test]
    fn test_derive_cycles_status_never_reports_failed_replay_as_done() {
        for (stored, cellbase, value, status) in [
            (Some(-1), false, None, "failed"),
            (None, false, None, "pending"),
            (Some(0), false, None, "pending"),
            (Some(3_380_228), false, Some(3_380_228), "complete"),
            (None, true, Some(0), "complete"),
        ] {
            assert_eq!(
                display_cycles(stored, cellbase, &[0x11; 32]).unwrap(),
                (value, status.into())
            );
        }
        let error = display_cycles(Some(-2), false, &[0x11; 32]).unwrap_err();
        assert!(error.1 .0.message.contains("invalid stored cycles"));
        assert!(error.1 .0.message.contains(&hex::encode([0x11; 32])));
    }

    #[test]
    fn execution_exempt_cycles_reject_nonzero_state() {
        for cycles in [-1, 1, 42] {
            let error = display_cycles(Some(cycles), true, &[0x71; 32]).unwrap_err();
            assert!(error.1 .0.message.contains("execution-exempt"));
            assert!(error.1 .0.message.contains(&hex::encode([0x71; 32])));
        }
        assert_eq!(
            display_cycles(Some(0), true, &[0x71; 32]).unwrap(),
            (Some(0), "complete".into())
        );
    }

    // ── `.cell` records on the tx page ───────────────────────────────────
    // Chain data copied from `crates/indexer/src/parser/dotcell_fixtures.rs`
    // (`T2_REGISTER_JOAOM`, testnet tx 0x89191ea4…386b at block 22471181;
    // `M1_RING_ROOT`, mainnet tx 0x219d1540…15ed), node-verified 2026-09-24.
    // That module is `#[cfg(test)]` in the indexer crate and not reachable here.

    const T2_TX_HASH: &str = "0x89191ea4bae150f82521140968fae918040e724f647eadec02e02077d748386b";
    /// `ACCOUNT_LOCK_CODE_HASH_TESTNET`.
    const T2_ACCOUNT_LOCK: &str =
        "0xede6a3d80717c3d7927eea678d095abbe68dbb08ca6fdbbbdd9de906455a4afd";
    /// `ACCOUNT_TYPE_CODE_HASH_TESTNET`.
    const T2_ACCOUNT_TYPE: &str =
        "0xe0706b176678181d982290d93dfcd82098e60cceaa4a87f10f32dcbcc91df1d9";
    /// `NAMESPACE_ARGS_TESTNET`.
    const T2_NAMESPACE_ARGS: &str = "0x2510c78057479c9b023fe6e98ce43979e92a1353";
    /// `T2_OUT0_DATA`: `maria.cell`, whose records are in witness 0.
    const T2_OUT0_DATA: &str = "0x033b339494bd0e29b77c0dca959bc4d6d87e4ac232bd7df9c1335163fe85f5eb18241e3586a41eb75dd6d68bf555acea74d6649ed529da856c0058e6c6f873af57732daae458be3c56c2c847b14158e6c6f873af57732daae458be3c56c2c847b1416d61726961";
    /// `T2_WITNESS_0`: WitnessArgs whose output_type is maria's six records.
    const T2_WITNESS_0: &str = "0xc901000010000000100000001c000000080000007265676973746572a901000006000b616464726573732e333039006400636b7431717266727763646e76737373776477706e337339763866703837656d617433303663746a77736d336e6d6c6b6a673871797a61326371677171397837357a75346c37676c64363036723665796430306d346c7a79337a6b786b71346e79777a752c01000009616464726573732e30003e00746231703237767464306a776d3235746478336d36746763757168346c6578756c3076736c7572683079637a633766393272667030736b737264737936742c0100000a616464726573732e3630002a003078656646324634436132444536656444363364416665343833383536463134453639346437333144442c0100000d70726f66696c652e656d61696c0011006d61726961406578616d706c652e636f6d2c0100000d70726f66696c652e70686f6e650010002b3335312039313220333435203637382c0100000a647765622e636b626673004800636b6266733a2f2f346266306362646261633066386538656231616664646534333963336263306234333731623366336165636538633730343866656630366566366563376231302c010000";
    /// `M1_OUT0_DATA`: the mainnet ring root (empty label).
    const M1_RING_ROOT_DATA: &str = "0x0372ad09e23868d88a8e85519ebeee56f60eda6c5a564e8a369a4c9d8ea29087e20000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000";
    /// `M1_RING_ROOT.witnesses[0]`: a secp witness whose output_type is the
    /// empty records payload the root's records hash commits to.
    const M1_WITNESS_0: &str = "0x5b00000010000000550000005500000041000000fee51268d7edab7259e6f1fb460d2d523859de3e132f0910daa784ae288bc6295b666e226cca500c490e193bf5a412d68f3b5d1dbe9c7695c5934d2954420db500020000000000";

    fn rpc_script(code_hash: &str, args: &str) -> ckb_store_reader::RpcScript {
        ckb_store_reader::RpcScript {
            code_hash: code_hash.to_string(),
            hash_type: "type".to_string(),
            args: args.to_string(),
        }
    }

    fn rpc_tx(
        outputs: Vec<(ckb_store_reader::RpcCellOutput, &str)>,
        witnesses: &[&str],
    ) -> RpcTransactionView {
        RpcTransactionView {
            hash: T2_TX_HASH.to_string(),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs_data: outputs.iter().map(|(_, data)| data.to_string()).collect(),
            outputs: outputs.into_iter().map(|(output, _)| output).collect(),
            witnesses: witnesses.iter().map(|w| w.to_string()).collect(),
        }
    }

    fn name_output(
        lock: &str,
        type_code_hash: &str,
        args: &str,
    ) -> ckb_store_reader::RpcCellOutput {
        ckb_store_reader::RpcCellOutput {
            capacity: "0x59682f000".to_string(),
            lock: rpc_script(lock, "0x"),
            type_: Some(rpc_script(type_code_hash, args)),
        }
    }

    #[test]
    fn test_dotcell_names_from_rpc_tx() {
        let tx = rpc_tx(
            vec![(
                name_output(T2_ACCOUNT_LOCK, T2_ACCOUNT_TYPE, T2_NAMESPACE_ARGS),
                T2_OUT0_DATA,
            )],
            &[T2_WITNESS_0],
        );

        // A testnet capture, read on testnet.
        let names = dotcell_names_for_tx(&tx, ckbadger_indexer::parser::registry::Network::Testnet)
            .expect("maria's records decode");
        assert_eq!(names.len(), 1);
        let maria = &names[0];
        assert_eq!(maria.output_index, 0);
        assert_eq!(maria.label, "maria");
        assert_eq!(maria.name, "maria.cell");
        // blake2b("maria")[..20] under CKB's default personalization.
        assert_eq!(
            maria.identity_id,
            "0x2224948f63975a7a0741139cd5d2a45b9fb02c03"
        );
        // The hash the cell carries in data[1..33].
        assert_eq!(maria.records_hash, format!("0x{}", &T2_OUT0_DATA[4..68]));
        assert_eq!(maria.records.len(), 6);
        assert_eq!(maria.records[0].key, "address.309");
        let decoded = maria.records[0]
            .decoded_address
            .as_ref()
            .expect("address.309 is a CKB address");
        assert!(decoded.address.starts_with("ckt1"), "{}", decoded.address);
        assert_eq!(maria.records[5].key, "dweb.ckbfs");
        assert!(maria.records[5]
            .value_utf8
            .as_deref()
            .is_some_and(|v| v.starts_with("ckbfs://")));
    }

    /// Re-pinned in re-sync round C (rule 7: a `.cell` name the one read
    /// cannot read is an ordinary cell in the API as on both sync paths). It
    /// was `test_dotcell_names_hash_mismatch_is_an_error`, which pinned an
    /// error ("records hash mismatch", `output_index=0`) for a name whose
    /// records payload does not hash to what the cell commits to: the
    /// transaction detail answered 500. Now the name is not listed, and the
    /// same cell with its true witness is (the read decides, not the list).
    #[test]
    fn test_dotcell_names_leave_out_a_name_whose_records_do_not_hash() {
        // One payload byte changed (the last record's ttl): the payload no
        // longer hashes to what the cell commits to.
        let tampered = format!("{}1", &T2_WITNESS_0[..T2_WITNESS_0.len() - 1]);
        let tx = rpc_tx(
            vec![(
                name_output(T2_ACCOUNT_LOCK, T2_ACCOUNT_TYPE, T2_NAMESPACE_ARGS),
                T2_OUT0_DATA,
            )],
            &[&tampered],
        );
        assert!(
            dotcell_names_for_tx(&tx, ckbadger_indexer::parser::registry::Network::Testnet)
                .unwrap()
                .is_empty()
        );
        // Read on the other network, maria's true cell is under a foreign
        // namespace: an ordinary cell too.
        let tx = rpc_tx(
            vec![(
                name_output(T2_ACCOUNT_LOCK, T2_ACCOUNT_TYPE, T2_NAMESPACE_ARGS),
                T2_OUT0_DATA,
            )],
            &[T2_WITNESS_0],
        );
        assert!(
            dotcell_names_for_tx(&tx, ckbadger_indexer::parser::registry::Network::Mainnet)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            dotcell_names_for_tx(&tx, ckbadger_indexer::parser::registry::Network::Testnet)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn test_dotcell_names_empty_for_plain_tx() {
        let plain = ckb_store_reader::RpcCellOutput {
            capacity: "0x2540be400".to_string(),
            lock: ckb_store_reader::RpcScript {
                code_hash: "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8"
                    .to_string(),
                hash_type: "type".to_string(),
                args: "0x23870b08ec5f6260c50a63646170d61e26d155c7".to_string(),
            },
            type_: None,
        };
        let tx = rpc_tx(vec![(plain, "0x")], &[]);

        assert!(
            dotcell_names_for_tx(&tx, ckbadger_indexer::parser::registry::Network::Mainnet)
                .unwrap()
                .is_empty()
        );
    }

    /// The ring root is protocol infrastructure, not a name: it is not listed
    /// as a name with an identity.
    ///
    /// Re-pinned in re-sync round C (rule 7): its second half pinned an
    /// error (`output_index=0`) for a root with no witness at its index; the
    /// one read reads such a cell as an ordinary cell, so the list is empty
    /// and no error.
    #[test]
    fn test_dotcell_names_skip_the_ring_root() {
        let root = name_output(
            "0x9f0f0ba142b58cba2fe047546cfd8481d5b1769437cd3533e6458b21b61871ab",
            "0xd96cee56727a2bb9a21408c154d278df5095fb4b4dcfd50516156424479bfe54",
            "0xb4f4302965b7d6421481a520ee7eb5971a5e808c",
        );
        let tx = rpc_tx(vec![(root.clone(), M1_RING_ROOT_DATA)], &[M1_WITNESS_0]);
        assert!(
            dotcell_names_for_tx(&tx, ckbadger_indexer::parser::registry::Network::Mainnet)
                .unwrap()
                .is_empty()
        );

        // A root with no witness at its index is an ordinary cell.
        let tx = rpc_tx(vec![(root, M1_RING_ROOT_DATA)], &[]);
        assert!(
            dotcell_names_for_tx(&tx, ckbadger_indexer::parser::registry::Network::Mainnet)
                .unwrap()
                .is_empty()
        );
    }

    /// Lane X7 (after lane B7's one rule): the detail reads a Nervos DAO
    /// cell's phase from its data by the indexer's one rule
    /// (`DaoParser::phase`): 8 zero bytes a deposit, any other 8 bytes a
    /// withdrawing cell naming its deposit's block; data of any other length
    /// (0, 7, 9, 16 bytes) `{"phase":"unspendable","dataLength":n}` (lane B7
    /// answered a 500); a cell of another type none.
    #[test]
    fn dao_phase_reads_the_data_by_the_one_rule_and_another_length_as_unspendable() {
        let dao = Some(ckbadger_indexer::parser::registry::ProtocolScript::Dao.slug());
        let phase = |data: &[u8]| dao_phase(dao, DaoPhaseSource::Data(data), &[0x7a; 32], 2);
        assert_eq!(phase(&[0u8; 8]).unwrap(), Some(DaoPhaseResponse::Deposit));
        assert_eq!(
            phase(&123u64.to_le_bytes()).unwrap(),
            Some(DaoPhaseResponse::Withdrawing {
                deposit_block: "123".to_string()
            })
        );
        for len in [0usize, 7, 9, 16] {
            let answer = phase(&vec![0u8; len]).unwrap();
            assert_eq!(
                answer,
                Some(DaoPhaseResponse::Unspendable { data_length: len }),
                "{len} bytes"
            );
            assert_eq!(
                serde_json::to_value(answer.unwrap()).unwrap(),
                serde_json::json!({"phase": "unspendable", "dataLength": len})
            );
        }
        assert_eq!(
            dao_phase(None, DaoPhaseSource::Data(&[0u8; 7]), &[0x7a; 32], 2).unwrap(),
            None
        );
    }
}
