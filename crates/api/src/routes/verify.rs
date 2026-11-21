//! Bounded, read-only export of raw entity statistics for the verifier.
//!
//! `POST /api/v1/verify/entity-statistics` answers with the *stored* daily
//! deltas for a small set of named entities, together with the sync anchor and
//! the write-path state that decides whether those numbers mean anything yet.
//! An optional calendar names nonempty UTC+8 intervals using indexed chain
//! time. It is explicitly a dependency of the comparison, never a claim that
//! this endpoint independently verified the chain clock.
//!
//! What makes this endpoint different from the public asset endpoints:
//!
//! * **One read view.** Every read happens inside the request's pin (see
//!   [`crate::pin_read_view`]), so the anchor and the rows it labels come from
//!   the same secondary view. A verifier paging across several requests would
//!   have no such guarantee.
//! * **Raw, not derived.** It returns what the writer stored, as exact decimal
//!   strings. It computes no new user-facing statistic and reads no warmup
//!   cache, so a disagreement points at the write path rather than at a second
//!   read path.
//! * **Bounded and honest about it.** Entity count, rows per entity and total
//!   bytes are capped. A request over a hard cap is a `400`; a legal request
//!   that cannot be exported completely comes back with `complete = false`
//!   rather than a silently truncated list.
//! * **Read-only.** It never writes, never triggers the indexer and never calls
//!   the node — the indexer stays the only writer of chain stores.

use anyhow::Context;
use axum::{
    extract::{Query, State},
    routing::{get, post},
    Json, Router,
};
use ckbadger_common::stats_bucket::{stats_day, utc8_day_end_ms};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use crate::response::{ok, ApiError, ApiResult, ApiRouteError};
use crate::utils::assets::accumulate_owned_capacity;
use crate::utils::hash::parse_hash32;
use crate::AppState;

/// Entities per request. The verifier samples entities and then verifies each
/// one exhaustively, so a wide request is a mistake, not a bigger sample.
const MAX_ENTITIES: usize = 16;
/// Daily rows per entity.
const MAX_DAILY_ROWS: usize = 8_192;
/// Nonempty indexed calendar days per response.
const MAX_CALENDAR_BUCKETS: usize = 8_192;
/// Shared response budget for daily rows and the optional indexed calendar.
/// Daily row accounting uses the conservative fixed overhead below; calendar
/// accounting uses its serialized bytes.
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
/// Fixed per-row wire overhead used for the byte budget (JSON punctuation, the
/// `date`, and the two field names). Only the budget uses this; no reported
/// number is ever estimated.
const ROW_OVERHEAD_BYTES: usize = 64;

/// The one entity family this delivery exports. Anything else is refused so the
/// verifier reports an uncovered family rather than comparing against silence.
const SUPPORTED_KINDS: &[&str] = &["token"];

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/verify/entity-statistics", post(export_entity_statistics))
        .route("/verify/data-hash-rows", get(export_data_hash_rows))
        .route("/verify/live-code-cells", get(export_live_code_cells))
        .route("/verify/code-cells", get(export_code_cells))
}

/// Rows per `/verify/code-cells` answer.
const MAX_CODE_CELL_ROWS: usize = 64;

#[derive(Debug, Deserialize)]
pub struct CodeCellsQuery {
    /// The rows after this full code index key (74 bytes: binary, block,
    /// out point; the last row of the previous answer); from the index's
    /// first row without it.
    pub after: Option<String>,
    /// Rows to return; defaults to (and may not exceed) [`MAX_CODE_CELL_ROWS`].
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeCellsResponse {
    pub rows: Vec<CodeCellRowResponse>,
    /// No further row exists after the last one.
    pub complete: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeCellRowResponse {
    /// The key's binary (the cell's data hash).
    pub data_hash: String,
    pub block_number: i64,
    pub tx_hash: String,
    pub output_index: i16,
    /// The value: the creating transaction's index in its block.
    pub tx_index: u32,
    /// The value: the block's timestamp (ms).
    pub timestamp_ms: u64,
    /// The domain store holds a live marker at the row's out point (raw).
    pub live_marker: bool,
    /// The domain store holds a consumed marker at the row's out point (raw).
    pub consumed_marker: bool,
}

/// `GET /api/v1/verify/code-cells[?after=0x…]` — the stored
/// `cell_by_data_hash` rows (the code index, lane "scripts list") in key
/// order, from the first or after a full key, each with its place and time
/// and which markers its out point holds (lane "scripts list", round 4: two
/// point reads of the domain store per row, no payload): raw and bounded (one
/// row past `limit` read), from the request's one read pin; every row's
/// value decoded. S44 holds that every row names a cell. The verifier walks the whole index by
/// continuing after each answer's last key (round 2) and holds a uniform
/// sample of its rows to the node (`code_index_values_match_chain`, S44;
/// `live_code_cells_index_matches_chain`, S43).
async fn export_code_cells(
    State(state): State<Arc<AppState>>,
    Query(query): Query<CodeCellsQuery>,
) -> ApiResult<CodeCellsResponse> {
    let limit = query.limit.unwrap_or(MAX_CODE_CELL_ROWS);
    if limit == 0 || limit > MAX_CODE_CELL_ROWS {
        return Err(ApiError::bad_request(format!(
            "limit must be between 1 and {MAX_CODE_CELL_ROWS}, got {limit}"
        )));
    }
    let after = match query.after.as_deref() {
        None => None,
        Some(after) => {
            let key = hex::decode(after.trim_start_matches("0x"))
                .ok()
                .filter(|key| key.len() == ckbadger_store::keys::CELL_INDEX_KEY_SIZE)
                .ok_or_else(|| {
                    ApiError::bad_request(format!(
                        "after must be a {}-byte code index key in hex, got {after:?}",
                        ckbadger_store::keys::CELL_INDEX_KEY_SIZE
                    ))
                })?;
            Some(key)
        }
    };
    let store = state.store.clone();
    let (rows, complete) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let mut rows = store.list_code_index_rows_after(after.as_deref(), limit + 1)?;
        let complete = rows.len() <= limit;
        rows.truncate(limit);
        Ok((rows, complete))
    })
    .await
    .map_err(|e| ApiError::internal(format!("code cells export task failed: {e}")))?
    .map_err(|e| ApiError::internal(e.to_string()))?;
    ok(CodeCellsResponse {
        rows: rows
            .into_iter()
            .map(|row| CodeCellRowResponse {
                data_hash: hex0x(&row.binary),
                block_number: row.block_number,
                tx_hash: hex0x(&row.tx_hash),
                output_index: row.output_index,
                tx_index: row.place.tx_index,
                timestamp_ms: row.place.timestamp_ms,
                live_marker: row.live_marker,
                consumed_marker: row.consumed_marker,
            })
            .collect(),
        complete,
    })
}

/// Rows per `/verify/live-code-cells` answer.
const MAX_LIVE_CODE_CELL_ROWS: usize = 64;

#[derive(Debug, Deserialize)]
pub struct LiveCodeCellsQuery {
    /// Every row under this type script hash.
    pub type_hash: Option<String>,
    /// The rows from the first key at or after this one (a 32-byte type
    /// script hash, any value: the verifier's random start).
    pub from: Option<String>,
    /// Rows to return; defaults to (and may not exceed)
    /// [`MAX_LIVE_CODE_CELL_ROWS`].
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveCodeCellsResponse {
    pub rows: Vec<LiveCodeCellRowResponse>,
    /// Under `type_hash`: no further row exists under it. From `from`: no
    /// further row exists after the last one.
    pub complete: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveCodeCellRowResponse {
    pub type_hash: String,
    pub tx_hash: String,
    pub output_index: i16,
    /// The cell's data hash, as the row stores it.
    pub binary: String,
    /// The type script is the consensus Type ID script (lane "scripts list").
    pub native_type_id: bool,
    /// The cell's lock, as the row stores it.
    pub lock_code_hash: String,
    pub lock_hash_type: String,
    pub lock_args: String,
}

/// `GET /api/v1/verify/live-code-cells?type_hash=0x…` or `?from=0x…` — the
/// stored `live_code_cells_by_type` rows (resync fix round S3) under one type
/// script hash, or from a key on: raw and bounded (each reads at most one row
/// past its `limit`, resync fix round 3, item 2), from the request's one read
/// pin. The verifier (`live_code_cells_index_matches_chain`) samples the
/// index from random keys and holds each row to the node, and a sampled
/// type's code cells the node lists to the rows under it (resync fix round
/// 2, E).
async fn export_live_code_cells(
    State(state): State<Arc<AppState>>,
    Query(query): Query<LiveCodeCellsQuery>,
) -> ApiResult<LiveCodeCellsResponse> {
    let limit = query.limit.unwrap_or(MAX_LIVE_CODE_CELL_ROWS);
    if limit == 0 || limit > MAX_LIVE_CODE_CELL_ROWS {
        return Err(ApiError::bad_request(format!(
            "limit must be between 1 and {MAX_LIVE_CODE_CELL_ROWS}, got {limit}"
        )));
    }
    let (start, under) = match (&query.type_hash, &query.from) {
        (Some(type_hash), None) => (parse_hash32(type_hash, "type_hash")?, true),
        (None, Some(from)) => (parse_hash32(from, "from")?, false),
        _ => {
            return Err(ApiError::bad_request(
                "give exactly one of type_hash and from",
            ))
        }
    };
    let store = state.store.clone();
    let (rows, complete) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        if under {
            // one row past the answer, never every row of the type
            let mut rows = store.list_live_code_cells_by_type_up_to(&start, limit + 1)?;
            let complete = rows.len() <= limit;
            rows.truncate(limit);
            Ok((
                rows.into_iter()
                    .map(|row| (start.to_vec(), row))
                    .collect::<Vec<_>>(),
                complete,
            ))
        } else {
            let mut rows = store.list_live_code_cells_from(&start, limit + 1)?;
            let complete = rows.len() <= limit;
            rows.truncate(limit);
            Ok((rows, complete))
        }
    })
    .await
    .map_err(|e| ApiError::internal(format!("live code cells export task failed: {e}")))?
    .map_err(|e| ApiError::internal(e.to_string()))?;
    ok(LiveCodeCellsResponse {
        rows: rows
            .into_iter()
            .map(|(type_hash, row)| {
                Ok(LiveCodeCellRowResponse {
                    type_hash: hex0x(&type_hash),
                    tx_hash: hex0x(&row.tx_hash),
                    output_index: row.output_index,
                    binary: hex0x(&row.value.binary),
                    native_type_id: row.value.native_type_id,
                    lock_code_hash: hex0x(&row.value.lock.code_hash),
                    lock_hash_type: crate::utils::hash_type_to_string(row.value.lock.hash_type)
                        .ok_or_else(|| {
                            ApiError::internal(format!(
                                "live code cell row 0x{}:{} has lock hash type {}",
                                hex::encode(&row.tx_hash),
                                row.output_index,
                                row.value.lock.hash_type
                            ))
                        })?
                        .to_string(),
                    lock_args: hex0x(&row.value.lock.args),
                })
            })
            .collect::<Result<Vec<_>, ApiRouteError>>()?,
        complete,
    })
}

/// Rows per `/verify/data-hash-rows` answer: the verifier names a few rows
/// when the index is wrong; it never pages the whole index.
const MAX_DATA_HASH_ROWS: usize = 64;

#[derive(Debug, Deserialize)]
pub struct DataHashRowsQuery {
    pub data_hash: String,
    /// Rows to return; defaults to (and may not exceed) [`MAX_DATA_HASH_ROWS`].
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DataHashRowsResponse {
    pub data_hash: String,
    pub rows: Vec<DataHashRowResponse>,
    /// No further row exists under this data hash.
    pub complete: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DataHashRowResponse {
    pub tx_hash: String,
    pub output_index: i16,
    pub created_at_block: i64,
    pub live: bool,
    pub data_size: i32,
}

/// `GET /api/v1/verify/data-hash-rows?data_hash=0x…` — the stored
/// `cell_by_data_hash` rows under one data hash, each with the cell it names
/// (live or consumed) and that cell's stored data size. Raw and bounded, from
/// the request's one read pin; a dangling or malformed row is a 500 naming it.
/// The verifier asks for the hash of empty data, which must have no row, and
/// for the data hash of each genesis output: a row exists iff its cell is a
/// code cell (`keys::is_code_cell`).
async fn export_data_hash_rows(
    State(state): State<Arc<AppState>>,
    Query(query): Query<DataHashRowsQuery>,
) -> ApiResult<DataHashRowsResponse> {
    let data_hash = parse_hash32(&query.data_hash, "data_hash")?;
    let data_hash_hex = hex0x(&data_hash);
    let limit = query.limit.unwrap_or(MAX_DATA_HASH_ROWS);
    if limit == 0 || limit > MAX_DATA_HASH_ROWS {
        return Err(ApiError::bad_request(format!(
            "limit must be between 1 and {MAX_DATA_HASH_ROWS}, got {limit}"
        )));
    }
    let store = state.store.clone();
    let cells_store = state.append_only_store.clone();
    let page = tokio::task::spawn_blocking(move || {
        store.list_data_hash_index_rows(&data_hash, limit, &cells_store)
    })
    .await
    .map_err(|e| ApiError::internal(format!("data-hash export task failed: {e}")))?
    .map_err(|e| ApiError::internal(e.to_string()))?;
    ok(DataHashRowsResponse {
        data_hash: data_hash_hex,
        rows: page
            .rows
            .into_iter()
            .map(|row| DataHashRowResponse {
                tx_hash: hex0x(&row.tx_hash),
                output_index: row.output_index,
                created_at_block: row.created_at_block,
                live: row.live,
                data_size: row.data_size,
            })
            .collect(),
        complete: page.complete,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityStatisticsRequest {
    pub entities: Vec<EntityRef>,
    /// Refuse the export unless the store is still on this anchor.
    pub expected_anchor: Option<AnchorRef>,
    /// Row cap per entity; defaults to (and may not exceed) [`MAX_DAILY_ROWS`].
    pub max_daily_rows: Option<usize>,
    /// Export the stored chain-time calendar as an explicit dependency, not
    /// as an independently verified chain clock.
    #[serde(default)]
    pub include_calendar: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityRef {
    pub kind: String,
    pub id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnchorRef {
    pub block_number: i64,
    pub block_hash: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Anchor {
    pub block_number: i64,
    pub block_hash: String,
}

/// The coverage contract for entity-statistics undo, as the write path stored
/// it.
///
/// `coverageFloorBlock` is the lowest block a shallow reorg can still be undone
/// to; `updatedAtBlock` is the committed tip when that floor was last advanced.
/// Both are published because a floor without the tip it was written at cannot
/// be told from a stale one.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityStatsUndoContract {
    pub version: u32,
    pub coverage_floor_block: i64,
    pub updated_at_block: i64,
}

/// What the primary's hourly-bucket retention boundary is, per family.
///
/// Retention is executed, and recorded, one family at a time. There is
/// deliberately no cross-family verdict here: `token` being settled says
/// nothing about `mnft`, and one collapsed answer would hide exactly the
/// half-swept family a verifier has to look at.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HourlyRetentionReport {
    pub token: HourlyRetentionFamilyReport,
    pub mnft: HourlyRetentionFamilyReport,
}

/// One family's retention evidence.
///
/// A family the store holds no row for answers `"unknown"`: the API's own clock
/// is not a substitute for the deletion the primary actually performed, and a
/// zero boundary would read as "nothing was ever pruned".
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum HourlyRetentionFamilyReport {
    State(HourlyRetentionState),
    Unknown(&'static str),
}

/// One family's retention state, exactly as the writer stored it.
///
/// `executedCutoffHour` is a boundary a reader may trust **only** when
/// `authoritative` is true. The writer advances it only when a round reaches
/// the end of the family; a round that stopped at `cursor` has deleted just the
/// keys before that cursor, so between `executedCutoffHour` and
/// `roundInProgressCutoffHour` some buckets are gone and some are not. Nothing
/// here is repaired or defaulted — a family whose first round never finished
/// reports the sentinel the store holds, with `authoritative: false` saying not
/// to read it as an hour.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HourlyRetentionState {
    /// True only when the last recorded round ran to the end of this family.
    pub authoritative: bool,
    pub policy_version: u32,
    pub executed_cutoff_hour: i64,
    /// The cutoff an in-flight round is sweeping towards; `null` when no round
    /// is in flight. Diagnostic only — never a retention boundary.
    pub round_in_progress_cutoff_hour: Option<i64>,
    /// Where the in-flight round stopped, hex-encoded; `null` once complete.
    pub cursor: Option<String>,
    pub round_started_at: i64,
    pub round_completed_at: Option<i64>,
}

/// Whether the last recorded round for a family ran to the end of it.
///
/// The writer clears `cursor` and sets `round_completed_at` at the one moment a
/// round reaches the end of the family, which is also the only moment
/// `executed_cutoff_hour` advances. Requiring both is the same condition read
/// twice, and a store where they disagree is one this endpoint must not call
/// settled.
fn round_is_complete(state: &ckbadger_store::types::HourlyRetentionState) -> bool {
    state.cursor.is_none() && state.round_completed_at.is_some()
}

/// Read one family's retention row, or report that there is none.
///
/// A row filed under one family that claims to be another is a corrupt key or a
/// corrupt value; it is an error rather than a relabelled answer, because the
/// whole point of this field is to tell legitimate retention from corruption.
fn read_hourly_retention(
    store: &ckbadger_store::CkbadgerStore,
    family: ckbadger_store::types::HourlyRetentionFamily,
) -> anyhow::Result<HourlyRetentionFamilyReport> {
    let Some(state) = store.get_hourly_retention_state(family)? else {
        return Ok(HourlyRetentionFamilyReport::Unknown("unknown"));
    };
    if state.family != family {
        return Err(anyhow::anyhow!(
            "hourly retention row stored under family '{}' reports family '{}'",
            family.as_str(),
            state.family.as_str()
        ));
    }
    Ok(HourlyRetentionFamilyReport::State(HourlyRetentionState {
        authoritative: round_is_complete(&state),
        policy_version: state.policy_version,
        executed_cutoff_hour: state.executed_cutoff_hour,
        round_in_progress_cutoff_hour: state.round_in_progress_cutoff_hour,
        cursor: state.cursor.as_deref().map(hex0x),
        round_started_at: state.round_started_at,
        round_completed_at: state.round_completed_at,
    }))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportState {
    /// A bulk-build session that has not been closed out.
    pub bulk_session_in_progress: bool,
    pub live_cell_summary_initialized: bool,
    pub deep_fork_detected: bool,
    pub entity_stats_undo_contract: Option<EntityStatsUndoContract>,
    pub hourly_retention: HourlyRetentionReport,
}

impl ExportState {
    /// Whether a write-path phase is still in flight over this view.
    ///
    /// `live_cell_summary_initialized` is reported but does not gate: it says
    /// the first block-end publish has happened, not that one is running.
    fn mid_write(&self) -> bool {
        self.bulk_session_in_progress || self.deep_fork_detected
    }
}

/// The script that gives an entity its identity, as the index stores it.
///
/// Published so the verifier can build its chain query from the same pinned
/// read as the rows, instead of asking a public endpoint that also computes
/// aggregates — and therefore fails exactly when the aggregates are the thing
/// under suspicion.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedScript {
    pub code_hash: String,
    pub hash_type: String,
    pub args: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyDeltaRow {
    pub date: u32,
    /// Net live capacity change, in shannons, as an exact decimal string.
    pub capacity_delta: String,
    /// Net live occupied ("knowledge") change, in shannons, exact decimal.
    pub knowledge_delta: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityStatistics {
    pub kind: String,
    pub id: String,
    /// Whether the entity exists in the index that should retain it. `null`
    /// when the state withheld the export.
    pub present: Option<bool>,
    /// Rows the store holds for this entity. `null` when withheld.
    pub row_count: Option<u64>,
    /// The entity's identifying script. `null` when the entity is absent or
    /// the state withheld the export.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_script: Option<ExportedScript>,
    /// True only when every stored row for this entity is in `daily`.
    pub complete: bool,
    /// The index's current live capacity for this entity, in shannons.
    ///
    /// A token has **no separately stored current value**: this is the same
    /// checked accumulation of the same daily rows that the public
    /// `/tokens/{hash}` endpoint reports, read under this request's pin. It is
    /// published so the verifier can compare the index's answer against the
    /// chain's live cell set, which is computed independently; it is not a
    /// second stored figure. It accumulates *every* stored row, not just the
    /// rows returned in `daily`.
    pub current_capacity: Option<String>,
    /// As `currentCapacity`, for occupied ("knowledge") capacity.
    pub current_knowledge: Option<String>,
    /// Why the current totals could not be computed, when they could not.
    ///
    /// The accumulation is checked (no negative live capacity, occupied never
    /// above capacity), so a corrupt row series makes it fail. That is
    /// evidence, not a server fault: it is reported here while the daily rows
    /// are still exported, so the verifier can prove exactly which day is
    /// wrong instead of receiving a 500.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_error: Option<String>,
    pub daily: Vec<DailyDeltaRow>,
}

/// Why an export was refused: the caller pinned an anchor the store has moved
/// past. Structured so a client can re-pin without parsing prose.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnchorMismatch {
    pub expected: Anchor,
    pub actual: Anchor,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityStatisticsResponse {
    pub anchor: Anchor,
    pub state: ExportState,
    /// True only when every requested entity and optional calendar were
    /// exported completely over a settled view.
    pub complete: bool,
    /// Present only when `expectedAnchor` did not match, in which case no
    /// numbers were exported at all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor_mismatch: Option<AnchorMismatch>,
    pub entities: Vec<EntityStatistics>,
    pub calendar: Option<IndexedCalendar>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedCalendar {
    pub source: &'static str,
    pub independently_verified: bool,
    /// Whether the exported intervals cover every height from zero to anchor;
    /// this does not say that the anchor's current calendar day has ended.
    pub complete: bool,
    pub buckets: Vec<IndexedCalendarBucket>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedCalendarBucket {
    pub date: u32,
    /// Inclusive canonical block range. Empty dates have no bucket.
    pub start_block: i64,
    pub end_block: i64,
}

/// Export the index's calendar, including quiet blocks that never touch an
/// entity. This deliberately trusts persisted chain time; boundary checks do
/// not independently establish the running maximum of every raw header.
/// The caller holds the request pin throughout this O(days * log(height)) walk.
fn export_indexed_calendar(
    store: &ckbadger_store::CkbadgerStore,
    anchor: &Anchor,
    budget_bytes: &mut usize,
) -> anyhow::Result<IndexedCalendar> {
    anyhow::ensure!(
        anchor.block_number >= 0,
        "negative calendar anchor: block={} hash={}",
        anchor.block_number,
        anchor.block_hash
    );
    let (tip, tip_header) = store.get_sync_tip_block()?.with_context(|| {
        format!(
            "missing calendar header tip: anchor_block={} anchor_hash={}",
            anchor.block_number, anchor.block_hash
        )
    })?;
    anyhow::ensure!(tip == anchor.block_number && tip_header.hash.len() == 32 && hex0x(&tip_header.hash) == anchor.block_hash,
        "calendar anchor does not match header tip: anchor_block={} anchor_hash={} header_block={tip} header_hash={}",
        anchor.block_number, anchor.block_hash, hex0x(&tip_header.hash));

    let read_header = |block| -> anyhow::Result<ckbadger_store::types::CachedBlockHeader> {
        store.get_block_header(block)?.with_context(|| {
            format!(
                "missing calendar header: block={block} anchor_block={} anchor_hash={}",
                anchor.block_number, anchor.block_hash
            )
        })
    };
    let mut start_block = 0;
    let mut start_header = read_header(start_block)?;
    let mut calendar = IndexedCalendar {
        source: "indexed_chain_time",
        independently_verified: false,
        complete: false,
        buckets: Vec::new(),
    };
    // Charge the serialized calendar and its outer field, including commas.
    // `complete:false` is one byte longer than the eventual complete value.
    let envelope_bytes = serde_json::to_vec(&calendar)?.len() + ",\"calendar\":".len();
    if envelope_bytes > *budget_bytes {
        return Ok(calendar);
    }
    *budget_bytes -= envelope_bytes;
    loop {
        if calendar.buckets.len() == MAX_CALENDAR_BUCKETS {
            return Ok(calendar);
        }
        let day = stats_day(start_header.chain_time_ms)
            .with_context(|| format!("invalid calendar start date: block={start_block}"))?;
        let date: u32 = day.format("%Y%m%d").to_string().parse().with_context(|| {
            format!("calendar date cannot be represented: block={start_block} date={day}")
        })?;
        if let Some(previous) = calendar.buckets.last() {
            anyhow::ensure!(date > previous.date,
                "calendar dates are not increasing: block={start_block} date={date} previous_date={}", previous.date);
        }
        let threshold_ms = utc8_day_end_ms(day).with_context(|| {
            format!("calendar boundary overflow: block={start_block} date={date}")
        })?;
        let next_block = store.find_first_block_at_or_after_chain_time_ms(threshold_ms)
            .with_context(|| format!("calendar boundary search failed: block={start_block} date={date} threshold_ms={threshold_ms}"))?;
        let next = match next_block {
            Some(block) => {
                anyhow::ensure!(block > start_block && block <= anchor.block_number,
                    "invalid calendar interval: start_block={start_block} next_block={block} anchor_block={} date={date}", anchor.block_number);
                let header = read_header(block)?;
                let next_day = stats_day(header.chain_time_ms)
                    .with_context(|| format!("invalid calendar next date: block={block}"))?;
                anyhow::ensure!(next_day > day && header.chain_time_ms >= threshold_ms,
                    "calendar next boundary date mismatch: block={block} date={next_day} previous_date={date} chain_time_ms={} threshold_ms={threshold_ms}", header.chain_time_ms);
                Some((block, header))
            }
            None => None,
        };
        let end_block = match &next {
            Some((block, _)) => block - 1,
            None => anchor.block_number,
        };
        anyhow::ensure!(end_block >= start_block,
            "inverted calendar interval: start_block={start_block} end_block={end_block} date={date}");
        let end_header = if end_block == anchor.block_number {
            &tip_header
        } else if end_block == start_block {
            &start_header
        } else {
            &read_header(end_block)?
        };
        let end_day = stats_day(end_header.chain_time_ms)
            .with_context(|| format!("invalid calendar end date: block={end_block}"))?;
        anyhow::ensure!(end_day == day && end_header.chain_time_ms >= start_header.chain_time_ms,
            "calendar interval boundary date mismatch: start_block={start_block} start_date={day} end_block={end_block} end_date={end_day} start_chain_time_ms={} end_chain_time_ms={}",
            start_header.chain_time_ms, end_header.chain_time_ms);
        let bucket = IndexedCalendarBucket {
            date,
            start_block,
            end_block,
        };
        let cost = serde_json::to_vec(&bucket)?.len() + usize::from(!calendar.buckets.is_empty());
        if cost > *budget_bytes {
            return Ok(calendar);
        }
        *budget_bytes -= cost;
        calendar.buckets.push(bucket);
        match next {
            Some((block, header)) => {
                start_block = block;
                start_header = header;
            }
            None => {
                calendar.complete = true;
                return Ok(calendar);
            }
        }
    }
}

fn hex0x(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(bytes))
}

/// The wire name of a stored `hash_type` discriminant.
///
/// An unknown value is an error: guessing one would publish a script that
/// hashes to something other than the entity it names.
fn hash_type_name(hash_type: u8) -> anyhow::Result<&'static str> {
    ckbadger_common::hash_type_label(hash_type)
        .ok_or_else(|| anyhow::anyhow!("unknown stored hash_type {hash_type}"))
}

/// Validate the request against the server's hard caps before any store read.
///
/// Over a hard cap is a request error, not a smaller export: answering a
/// 17-entity request with 16 entities would hand the verifier a silently
/// narrowed scope.
fn validate(request: &EntityStatisticsRequest) -> Result<usize, ApiRouteError> {
    if request.entities.is_empty() {
        return Err(ApiError::bad_request(
            "entities must name at least one entity; an empty selection verifies nothing",
        ));
    }
    if request.entities.len() > MAX_ENTITIES {
        return Err(ApiError::bad_request(format!(
            "too many entities: {} requested, the server exports at most {MAX_ENTITIES} per request",
            request.entities.len()
        )));
    }
    let max_daily_rows = request.max_daily_rows.unwrap_or(MAX_DAILY_ROWS);
    if max_daily_rows == 0 || max_daily_rows > MAX_DAILY_ROWS {
        return Err(ApiError::bad_request(format!(
            "maxDailyRows must be between 1 and {MAX_DAILY_ROWS}, got {max_daily_rows}"
        )));
    }
    for (index, entity) in request.entities.iter().enumerate() {
        if !SUPPORTED_KINDS.contains(&entity.kind.as_str()) {
            return Err(ApiError::bad_request(format!(
                "entities[{index}].kind '{}' is not exported by this endpoint; supported: {}",
                entity.kind,
                SUPPORTED_KINDS.join(", ")
            )));
        }
    }
    Ok(max_daily_rows)
}

/// One entity's identity as the store keys it.
#[derive(Debug)]
struct ResolvedEntity {
    kind: String,
    id: String,
    key: Vec<u8>,
}

fn resolve(request: &EntityStatisticsRequest) -> Result<Vec<ResolvedEntity>, ApiRouteError> {
    request
        .entities
        .iter()
        .enumerate()
        .map(|(index, entity)| {
            let key = parse_hash32(&entity.id, &format!("entities[{index}].id"))?;
            Ok(ResolvedEntity {
                kind: entity.kind.clone(),
                id: hex0x(&key),
                key,
            })
        })
        .collect()
}

async fn export_entity_statistics(
    State(state): State<Arc<AppState>>,
    Json(request): Json<EntityStatisticsRequest>,
) -> ApiResult<EntityStatisticsResponse> {
    let max_daily_rows = validate(&request)?;
    let entities = resolve(&request)?;

    let store = state.store.clone();
    let expected = request.expected_anchor;
    let include_calendar = request.include_calendar;

    // Every read below runs inside this request's pinned read view, so the
    // anchor, the state flags and the rows are one coherent picture.
    let response = tokio::task::spawn_blocking(move || -> anyhow::Result<Result<EntityStatisticsResponse, ApiRouteError>> {
        let sync = store.get_sync_status()?;
        if sync.tip_block_hash.is_empty() {
            return Ok(Err(ApiError::initializing(
                "the indexer has not published a sync tip yet; there is no anchor to export against",
            )));
        }
        let anchor = Anchor {
            block_number: sync.tip_block_number,
            block_hash: hex0x(&sync.tip_block_hash),
        };

        let export_state = ExportState {
            bulk_session_in_progress: store.get_bulk_build_session_marker()?.is_some(),
            live_cell_summary_initialized: store.is_live_cell_summary_initialized()?,
            deep_fork_detected: sync.deep_fork_detected,
            // Both come from the same pin as the rows they qualify: a coverage
            // floor read from a later view would describe a store the exported
            // numbers never came from.
            entity_stats_undo_contract: store.get_entity_stats_undo_contract()?.map(|contract| {
                EntityStatsUndoContract {
                    version: contract.version,
                    coverage_floor_block: contract.coverage_floor_block,
                    updated_at_block: contract.updated_at_block,
                }
            }),
            hourly_retention: HourlyRetentionReport {
                token: read_hourly_retention(
                    &store,
                    ckbadger_store::types::HourlyRetentionFamily::Token,
                )?,
                mnft: read_hourly_retention(
                    &store,
                    ckbadger_store::types::HourlyRetentionFamily::Mnft,
                )?,
            },
        };

        // A pinned anchor the store has moved past is the chain moving, not a
        // malformed request: nothing is exported, and the caller is handed the
        // actual anchor to re-pin to. Comparing rows from this view against an
        // anchor from another is exactly what the pin exists to prevent.
        let anchor_mismatch = match expected {
            Some(expected) => {
                let expected_hash = expected.block_hash.to_lowercase();
                let expected_hash = if expected_hash.starts_with("0x") {
                    expected_hash
                } else {
                    format!("0x{expected_hash}")
                };
                if expected.block_number != anchor.block_number
                    || expected_hash != anchor.block_hash
                {
                    Some(AnchorMismatch {
                        expected: Anchor {
                            block_number: expected.block_number,
                            block_hash: expected_hash,
                        },
                        actual: Anchor {
                            block_number: anchor.block_number,
                            block_hash: anchor.block_hash.clone(),
                        },
                    })
                } else {
                    None
                }
            }
            None => None,
        };

        let withhold = anchor_mismatch.is_some() || export_state.mid_write();
        let mut budget_bytes = MAX_RESPONSE_BYTES;
        let calendar = if include_calendar && !withhold {
            Some(export_indexed_calendar(&store, &anchor, &mut budget_bytes)?)
        } else {
            None
        };
        let mut exported = Vec::with_capacity(entities.len());

        for entity in &entities {
            if withhold {
                exported.push(EntityStatistics {
                    kind: entity.kind.clone(),
                    id: entity.id.clone(),
                    present: None,
                    row_count: None,
                    type_script: None,
                    complete: false,
                    current_capacity: None,
                    current_knowledge: None,
                    current_error: None,
                    daily: Vec::new(),
                });
                continue;
            }

            let token = crate::token_identity::get_token(&store, &entity.key)?;
            let present = token.is_some();
            let type_script = token
                .as_ref()
                .map(|info| {
                    Ok::<_, anyhow::Error>(ExportedScript {
                        code_hash: hex0x(&info.type_code_hash),
                        hash_type: hash_type_name(info.hash_type)?.to_string(),
                        args: hex0x(&info.type_args),
                    })
                })
                .transpose()?;
            // One row per day this entity had activity, so the read is bounded
            // by chain age rather than by anything the request controls.
            // Streaming it would need a store-side iterator, which this
            // endpoint does not have; the rows are consumed by value and only
            // the capped page is retained.
            let stored = store.list_token_daily_deltas_in_range(&entity.key, None, None)?;
            let row_count = stored.len() as u64;

            // The index's own answer for "what is live now", accumulated over
            // every stored row with the same checked helper the public token
            // endpoint uses — never over just the page returned below.
            let accumulated = accumulate_owned_capacity(
                stored
                    .iter()
                    .map(|(_, delta)| (delta.owned_capacity_delta, delta.owned_knowledge_delta)),
            );
            let (current_capacity, current_knowledge, current_error) = match accumulated {
                Ok((capacity, knowledge)) => {
                    (Some(capacity.to_string()), Some(knowledge.to_string()), None)
                }
                Err(error) => (None, None, Some(format!("{error:#}"))),
            };

            let mut daily = Vec::with_capacity(stored.len().min(max_daily_rows));
            for (date, delta) in stored {
                if daily.len() >= max_daily_rows {
                    break;
                }
                let capacity_delta = delta.owned_capacity_delta.to_string();
                let knowledge_delta = delta.owned_knowledge_delta.to_string();
                let cost = ROW_OVERHEAD_BYTES + capacity_delta.len() + knowledge_delta.len();
                if cost > budget_bytes {
                    break;
                }
                budget_bytes -= cost;
                daily.push(DailyDeltaRow {
                    date,
                    capacity_delta,
                    knowledge_delta,
                });
            }

            exported.push(EntityStatistics {
                kind: entity.kind.clone(),
                id: entity.id.clone(),
                present: Some(present),
                row_count: Some(row_count),
                type_script,
                complete: daily.len() as u64 == row_count,
                current_capacity,
                current_knowledge,
                current_error,
                daily,
            });
        }

        let complete = !withhold && exported.iter().all(|e| e.complete)
            && calendar.as_ref().is_none_or(|calendar| calendar.complete);
        Ok(Ok(EntityStatisticsResponse {
            anchor,
            state: export_state,
            complete,
            anchor_mismatch,
            entities: exported,
            calendar,
        }))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e: anyhow::Error| ApiError::internal(format!("{e:#}")))?;

    ok(response?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The export names a stored hash_type through the workspace's one table:
    /// `data2` is 4, and a byte the table does not know is an error, not a
    /// guess.
    #[test]
    fn hash_type_name_comes_from_the_one_table() {
        assert_eq!(hash_type_name(0).unwrap(), "data");
        assert_eq!(hash_type_name(1).unwrap(), "type");
        assert_eq!(hash_type_name(2).unwrap(), "data1");
        assert_eq!(hash_type_name(4).unwrap(), "data2");
        let err = hash_type_name(3).unwrap_err().to_string();
        assert!(err.contains("unknown stored hash_type 3"), "{err}");
    }

    fn request(
        entities: Vec<(&str, &str)>,
        max_daily_rows: Option<usize>,
    ) -> EntityStatisticsRequest {
        EntityStatisticsRequest {
            entities: entities
                .into_iter()
                .map(|(kind, id)| EntityRef {
                    kind: kind.to_string(),
                    id: id.to_string(),
                })
                .collect(),
            expected_anchor: None,
            max_daily_rows,
            include_calendar: false,
        }
    }

    fn hash(byte: u8) -> String {
        format!("0x{}", hex::encode([byte; 32]))
    }

    #[test]
    fn the_default_row_cap_is_the_server_maximum() {
        let id = hash(1);
        assert_eq!(
            validate(&request(vec![("token", &id)], None)).unwrap(),
            MAX_DAILY_ROWS
        );
    }

    #[test]
    fn a_row_cap_over_the_maximum_is_refused_rather_than_clamped() {
        let id = hash(1);
        let error = validate(&request(vec![("token", &id)], Some(MAX_DAILY_ROWS + 1)))
            .expect_err("over the hard cap must be a request error");
        assert_eq!(error.0, axum::http::StatusCode::BAD_REQUEST);
        assert!(error.1 .0.message.contains(&MAX_DAILY_ROWS.to_string()));
    }

    #[test]
    fn a_zero_row_cap_is_refused() {
        let id = hash(1);
        assert!(validate(&request(vec![("token", &id)], Some(0))).is_err());
    }

    #[test]
    fn an_unsupported_kind_names_what_is_supported() {
        let id = hash(1);
        let error = validate(&request(vec![("cluster", &id)], None)).unwrap_err();
        assert!(error.1 .0.message.contains("token"));
    }

    #[test]
    fn mid_write_states_are_exactly_the_in_progress_ones() {
        let base = || ExportState {
            bulk_session_in_progress: false,
            live_cell_summary_initialized: false,
            deep_fork_detected: false,
            entity_stats_undo_contract: None,
            hourly_retention: HourlyRetentionReport {
                token: HourlyRetentionFamilyReport::Unknown("unknown"),
                mnft: HourlyRetentionFamilyReport::Unknown("unknown"),
            },
        };
        assert!(!base().mid_write());
        assert!(ExportState {
            bulk_session_in_progress: true,
            ..base()
        }
        .mid_write());
        assert!(ExportState {
            deep_fork_detected: true,
            ..base()
        }
        .mid_write());
        assert!(
            !ExportState {
                live_cell_summary_initialized: true,
                ..base()
            }
            .mid_write(),
            "an initialized live-cell summary is reported, not a gate"
        );
    }

    #[test]
    fn an_id_that_is_not_a_32_byte_hash_is_refused() {
        let error = resolve(&request(vec![("token", "0x1234")], None)).unwrap_err();
        assert_eq!(error.0, axum::http::StatusCode::BAD_REQUEST);
        assert!(error.1 .0.message.contains("entities[0].id"));
    }

    #[test]
    fn a_family_with_no_retention_row_serializes_as_a_bare_string() {
        let json = serde_json::to_value(HourlyRetentionFamilyReport::Unknown("unknown")).unwrap();
        assert_eq!(json, serde_json::json!("unknown"));
    }

    /// `authoritative` is the one derived bit this endpoint publishes, so the
    /// exact condition is pinned here rather than only through the store.
    #[test]
    fn only_a_finished_round_is_authoritative() {
        let state = |cursor: Option<Vec<u8>>, completed_at: Option<i64>| {
            ckbadger_store::types::HourlyRetentionState {
                policy_version: 1,
                family: ckbadger_store::types::HourlyRetentionFamily::Token,
                executed_cutoff_hour: 1,
                round_in_progress_cutoff_hour: None,
                cursor,
                round_started_at: 0,
                round_completed_at: completed_at,
            }
        };
        assert!(round_is_complete(&state(None, Some(1))));
        assert!(
            !round_is_complete(&state(Some(vec![0x01]), Some(1))),
            "a cursor means the sweep stopped part-way"
        );
        assert!(
            !round_is_complete(&state(None, None)),
            "a round that never completed has no boundary to offer"
        );
    }
}
