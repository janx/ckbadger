use axum::{http::StatusCode, Json};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize)]
pub struct ApiError {
    pub error: String,
    pub message: String,
    /// Set only on `derive_pending`: which indexer derivation the endpoint
    /// waits for, and how far it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub derive: Option<Box<DerivePending>>,
}

/// Progress of the indexer derivation a `503 derive_pending` waits for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DerivePending {
    /// The derived aggregate, e.g. `dao_live_agg`.
    pub aggregate: String,
    /// `not_started` | `running` | `outdated` (the rows predate this
    /// API's version; the indexer derives them again).
    pub state: String,
    /// Source rows folded so far (running only).
    pub rows_done: Option<u64>,
    /// The sync tip the running derivation's snapshot was taken at.
    pub derived_from_tip: Option<i64>,
}

impl ApiError {
    pub fn new(error: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            error: error.into(),
            message: message.into(),
            derive: None,
        }
    }

    /// The endpoint reads an indexer-derived aggregate that is not complete
    /// yet. Transient: the indexer is deriving it (or will once sync is near
    /// the tip); nothing stands in for the rows meanwhile.
    pub fn derive_pending(pending: DerivePending) -> (StatusCode, Json<Self>) {
        let message = format!(
            "{} is being derived by the indexer (state={}{}); retry later",
            pending.aggregate,
            pending.state,
            pending
                .rows_done
                .map(|rows| format!(", {rows} source rows folded"))
                .unwrap_or_default()
        );
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(Self {
                error: "derive_pending".to_string(),
                message,
                derive: Some(Box::new(pending)),
            }),
        )
    }

    pub fn not_found(message: impl Into<String>) -> (StatusCode, Json<Self>) {
        (StatusCode::NOT_FOUND, Json(Self::new("not_found", message)))
    }

    pub fn bad_request(message: impl Into<String>) -> (StatusCode, Json<Self>) {
        (
            StatusCode::BAD_REQUEST,
            Json(Self::new("bad_request", message)),
        )
    }

    pub fn internal(message: impl Into<String>) -> (StatusCode, Json<Self>) {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(Self::new("internal_error", message)),
        )
    }

    /// A CKB node store read that failed, or found a stored row it cannot
    /// decode; the reader's error names the key. A row that is simply absent
    /// is the reader's `Ok(None)`, which each caller handles as its own case.
    pub fn node_store(error: anyhow::Error) -> (StatusCode, Json<Self>) {
        Self::internal(format!("CKB node store read failed: {error:#}"))
    }

    /// A state that only exists while the indexer is still starting up, and that
    /// resolves on its own as sync progresses (e.g. the genesis baseline or the
    /// first daily snapshot has not been written yet).
    ///
    /// Must stay 503 + `initializing`: that pair is the contract the pre-sync
    /// router serves and the one the SPA's `isNetworkInitializingError` keys its
    /// retry-with-banner UX on. A 500 here reads as a server fault and gets the
    /// error screen instead.
    pub fn initializing(message: impl Into<String>) -> (StatusCode, Json<Self>) {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(Self::new("initializing", message)),
        )
    }

    pub fn warmup_pending(message: impl Into<String>) -> (StatusCode, Json<Self>) {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(Self::new("warmup_pending", message)),
        )
    }

    /// The API's secondary stores have not caught up with the indexer: before
    /// the first successful catch-up, or after repeated failed ones
    /// (`store_readiness`). Transient: the refresh loop keeps retrying, and
    /// the message names the store and its last error.
    pub fn store_catching_up(message: impl Into<String>) -> (StatusCode, Json<Self>) {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(Self::new("store_catching_up", message)),
        )
    }

    /// The resource exists but cannot be served YET: something it is derived
    /// from has not reached the node (e.g. an uncommitted transaction's
    /// parent). Transient by definition, so the caller retries — the response
    /// never carries partial data in its place.
    pub fn service_unavailable(message: impl Into<String>) -> (StatusCode, Json<Self>) {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(Self::new("service_unavailable", message)),
        )
    }

    pub fn unauthorized(message: impl Into<String>) -> (StatusCode, Json<Self>) {
        (
            StatusCode::UNAUTHORIZED,
            Json(Self::new("unauthorized", message)),
        )
    }
}

/// Cursor-based pagination response for efficient large dataset traversal.
/// Uses keyset pagination instead of OFFSET for O(1) page access.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CursorPaginatedResponse<T> {
    pub data: Vec<T>,
    /// Total count of items. Null when count is expensive (large table scans).
    /// Use pre-aggregated counts from sync:status or address_balances when available.
    ///
    /// Always the COMMITTED count. Provisional tx-pool rows are reported beside
    /// it in `pool`, never added to it: chain truth and unconfirmed state are
    /// two different facts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<i64>,
    pub limit: i64,
    pub has_more: bool,
    /// Cursor for the next page (null if no more data)
    pub next_cursor: Option<String>,
    /// State of the tx-pool segment on this page. Present only on page one of
    /// the endpoints that serve pool rows; pool rows never enter a cursor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pool: Option<crate::pool::PoolSummaryResponse>,
}

/// Where a page of a holders ranking starts: after the place of its cursor `(count, owner)` in the
/// ranking's order (count desc, owner asc), whether or not that holder still stands there (lane exactness, part A2,
/// S1: a cursor whose holder moved or left was a 400). `ranking` is in that order; a page without
/// a cursor starts at the top. The page's first rank is this index plus one.
pub fn ranked_page_start(ranking: &[(Vec<u8>, i64)], cursor: Option<&(i64, Vec<u8>)>) -> usize {
    match cursor {
        None => 0,
        Some((count, owner)) => ranking.partition_point(|(lock, held)| {
            *held > *count || (*held == *count && lock.as_slice() <= owner.as_slice())
        }),
    }
}

/// A page of a collection's holders, ranked, with the rank of its first row (lane exactness, part
/// A, A3): the 1-based position, in the request's read view, of the row the page starts at, counted
/// with its rows and its total. A page computed the rank from the rows it had read before, which is
/// wrong once the list moves between two reads.
///
/// `live_items` (polish lane K, finding 4.3): the live items every holder of the ranking holds, the
/// sum of the ranking's counts, read with the page's rows in one view: the whole a holder's share
/// is of, so a page states "2,881 of 5,040" from one response, never from two reads.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionHoldersPage<T> {
    #[serde(flatten)]
    pub page: CursorPaginatedResponse<T>,
    pub first_rank: u64,
    pub live_items: u64,
}

/// The live items a holders ranking holds: the sum of its counts, each a positive count (a holder
/// of no live item is no holder). An overflow or a count under one is a broken ranking, refused
/// with the collection named.
pub fn ranking_live_items(
    ranking: &[(Vec<u8>, i64)],
    collection: &str,
) -> Result<u64, ApiRouteError> {
    ranking.iter().try_fold(0u64, |sum, (owner, count)| {
        let count = u64::try_from(*count)
            .ok()
            .filter(|count| *count > 0)
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "{collection}: holder 0x{} holds {count} live items",
                    hex::encode(owner)
                ))
            })?;
        sum.checked_add(count).ok_or_else(|| {
            ApiError::internal(format!("{collection}: the holders' live items overflow"))
        })
    })
}

impl<T: Serialize + Clone> CursorPaginatedResponse<T> {
    pub fn new(data: Vec<T>, total: i64, limit: i64, next_cursor: Option<String>) -> Self {
        let has_more = next_cursor.is_some();
        Self {
            data,
            total: Some(total),
            limit,
            has_more,
            next_cursor,
            pool: None,
        }
    }

    /// A response whose total may be unknown (`null`), e.g. while the count
    /// it comes from is still being derived.
    pub fn with_optional_total(
        data: Vec<T>,
        total: Option<i64>,
        limit: i64,
        next_cursor: Option<String>,
    ) -> Self {
        let has_more = next_cursor.is_some();
        Self {
            data,
            total,
            limit,
            has_more,
            next_cursor,
            pool: None,
        }
    }

    /// Create a response without a total count (avoids expensive COUNT queries).
    /// has_more is determined by fetching limit+1 rows.
    pub fn without_total(data: Vec<T>, limit: i64, next_cursor: Option<String>) -> Self {
        let has_more = next_cursor.is_some();
        Self {
            data,
            total: None,
            limit,
            has_more,
            next_cursor,
            pool: None,
        }
    }

    /// Attach the tx-pool segment's state to a page-one response.
    pub fn with_pool(mut self, pool: crate::pool::PoolSummaryResponse) -> Self {
        self.pool = Some(pool);
        self
    }
}

/// Encode cursor from block_number and index (for transactions, cells, etc.)
pub fn encode_cursor(block_number: i64, index: i32) -> String {
    format!("{}:{}", block_number, index)
}

/// Encode cursor from single i64 value (for tables with simple id ordering)
pub fn encode_cursor_single(id: i64) -> String {
    id.to_string()
}

/// Decode cursor to single i64 value
pub fn decode_cursor_single(cursor: &str) -> Option<i64> {
    cursor.parse().ok()
}

pub type ApiResult<T> = Result<Json<T>, (StatusCode, Json<ApiError>)>;

/// Common error type used by route handlers.
pub type ApiRouteError = (StatusCode, Json<ApiError>);

/// Sync status for WebSocket broadcasts and the statistics endpoint, built in one place
/// (`crate::sync_status`). It states two facts, never mixed: how far behind the node the store is
/// (`blocks_behind`, from `synced_block` and `tip_block`) and whether its indexer writes
/// (`indexer`); `sync_mode` is the verdict of the two, and every speed, estimate and "syncing"
/// claim follows it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatusResponse {
    /// The indexer writes and the store is more than 100 blocks behind the node.
    pub is_syncing: bool,
    pub synced_block: i64,
    pub tip_block: i64,
    /// `tip_block - synced_block`: how far behind the node the store is (below 0 while the node
    /// is behind the store).
    pub blocks_behind: i64,
    pub progress: f64,
    /// Null unless `is_syncing`.
    pub estimated_time: Option<String>,
    /// The store is more than 1,000 blocks behind the node, whether or not its indexer writes.
    pub chart_data_may_be_incomplete: bool,
    /// The speeds: null unless `is_syncing`.
    pub blocks_per_second: Option<f64>,
    pub ema_blocks_per_second: Option<f64>,
    pub txs_per_second: Option<f64>,
    pub ema_txs_per_second: Option<f64>,
    /// `bulk` / `normal` while the indexer writes and is behind, `synced` while it writes at the
    /// tip, `stalled` while it does not write, at any lag.
    pub sync_mode: String,
    pub started_at: Option<i64>,
    /// To the bulk sync's completion, or to now while the indexer writes; null for a sync that
    /// neither completed nor runs.
    pub elapsed_time: Option<String>,
    pub total_time: Option<String>,
    /// Whether the store's indexer writes, from the runtime status it keeps.
    pub indexer: IndexerStatusResponse,
}

/// Whether the store's indexer writes (`ckbadger_store::IndexerActivity`, the one decision), with
/// what the runtime status records of it. Times are Unix seconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum IndexerStatusResponse {
    /// A run is active and its last heartbeat is at most 60 s old.
    #[serde(rename_all = "camelCase")]
    Running { heartbeat_at: i64 },
    /// A run is marked active but its last heartbeat is older than 60 s and no shutdown is
    /// recorded: nothing has been written since `heartbeat_at`.
    #[serde(rename_all = "camelCase")]
    Silent { heartbeat_at: i64 },
    /// The last run recorded its shutdown.
    #[serde(rename_all = "camelCase")]
    Stopped {
        stopped_at: i64,
        reason: String,
        exit_code: i32,
    },
    /// No run was ever recorded on this store.
    #[serde(rename = "none")]
    NoRun,
}

impl From<ckbadger_store::IndexerActivity> for IndexerStatusResponse {
    fn from(activity: ckbadger_store::IndexerActivity) -> Self {
        use ckbadger_store::IndexerActivity;
        match activity {
            IndexerActivity::NoRun => Self::NoRun,
            IndexerActivity::Running { heartbeat_at } => Self::Running { heartbeat_at },
            IndexerActivity::Silent { heartbeat_at } => Self::Silent { heartbeat_at },
            IndexerActivity::Stopped {
                stopped_at,
                reason,
                exit_code,
            } => Self::Stopped {
                stopped_at,
                reason,
                exit_code,
            },
        }
    }
}

pub fn ok<T: Serialize>(data: T) -> ApiResult<T> {
    Ok(Json(data))
}

/// Default pagination limit shared across all route modules.
pub fn default_limit() -> i64 {
    50
}

/// Map CKB script hash_type integer to its string representation.
/// Returns `None` for unknown hash_type values so callers must handle them explicitly.
pub fn hash_type_to_str(hash_type: i16) -> Option<&'static str> {
    u8::try_from(hash_type)
        .ok()
        .and_then(ckbadger_common::hash_type_label)
}

/// Shared script response type used by transaction, cell, and other route modules.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptResponse {
    pub code_hash: String,
    pub hash_type: String,
    pub args: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptFamilyListItemResponse {
    pub family_id: String,
    pub name: String,
    pub description: Option<String>,
    pub script_kind: Option<String>,
    pub deprecated: bool,
    pub website: Option<String>,
    pub live_cells_count: i64,
    pub cells_count: i64,
    pub owned_capacity_sum: String,
    pub owned_knowledge_sum: String,
    pub versions_count: i64,
    /// Classification of the current registered reference forms. A family may
    /// contain both pinned and replaceable references.
    pub code_classes: Vec<ScriptCodeClassTotalResponse>,
    /// The family's earliest code cell over all its versions (the same first
    /// deployment `/hardforks` marks); `None` when no version has an indexed
    /// code cell.
    pub first_deployed_at: Option<ScriptFirstDeploymentResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptFirstDeploymentResponse {
    pub block_number: i64,
    /// Header timestamp of `blockNumber`, ms.
    pub timestamp_ms: i64,
    pub version_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptCodeClassTotalResponse {
    pub class: String,
    pub lock_cells_count: i64,
    pub lock_owned_capacity_sum: String,
    pub reference_count: i64,
    /// `classSummary` only: matching families with at least one reference of
    /// this class.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family_count: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptFamiliesListResponse {
    #[serde(flatten)]
    pub page: CursorPaginatedResponse<ScriptFamilyListItemResponse>,
    /// All matching families, independent of the current cursor and limit.
    /// Counts and capacity cover lock use of every classified reference.
    pub class_summary: Vec<ScriptCodeClassTotalResponse>,
    pub role_counts: ScriptRoleCountsResponse,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptRoleCountsResponse {
    pub all: i64,
    /// Families used as a lock (a lock-and-type one too).
    pub locks: i64,
    /// Families used as a type (a lock-and-type one too).
    pub types: i64,
    /// Families used as both, in `locks` and in `types` alike (the P3 follow-up, SHOULD 3).
    pub both: i64,
    /// Families with neither role (no cell and no registry role), in neither count.
    pub neither: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptCustodyResponse {
    /// `fixed`, `unspendable`, `one_key`, `multisig`, `unsupported`,
    /// `retired`, `mixed`, or `ambiguous`.
    pub class: String,
    pub lock_code_hash: Option<String>,
    pub lock_hash_type: Option<String>,
    pub lock_args: Option<String>,
    pub threshold: Option<u8>,
    pub key_count: Option<u8>,
    pub require_first_n: Option<u8>,
    pub key_hashes: Vec<String>,
    /// The exact spending transaction that supplied verified multisig config.
    pub verified_by_tx: Option<String>,
    /// The code cell that transaction spent, `0x<tx hash>:<output index>` (with
    /// `verified_by_tx`, or neither): a page opens the transaction at it.
    pub verified_code_cell: Option<String>,
    /// `never_signed`, `verified`, `unavailable`, or `not_applicable`.
    pub witness_state: String,
    /// Every distinct current custodian for a type reference. Multiple
    /// identical-binary code cells may have different owner locks.
    pub owners: Vec<ScriptCustodyOwnerResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptCustodyOwnerResponse {
    pub lock_code_hash: String,
    pub lock_hash_type: String,
    pub lock_args: String,
    pub class: String,
    pub code_cells: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptObservedReferenceResponse {
    pub reference_hash: String,
    pub hash_type: String,
    pub live_cells_count: i64,
    pub cells_count: i64,
    pub owned_capacity_sum: String,
    pub owned_knowledge_sum: String,
    pub current_version_hash: Option<String>,
    pub custody: ScriptCustodyResponse,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptVersionDeploymentResponse {
    pub hash_type: String,
    pub type_reference_hash: Option<String>,
    pub data_reference_hash: String,
    pub code_cell_tx_hash: String,
    pub code_cell_output_index: i32,
    pub deployed_at: i64,
    pub created_at_block: i64,
    pub status: String,
    pub consumed_at_block: Option<i64>,
    pub consumed_by_tx: Option<String>,
    pub custody: ScriptCustodyResponse,
    /// The consuming transaction's index in `consumed_at_block`, from the
    /// consumed marker's position (the script history orders its events by
    /// position). Not served.
    #[serde(skip)]
    pub consumed_tx_index: Option<i32>,
    /// The creating transaction's index in `created_at_block`, from the code
    /// cell's code index row (lane "scripts list", round 2). Not served.
    #[serde(skip)]
    pub created_tx_index: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptVersionDetailResponse {
    pub version_hash: String,
    pub name: String,
    pub description: Option<String>,
    pub script_kind: Option<String>,
    pub website: Option<String>,
    pub deprecated: bool,
    /// Whether the registry lists this version for the family whose page
    /// lists it: it is registered under a hash type (the list `/hardforks`
    /// states as a marker's `hashTypes`) AND it is a version of that family
    /// (`utils::is_registered_for_reference`, the one decision since lane X;
    /// a family lists only its own versions, so the second half holds).
    /// `false` for a binary the chain delivered under the family's Type ID
    /// that the registry does not list: it is the family's version by its
    /// Type ID lineage, observed on chain, and not in the registry.
    pub registered: bool,
    pub canonical_reference_hash: Option<String>,
    pub canonical_hash_type: Option<String>,
    pub deployed_at: Option<i64>,
    pub first_deployed_block: Option<i64>,
    pub first_deployed_tx_index: Option<i32>,
    pub live_cells_count: i64,
    pub cells_count: i64,
    pub owned_capacity_sum: String,
    pub owned_knowledge_sum: String,
    pub code_cells_live_count: i64,
    pub code_cells_total: i64,
    pub deployments: Vec<ScriptVersionDeploymentResponse>,
    pub references: Vec<ScriptObservedReferenceResponse>,
    /// The registered Type IDs of other families that deployed this binary
    /// (protocol drift round, lane X), in chain order: the binary is this
    /// family's version, and each of those references is counted and named in
    /// its own family, whatever it runs. Empty for a binary no other family's
    /// registered Type ID deployed.
    #[serde(default)]
    pub deployed_under_other_families: Vec<ScriptDeploymentUnderOtherFamilyResponse>,
}

/// The family of a binary an answer states a `registered` flag of, where it
/// is another family's than the reference's (protocol drift round, lane U,
/// sixth dispatch; `utils::other_family`, lane X's rule): with it, an answer
/// whose `registered` is `false` tells another family's binary from one the
/// registry lists nowhere (`otherFamily: null`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OtherFamilyResponse {
    /// The binary's family (the registry's, or the first registered Type
    /// ID's to deploy it).
    pub family_id: String,
    /// The family's name (its row's). Never null as built: a family with no
    /// row is the store contradicting itself (a 500).
    pub family_name: Option<String>,
}

/// One deployment of a family's version under another family's registered
/// Type ID (lane X, `utils::deployments_across_families`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScriptDeploymentUnderOtherFamilyResponse {
    pub type_script_hash: String,
    /// The Type ID's family (its registration's).
    pub family_id: String,
    pub family_name: String,
    /// The block whose code cell under the Type ID held the binary.
    pub block_number: i64,
}

/// A binary one of a family's registered Type IDs deployed that is another
/// family's version, or of none (lane X, `utils::deployments_across_families`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScriptBinaryOfOtherFamilyResponse {
    pub version_hash: String,
    /// The binary's family (the registry's, or the first registered Type
    /// ID's to deploy it).
    pub family_id: Option<String>,
    pub family_name: Option<String>,
    pub type_script_hash: String,
    /// The block whose code cell under the Type ID held the binary.
    pub block_number: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptFamilyDetailResponse {
    pub family_id: String,
    pub name: String,
    pub description: Option<String>,
    /// The family's category as the store holds it: the label label import
    /// wrote, from the bundled registry with the operator's overlay over it
    /// (the bundled registry labels its token families `udt`: sUDT, xUDT and
    /// the xUDT-compatible deployments it lists; others `lock`, `dao`, …).
    /// `None` for a family that has none. Always sent, `null` included.
    pub category: Option<String>,
    pub script_kind: Option<String>,
    pub website: Option<String>,
    pub live_cells_count: i64,
    pub cells_count: i64,
    pub owned_capacity_sum: String,
    pub owned_knowledge_sum: String,
    pub versions_count: i64,
    pub versions: Vec<ScriptVersionDetailResponse>,
    /// Includes retired registered references that have no current version.
    pub references: Vec<ScriptObservedReferenceResponse>,
    pub code_classes: Vec<ScriptCodeClassTotalResponse>,
    pub history: Vec<ScriptHistoryMarkerResponse>,
    /// The binaries the family's registered Type IDs deployed that are other
    /// families' versions (protocol drift round, lane X), in chain order per
    /// binary: `versions` lists the family's own binaries only, and these are
    /// what its Type IDs ran besides. Empty for most families.
    #[serde(default)]
    pub binaries_of_other_families: Vec<ScriptBinaryOfOtherFamilyResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptHistoryMarkerResponse {
    pub reference_hash: String,
    pub hash_type: String,
    pub version_hash: Option<String>,
    pub event: String,
    pub block_number: i64,
    pub tx_index: Option<i32>,
    pub timestamp: i64,
    /// Monotonic indexed calendar clock used by the capacity chart.
    pub chain_time_ms: i64,
    pub indexed_day: String,
    pub code_cell_tx_hash: String,
    pub code_cell_output_index: i32,
    pub event_tx_hash: String,
    pub custody: ScriptCustodyResponse,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartDataPoint {
    pub date: String,
    pub value: String,
    pub value2: Option<String>,
}

/// A chart response's series and labels. Serialized with each series' peak
/// (`peak` for `value`, `peak2` for a second numeric series `value2`),
/// derived from `data` by [`series_peak`] — never stored, so it cannot drift
/// from the points it summarizes (CH-21).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartResponse {
    pub data: Vec<ChartDataPoint>,
    pub title: String,
    pub y_axis_label: String,
    pub y2_axis_label: Option<String>,
}

/// `y2AxisLabel` of a chart whose `value2` is a timeline marker
/// (`past | current | future`), not a numeric series.
pub const NOMINAL_APC_TIMELINE_LABEL: &str = "nominal-apc-timeline";

impl Serialize for ChartResponse {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::{Error, SerializeStruct};
        let context = |series: &str, e: String| {
            S::Error::custom(format!("chart {:?} {series} peak: {e}", self.title))
        };
        let peak = series_peak(
            self.data
                .iter()
                .map(|point| (point.date.as_str(), point.value.as_str())),
        )
        .map_err(|e| context("value", e))?;
        let peak2 = match self.y2_axis_label.as_deref() {
            Some(label) if label != NOMINAL_APC_TIMELINE_LABEL => series_peak(
                self.data
                    .iter()
                    .filter_map(|point| Some((point.date.as_str(), point.value2.as_deref()?))),
            )
            .map_err(|e| context("value2", e))?,
            _ => None,
        };
        let mut state = serializer.serialize_struct("ChartResponse", 6)?;
        state.serialize_field("data", &self.data)?;
        state.serialize_field("title", &self.title)?;
        state.serialize_field("yAxisLabel", &self.y_axis_label)?;
        state.serialize_field("y2AxisLabel", &self.y2_axis_label)?;
        state.serialize_field("peak", &peak)?;
        state.serialize_field("peak2", &peak2)?;
        state.end()
    }
}

/// The highest point of one chart series: its x label and its exact value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartPeak {
    pub date: String,
    pub value: String,
}

/// The one peak computation of every chart series: the FIRST point holding
/// the greatest value, compared as exact decimals (no float rounding). `None`
/// for an empty series; a value that is not a plain decimal is an error.
pub fn series_peak<'a>(
    points: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<Option<ChartPeak>, String> {
    let mut best: Option<(&str, &str)> = None;
    for (date, value) in points {
        let greater = match best {
            None => {
                cmp_decimal(value, value)?;
                true
            }
            Some((_, current)) => cmp_decimal(value, current)? == std::cmp::Ordering::Greater,
        };
        if greater {
            best = Some((date, value));
        }
    }
    Ok(best.map(|(date, value)| ChartPeak {
        date: date.to_string(),
        value: value.to_string(),
    }))
}

/// Compare two plain decimal strings (`-?digits(.digits)?`) exactly.
fn cmp_decimal(a: &str, b: &str) -> Result<std::cmp::Ordering, String> {
    use std::cmp::Ordering;
    fn parts(raw: &str) -> Result<(bool, &str, &str), String> {
        let (negative, unsigned) = match raw.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, raw),
        };
        let (int, frac) = unsigned.split_once('.').unwrap_or((unsigned, ""));
        let valid = !int.is_empty()
            && int.bytes().all(|b| b.is_ascii_digit())
            && frac.bytes().all(|b| b.is_ascii_digit())
            && (frac.is_empty() == !unsigned.contains('.'));
        if !valid {
            return Err(format!("{raw:?} is not a plain decimal"));
        }
        let int = int.trim_start_matches('0');
        let frac = frac.trim_end_matches('0');
        let zero = int.is_empty() && frac.is_empty();
        Ok((negative && !zero, int, frac))
    }
    let magnitude = |(_, ai, af): (bool, &str, &str), (_, bi, bf): (bool, &str, &str)| {
        ai.len()
            .cmp(&bi.len())
            .then_with(|| ai.cmp(bi))
            .then_with(|| af.cmp(bf))
    };
    let (a, b) = (parts(a)?, parts(b)?);
    Ok(match (a.0, b.0) {
        (false, true) => Ordering::Greater,
        (true, false) => Ordering::Less,
        (false, false) => magnitude(a, b),
        (true, true) => magnitude(b, a),
    })
}

pub fn chart_response_has_data(response: &ChartResponse) -> bool {
    !response.data.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranking_live_items_sums_every_holder_and_refuses_a_holder_of_nothing() {
        let ranking = vec![(vec![1u8], 2881), (vec![2u8], 597), (vec![3u8], 1)];
        assert_eq!(ranking_live_items(&ranking, "cluster 0x01").unwrap(), 3479);
        assert_eq!(ranking_live_items(&[], "cluster 0x01").unwrap(), 0);
        let (_, err) = ranking_live_items(&[(vec![0xab], 0)], "cluster 0x01").unwrap_err();
        assert!(
            err.0
                .message
                .contains("cluster 0x01: holder 0xab holds 0 live items"),
            "{}",
            err.0.message
        );
        let (_, err) = ranking_live_items(&[(vec![0xab], -3)], "cluster 0x01").unwrap_err();
        assert!(
            err.0.message.contains("holds -3 live items"),
            "{}",
            err.0.message
        );
        let (_, err) = ranking_live_items(
            &[(vec![1], i64::MAX), (vec![2], i64::MAX), (vec![3], 2)],
            "c",
        )
        .unwrap_err();
        assert!(err.0.message.contains("overflow"), "{}", err.0.message);
    }

    #[test]
    fn series_peak_is_the_first_greatest_exact_decimal() {
        let peak = |points: &[(&'static str, &'static str)]| {
            series_peak(points.iter().copied()).map(|p| p.map(|p| (p.date, p.value)))
        };
        assert_eq!(peak(&[]), Ok(None));
        // Beyond f64 precision: 9007199254740993 > 9007199254740992.
        assert_eq!(
            peak(&[
                ("a", "9007199254740992"),
                ("b", "9007199254740993"),
                ("c", "2")
            ]),
            Ok(Some(("b".into(), "9007199254740993".into())))
        );
        assert_eq!(
            peak(&[("a", "2.50"), ("b", "2.5"), ("c", "2.4999")]),
            Ok(Some(("a".into(), "2.50".into()))),
            "ties keep the first point"
        );
        assert_eq!(
            peak(&[("a", "-3"), ("b", "-0.5"), ("c", "-1")]),
            Ok(Some(("b".into(), "-0.5".into())))
        );
        assert_eq!(
            peak(&[("a", "0.0"), ("b", "-0")]),
            Ok(Some(("a".into(), "0.0".into())))
        );
        for malformed in ["", "1e9", "NaN", "1.", ".5", "1,000"] {
            assert!(peak(&[("a", malformed)]).is_err(), "{malformed:?}");
        }
    }

    #[test]
    fn test_cursor_paginated_response_with_total() {
        let resp = CursorPaginatedResponse::new(vec![1, 2, 3], 100, 10, Some("5:0".to_string()));
        assert_eq!(resp.total, Some(100));
        assert!(resp.has_more);
        assert_eq!(resp.limit, 10);
        assert_eq!(resp.data, vec![1, 2, 3]);
        assert_eq!(resp.next_cursor, Some("5:0".to_string()));
    }

    #[test]
    fn test_cursor_paginated_response_without_total() {
        let resp =
            CursorPaginatedResponse::without_total(vec![1, 2, 3], 10, Some("5:0".to_string()));
        assert_eq!(resp.total, None);
        assert!(resp.has_more);
    }

    #[test]
    fn test_cursor_paginated_response_without_total_no_more() {
        let resp = CursorPaginatedResponse::<i32>::without_total(vec![1, 2], 10, None);
        assert_eq!(resp.total, None);
        assert!(!resp.has_more);
        assert_eq!(resp.next_cursor, None);
    }

    #[test]
    fn test_without_total_serialization_omits_total() {
        let resp = CursorPaginatedResponse::without_total(vec!["a"], 10, None);
        let json = serde_json::to_value(&resp).unwrap();
        assert!(
            json.get("total").is_none(),
            "total should be omitted from JSON when None"
        );
        assert_eq!(json["hasMore"], false);
        assert_eq!(json["limit"], 10);
    }

    #[test]
    fn test_with_total_serialization_includes_total() {
        let resp = CursorPaginatedResponse::new(vec!["a"], 42, 10, None);
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["total"], 42);
    }

    /// `encode_cursor` writes the shape that `utils::params::parse_block_tx_cursor`
    /// reads. Rejection cases live with that parser; what matters here is that
    /// the two halves still agree.
    #[test]
    fn test_encode_cursor_roundtrips_through_the_shared_parser() {
        let cursor = encode_cursor(12345, 7);
        let (block, idx) = crate::utils::parse_block_tx_cursor(&cursor, "cursor").unwrap();
        assert_eq!(block, 12345);
        assert_eq!(idx, 7);
    }

    #[test]
    fn test_encode_decode_cursor_single_roundtrip() {
        let cursor = encode_cursor_single(99999);
        let id = decode_cursor_single(&cursor).unwrap();
        assert_eq!(id, 99999);
    }

    #[test]
    fn test_decode_cursor_single_invalid() {
        assert_eq!(decode_cursor_single("not_a_number"), None);
    }

    #[test]
    fn test_api_error_serialization() {
        let err = ApiError::new("test_error", "something went wrong");
        let json = serde_json::to_value(&err).unwrap();
        assert_eq!(json["error"], "test_error");
        assert_eq!(json["message"], "something went wrong");
    }

    #[test]
    fn test_default_limit() {
        assert_eq!(default_limit(), 50);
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
    fn test_script_response_serialization() {
        let script = ScriptResponse {
            code_hash: "0xabc".to_string(),
            hash_type: "type".to_string(),
            args: "0x1234".to_string(),
        };
        let json = serde_json::to_value(&script).unwrap();
        assert_eq!(json["codeHash"], "0xabc");
        assert_eq!(json["hashType"], "type");
        assert_eq!(json["args"], "0x1234");
    }
}
