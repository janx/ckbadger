use axum::{
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use ckbadger_indexer::media_store::MediaBlobStore;
use ckbadger_indexer::parser::{build_dob1_svg, extract_dob1_pattern};

use super::assets::{
    build_nft_item_activities_response, decode_activity_cursor, derived_collection_activity_count,
    list_canonical_nft_collection_activities_page, normalize_activity_action_filter,
    MnftItemActivitiesParams, MnftItemActivityResponse, NftLifecycleStandard,
};
use super::statistics::StackedAreaChartResponse;
use crate::response::{
    default_limit, ok, ApiError, ApiResult, ApiRouteError, CursorPaginatedResponse,
};
use crate::utils::params::parse_optional_block_id_cursor;
use crate::utils::{
    accumulate_owned_capacity, apply_owned_capacity_delta, date_keys_inclusive,
    parse_block_tx_cursor, parse_chart_date_range, parse_hash32,
};
use crate::warmup::{CachedAssetEntry, SporeCache};
use crate::AppState;
use ckbadger_store::types::SOLE_SPORES_SENTINEL_COLLECTION;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/spore/clusters", get(list_clusters))
        .route("/spore/clusters/{cluster_id}", get(get_cluster))
        .route(
            "/spore/clusters/{cluster_id}/charts/capacity-history",
            get(get_cluster_capacity_chart),
        )
        .route(
            "/spore/clusters/{cluster_id}/holders",
            get(get_cluster_holders),
        )
        .route(
            "/spore/clusters/{cluster_id}/activities",
            get(get_cluster_activities),
        )
        .route(
            "/spore/clusters/{cluster_id}/spores",
            get(get_spores_by_cluster),
        )
        .route("/spore/objects", get(list_spores))
        .route("/spore/objects/{spore_id}", get(get_spore))
        .route(
            "/spore/objects/{spore_id}/activities",
            get(list_spore_item_activities),
        )
        .route("/spore/objects/{spore_id}/decode", get(decode_spore))
        .route("/spore/objects/{spore_id}/media/{hash}", get(serve_media))
        .route("/spore/objects/{spore_id}/render", get(render_spore_svg))
        .route(
            "/spore/objects/{spore_id}/charts/capacity-history",
            get(get_spore_capacity_chart),
        )
        .route("/spore/owner/{lock_hash}", get(get_spores_by_owner))
}

#[derive(Debug, Deserialize)]
pub struct ListParams {
    #[serde(default = "default_limit")]
    limit: i64,
    /// Composite `"{created_at_block}:{0x-id}"` cursor
    /// (see [`parse_optional_block_id_cursor`]).
    cursor: Option<String>,
}

/// Decoded position cursor for the spore/cluster lists, which page over
/// `(created_at_block DESC, id ASC)`.
pub(super) type BlockIdCursor = (i64, Vec<u8>);

/// One row of the spore cache: `(spore_id, entry)`.
pub(super) type SporeCacheRow = (Vec<u8>, ckbadger_store::ObjectEntry);

/// Whether the row at `(block, id)` comes strictly after `cursor` in
/// `(created_at_block DESC, id ASC)` order — i.e. belongs to the next page.
///
/// Same-block rows with a greater id are kept: this is exactly what the old
/// numeric block cursor's strict `created_at_block < cursor` comparison lost,
/// making blocks with more spores than the page limit impossible to list.
fn is_after_block_id_cursor(block: i64, id: &[u8], cursor: &BlockIdCursor) -> bool {
    block < cursor.0 || (block == cursor.0 && id > cursor.1.as_slice())
}

/// Encode the `nextCursor` naming a row of a `(created_at_block DESC, id ASC)`
/// list; round-trips through [`parse_optional_block_id_cursor`].
fn encode_block_id_cursor(block: i64, id: &[u8]) -> String {
    format!("{}:0x{}", block, hex::encode(id))
}

#[derive(Debug, Deserialize)]
pub struct ChartRangeParams {
    from: Option<String>,
    to: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ClusterHoldersParams {
    #[serde(default = "default_limit")]
    limit: i64,
    cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ClusterActivitiesParams {
    #[serde(default = "default_limit")]
    limit: i64,
    cursor: Option<String>,
    action: Option<String>,
}

fn decode_cluster_holders_cursor(
    raw: &str,
) -> Result<(i64, Vec<u8>), (axum::http::StatusCode, axum::Json<ApiError>)> {
    let mut parts = raw.split(':');
    let count = parts
        .next()
        .ok_or_else(|| ApiError::bad_request("Invalid cluster holders cursor"))?
        .parse::<i64>()
        .map_err(|_| ApiError::bad_request("Invalid cluster holders cursor"))?;
    let lock_hash_hex = parts
        .next()
        .ok_or_else(|| ApiError::bad_request("Invalid cluster holders cursor"))?;
    if parts.next().is_some() {
        return Err(ApiError::bad_request("Invalid cluster holders cursor"));
    }
    let lock_hash = hex::decode(lock_hash_hex.strip_prefix("0x").unwrap_or(lock_hash_hex))
        .map_err(|_| ApiError::bad_request("Invalid cluster holders cursor"))?;
    if lock_hash.len() != 32 {
        return Err(ApiError::bad_request("Invalid cluster holders cursor"));
    }
    Ok((count, lock_hash))
}

fn decode_cluster_activity_cursor(
    raw: &str,
) -> Result<(i64, i32), (axum::http::StatusCode, axum::Json<ApiError>)> {
    parse_block_tx_cursor(raw, "cluster activities cursor")
}

fn normalize_cluster_activity_action_filter(
    raw: Option<&str>,
) -> Result<Option<String>, (axum::http::StatusCode, axum::Json<ApiError>)> {
    let Some(raw_value) = raw else {
        return Ok(None);
    };
    let normalized = raw_value.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Ok(None);
    }
    match normalized.as_str() {
        "mint" | "transfer" | "burn" => Ok(Some(normalized)),
        _ => Err(ApiError::bad_request(
            "Invalid cluster activity action filter. Expected one of: mint, transfer, burn",
        )),
    }
}

/// Parse a cluster_id URL parameter. Accepts "sole-spores" alias
/// or a 32-byte hex string.
pub(super) fn parse_cluster_id_param(
    raw: &str,
) -> Result<Vec<u8>, (axum::http::StatusCode, axum::Json<ApiError>)> {
    if raw.eq_ignore_ascii_case("sole-spores") {
        return Ok(SOLE_SPORES_SENTINEL_COLLECTION.to_vec());
    }
    parse_hash32(raw, "cluster ID (expected 32-byte hex or 'sole-spores')")
}

fn is_sole_spores_sentinel(id: &[u8]) -> bool {
    id == SOLE_SPORES_SENTINEL_COLLECTION
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterCompositionResponse {
    pub tier: String,
    pub onchain_count: i64,
    pub pure_ckb_count: i64,
    pub decentralized_mixture_count: i64,
    pub centralized_mixture_count: i64,
    pub unknown_count: i64,
    /// None when the cluster has no live spores, so the ratio has no denominator.
    pub onchain_ratio: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterResponse {
    pub cluster_id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub owner_lock_hash: Option<String>,
    pub owner_address: Option<String>,
    pub spores_count: i32,
    pub total_count: i64,
    pub holders_count: i64,
    /// The cluster's derived activity row count; `null` while it is being
    /// derived.
    pub activities_count: Option<i64>,
    /// None when spores reference an ID with no minted cluster cell.
    pub created_at_block: Option<i64>,
    /// The header timestamp of `created_at_block`, in ms as a decimal string
    /// (a cell version's `timestamp` form; polish lane L, 6.3: a reader asks
    /// "when"); null exactly when `created_at_block` is. Not a cell's
    /// `created_timestamp`, which is RFC 3339.
    pub created_block_timestamp: Option<String>,
    pub owned_capacity: Option<String>,
    pub owned_knowledge: Option<String>,
    pub composition: ClusterCompositionResponse,
    /// The cluster's own unread mark: a transaction made its cell one the
    /// read refuses, and the fields above are the last state it read
    /// (`utils::unread`; the detail's carries the transaction and the
    /// cells, a list row's the block and position). `null` otherwise.
    pub unread: Option<crate::utils::unread::UnreadMarkResponse>,
    /// The cluster's Spores at their last readable state (its aggregate's
    /// `unread_count`): counted in `spores_count` as the read left them.
    pub unread_count: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SporeMediaSourceResponse {
    pub uri: String,
    pub scheme: String,
    pub source_location: String,
    pub dependency_tier: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SporeMediaProfileResponse {
    pub tier: String,
    pub sources: Vec<SporeMediaSourceResponse>,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SporeResponse {
    pub spore_id: String,
    pub created_at_tx: String,
    pub tx_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_index: Option<i32>,
    pub cluster_id: Option<String>,
    pub content_type: String,
    pub content_size: i32,
    pub owner_lock_hash: Option<String>,
    pub owner_address: Option<String>,
    pub is_live: bool,
    pub created_at_block: i64,
    pub media_profile: Option<SporeMediaProfileResponse>,
    /// The Spore's unread mark: a transaction made its cell one the read
    /// refuses, and the fields above are the last state it read
    /// (`utils::unread`; the detail's carries the transaction and the cells,
    /// a list row's the block and position). `null` otherwise.
    pub unread: Option<crate::utils::unread::UnreadMarkResponse>,
}

/// `/spore/objects/{id}`: a spore plus the exact capacity its cell owns,
/// always computed (lists carry [`SporeResponse`] alone).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SporeDetailResponse {
    #[serde(flatten)]
    pub spore: SporeResponse,
    /// Shannons the spore's cell holds; `"0"` once melted.
    pub owned_capacity: String,
    /// The occupied part of `owned_capacity` (common knowledge), in shannons.
    pub owned_knowledge: String,
    /// Script hash of the spore cell's own type script (code hash, hash type,
    /// args = spore id) — the live cell's, or a melted spore's last cell's.
    pub type_script_hash: String,
}

/// The type script hash of a spore's cell, from the cell's stored script.
/// Deployments differ, so it is never rebuilt from a known code hash.
fn spore_cell_type_script_hash(
    spore_id: &[u8],
    version: &super::asset_history::CanonicalCellVersion,
) -> Result<String, ApiRouteError> {
    let context = || {
        format!(
            "spore 0x{} cell {}:{}",
            hex::encode(spore_id),
            version.response.tx_hash,
            version.response.output_index
        )
    };
    let cell = &version.cell;
    let (Some(args), Some(hash)) = (&cell.type_args, &cell.type_script_hash()) else {
        return Err(ApiError::internal(format!(
            "{} has no type script",
            context()
        )));
    };
    if args.as_slice() != spore_id {
        return Err(ApiError::internal(format!(
            "{} type args 0x{} differ from the spore id",
            context(),
            hex::encode(args)
        )));
    }
    Ok(format!("0x{}", hex::encode(hash)))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterHolderResponse {
    pub lock_script_hash: String,
    /// The holder lock's address (every lock has one); `None` only when its
    /// script is not indexed.
    pub address: Option<String>,
    /// The holder lock's code hash; `None` when its script is not indexed.
    pub lock_code_hash: Option<String>,
    /// The lock's hash type beside its code hash: the pair names the lock
    /// (lane rd/api-lock-names); `None` when its script is not indexed.
    pub lock_hash_type: Option<String>,
    /// The name of the code the lock's pair (`lock_code_hash`,
    /// `lock_hash_type`) runs (OB-C7; `utils::ScriptNamer`); `None` when it
    /// runs no registered family's code.
    pub lock_kind: Option<String>,
    /// The lock's hash type where its named pair is not the registry's
    /// reference for its code, written beside the name; `None` otherwise.
    pub lock_kind_by: Option<String>,
    pub item_count: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterActivityResponse {
    pub tx_hash: String,
    pub block_number: i64,
    pub tx_index: i32,
    pub timestamp: String,
    pub actions: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DobTraitResponse {
    pub name: String,
    pub value: String,
}

/// One output of one decoder step, as the worker stored it: its bytes are a blob
/// named by their sha256, served at `url` (`/media/{hash}`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodedMediaResponse {
    pub media_type: String,
    pub size: u64,
    pub hash: String,
    pub step: u32,
    pub url: String,
}

/// The picture `/render` draws on request from the decoded traits (an SVG a trait
/// holds, or the cluster's DOB/1 pattern filled with them). No byte of it is
/// stored, so it has no size and no hash: only what it is and where it is drawn.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodedRenderResponse {
    pub media_type: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SporeDobDecodeResponse {
    pub status: String,
    pub spore_id: String,
    pub content_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dna_hex: Option<String>,
    pub traits: Vec<DobTraitResponse>,
    /// The decoder's stored outputs, one per step.
    pub media: Vec<DecodedMediaResponse>,
    /// `null` unless no stored output is an image and the traits or the cluster's
    /// pattern give an SVG to draw.
    pub render: Option<DecodedRenderResponse>,
    pub issues: Vec<String>,
}

/// Convert an ObjectEntry from the store into a SporeResponse.
pub(super) fn spore_to_response(
    spore_id: &[u8],
    entry: &ckbadger_store::ObjectEntry,
) -> Result<SporeResponse, ApiRouteError> {
    if entry.is_live && entry.owner_lock_hash.is_none() {
        return Err(ApiError::internal(format!(
            "live spore 0x{} has no owner lock hash at creation block {}",
            hex::encode(spore_id),
            entry.created_at_block
        )));
    }
    let (content_type, content_size, media_profile) = match &entry.extra {
        ckbadger_store::ObjectExtra::Spore {
            content_type,
            content_length,
            media_profile,
        } => (
            content_type.clone(),
            *content_length as i32,
            Some(SporeMediaProfileResponse {
                tier: media_profile.tier.as_str().to_string(),
                sources: media_profile
                    .sources
                    .iter()
                    .map(|source| SporeMediaSourceResponse {
                        uri: source.uri.clone(),
                        scheme: source.scheme.clone(),
                        source_location: source.source_location.clone(),
                        dependency_tier: source.dependency_tier.as_str().to_string(),
                    })
                    .collect(),
                issues: media_profile.issues.clone(),
            }),
        ),
        other => {
            return Err(ApiError::internal(format!(
                "spore 0x{} has non-Spore object extra: {other:?}",
                hex::encode(spore_id)
            )))
        }
    };
    Ok(SporeResponse {
        spore_id: format!("0x{}", hex::encode(spore_id)),
        created_at_tx: format!("0x{}", hex::encode(&entry.created_at_tx)),
        tx_hash: format!("0x{}", hex::encode(&entry.created_at_tx)),
        output_index: None, // ObjectEntry does not store output_index; needs schema addition
        cluster_id: entry
            .collection_id
            .as_ref()
            .filter(|c| !is_sole_spores_sentinel(c))
            .map(|c| format!("0x{}", hex::encode(c))),
        content_type,
        content_size,
        owner_lock_hash: entry
            .owner_lock_hash
            .as_ref()
            .map(|h| format!("0x{}", hex::encode(h))),
        owner_address: None,
        is_live: entry.is_live,
        created_at_block: entry.created_at_block,
        media_profile,
        unread: crate::utils::unread::row_mark(entry.unread.as_ref()),
    })
}

fn format_yyyymmdd_for_chart(date: u32) -> String {
    let s = format!("{date:08}");
    format!("{}-{}-{}", &s[0..4], &s[4..6], &s[6..8])
}

fn build_capacity_history_chart_with_initial(
    deltas: Vec<(u32, i128, i128)>,
    title: String,
    initial_capacity: i128,
    initial_used: i128,
    from_date: Option<u32>,
    to_date: Option<u32>,
) -> anyhow::Result<StackedAreaChartResponse> {
    if initial_capacity < 0 {
        anyhow::bail!(
            "invalid initial capacity for spore chart: {}",
            initial_capacity
        );
    }
    if initial_used < 0 {
        anyhow::bail!(
            "invalid initial common knowledge size for spore chart: {}",
            initial_used
        );
    }
    if initial_used > initial_capacity {
        anyhow::bail!(
            "invalid initial common knowledge size/capacity for spore chart: used={}, capacity={}",
            initial_used,
            initial_capacity
        );
    }
    let mut daily_deltas: BTreeMap<u32, (i128, i128)> = BTreeMap::new();
    for (date, capacity_delta, used_delta) in deltas {
        let entry = daily_deltas.entry(date).or_insert((0, 0));
        entry.0 = entry.0.checked_add(capacity_delta).ok_or_else(|| {
            anyhow::anyhow!(
                "capacity delta overflow while building spore capacity history chart: date={}",
                date
            )
        })?;
        entry.1 = entry.1.checked_add(used_delta).ok_or_else(|| {
            anyhow::anyhow!(
                "used delta overflow while building spore capacity history chart: date={}",
                date
            )
        })?;
    }

    let chart_bounds = match (from_date, to_date) {
        (Some(from), Some(to)) => Some((from, to)),
        (Some(from), None) => daily_deltas
            .keys()
            .next_back()
            .copied()
            .map(|last| (from, last)),
        (None, Some(to)) => daily_deltas.keys().next().copied().map(|first| (first, to)),
        (None, None) => {
            let first = daily_deltas.keys().next().copied();
            let last = daily_deltas.keys().next_back().copied();
            first.zip(last)
        }
    };
    let dates = if let Some((start, end)) = chart_bounds {
        date_keys_inclusive(start, end).map_err(|e| anyhow::anyhow!(e))?
    } else {
        Vec::new()
    };

    let mut running_capacity = initial_capacity;
    let mut running_used = initial_used;
    let mut data = Vec::with_capacity(dates.len());

    for date in dates {
        let (capacity_delta, used_delta) = daily_deltas.get(&date).copied().unwrap_or((0, 0));
        (running_capacity, running_used) = apply_owned_capacity_delta(
            running_capacity,
            running_used,
            capacity_delta,
            used_delta,
            &format!("building spore capacity history chart at date {}", date),
        )?;
        data.push(
            super::asset_calendar::held_point(
                format_yyyymmdd_for_chart(date),
                running_capacity,
                running_used,
                "spore capacity history",
            )
            .map_err(|e| anyhow::anyhow!(e))?,
        );
    }

    Ok(StackedAreaChartResponse {
        data,
        series: super::asset_calendar::held_series(),
        title,
        bands: None,
    })
}

/// The exact capacity (and its occupied part) a spore's cell owns: the running
/// sum of its daily deltas through `accumulate_owned_capacity`, the per-step
/// rule its capacity-history chart applies too.
///
/// A live spore's deltas sum to its live cell's capacity, which is positive. A
/// melted spore's sum to zero; one created and melted within one UTC+8 day has
/// no rows at all, because zero-net day rows are not stored, and that is
/// exactly 0 as well. Any other combination is corruption, reported with the
/// spore.
fn spore_owned_capacity(
    spore_id: &[u8],
    is_live: bool,
    mut deltas: Vec<(u32, ckbadger_store::SporeDailyDelta)>,
) -> Result<(i128, i128), ApiRouteError> {
    let spore = format!("0x{}", hex::encode(spore_id));
    deltas.sort_by_key(|(date, _)| *date);
    let rows = deltas.len();
    let (capacity, knowledge) = accumulate_owned_capacity(
        deltas
            .into_iter()
            .map(|(_, delta)| (delta.owned_capacity_delta, delta.owned_knowledge_delta)),
    )
    .map_err(|e| ApiError::internal(format!("spore {spore} capacity history: {e}")))?;
    match (is_live, capacity, knowledge) {
        (true, capacity, _) if capacity > 0 => Ok((capacity, knowledge)),
        (false, 0, 0) => Ok((0, 0)),
        _ => Err(ApiError::internal(format!(
            "spore {spore} (live={is_live}) has {rows} capacity history rows summing to \
             capacity={capacity}, knowledge={knowledge}: a live spore owns a positive \
             capacity, a melted one none"
        ))),
    }
}

fn format_ratio_4(numerator: i64, denominator: i64) -> Result<Option<String>, ApiRouteError> {
    if denominator == 0 && numerator == 0 {
        return Ok(None);
    }
    if denominator <= 0 || numerator < 0 || numerator > denominator {
        return Err(ApiError::internal(format!(
            "invalid cluster composition ratio: numerator={numerator}, denominator={denominator}"
        )));
    }
    let scaled = (numerator as i128) * 10_000 / denominator as i128;
    let whole = scaled / 10_000;
    let frac = (scaled % 10_000).abs();
    Ok(Some(format!("{whole}.{frac:04}")))
}

fn resolve_composition_tier(
    btc_ckb: i64,
    pure_ckb: i64,
    decentralized_mixture: i64,
    centralized_mixture: i64,
    unknown: i64,
) -> String {
    if centralized_mixture > 0 {
        return "centralized_mixture".to_string();
    }
    if decentralized_mixture > 0 {
        return "decentralized_mixture".to_string();
    }
    let total_onchain = btc_ckb + pure_ckb;
    if total_onchain > 0 && unknown == 0 {
        if btc_ckb > 0 {
            return "btc_ckb".to_string();
        }
        return "pure_ckb".to_string();
    }
    "unknown".to_string()
}

fn cluster_composition_from_aggregate(
    aggregate: &ckbadger_store::types::ClusterAggregate,
    spores_count: i64,
) -> Result<ClusterCompositionResponse, ApiRouteError> {
    if spores_count < 0 {
        return Err(ApiError::internal(format!(
            "negative live spore count in cluster composition: {spores_count}"
        )));
    }
    let btc_ckb_count = aggregate.btc_ckb_count;
    let pure_ckb_count = aggregate.pure_ckb_count;
    let decentralized_mixture_count = aggregate.decentralized_mixture_count;
    let centralized_mixture_count = aggregate.centralized_mixture_count;
    let unknown_count = aggregate.unknown_count;
    let total_onchain = btc_ckb_count.checked_add(pure_ckb_count).ok_or_else(|| {
        ApiError::internal(format!(
            "cluster composition count overflow: btc_ckb={btc_ckb_count}, pure_ckb={pure_ckb_count}"
        ))
    })?;
    Ok(ClusterCompositionResponse {
        tier: resolve_composition_tier(
            btc_ckb_count,
            pure_ckb_count,
            decentralized_mixture_count,
            centralized_mixture_count,
            unknown_count,
        ),
        onchain_count: total_onchain,
        pure_ckb_count,
        decentralized_mixture_count,
        centralized_mixture_count,
        unknown_count,
        onchain_ratio: format_ratio_4(total_onchain, spores_count)?,
    })
}

/// List clusters — use cached object assets (filtered to Spore) when available.
async fn list_clusters(
    State(state): State<Arc<AppState>>,
    Query(params): Query<ListParams>,
) -> ApiResult<CursorPaginatedResponse<ClusterResponse>> {
    let limit = params.limit.clamp(1, 100) as usize;
    let cursor = parse_optional_block_id_cursor(params.cursor.as_deref(), "cluster list cursor")?;

    // Try cached object assets first (Spore entries carry cluster grouping)
    if let Some(cached_objects) = state.load_object_cache() {
        return serve_clusters_from_cache(cached_objects, cursor, limit, &state);
    }

    Err(state.asset_cache_unavailable("cluster cache unavailable; warmup in progress"))
}

fn serve_clusters_from_cache(
    cached: Vec<CachedAssetEntry>,
    cursor: Option<BlockIdCursor>,
    limit: usize,
    state: &Arc<AppState>,
) -> ApiResult<CursorPaginatedResponse<ClusterResponse>> {
    let cluster_ids = unique_cluster_ids_from_cached_entries(&cached);

    let spore_entries = state
        .store
        .get_spores_batch(&cluster_ids)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let mut spore_map: HashMap<Vec<u8>, ckbadger_store::ObjectEntry> =
        HashMap::with_capacity(spore_entries.len());
    for (cluster_id, entry_opt) in spore_entries {
        if let Some(entry) = entry_opt {
            spore_map.insert(cluster_id, entry);
        }
    }

    let cluster_aggregates = state
        .store
        .get_cluster_aggregates_batch(&cluster_ids)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let mut cluster_agg_map: HashMap<Vec<u8>, ckbadger_store::ClusterAggregate> =
        HashMap::with_capacity(cluster_aggregates.len());
    for (cluster_id, aggregate_opt) in cluster_aggregates {
        if let Some(aggregate) = aggregate_opt {
            cluster_agg_map.insert(cluster_id, aggregate);
        }
    }

    // An absent aggregate means a cluster has never held a spore. Validate
    // that against the domain membership index; a missing row for
    // a minted spore is a writer invariant failure, not an empty cluster.
    for cluster_id in &cluster_ids {
        if !cluster_agg_map.contains_key(cluster_id) {
            let ever_minted = state
                .store
                .count_spores_in_cluster(cluster_id)
                .map_err(|e| {
                    ApiError::internal(format!(
                        "failed to check cluster membership 0x{}: {e}",
                        hex::encode(cluster_id)
                    ))
                })?;
            if ever_minted > 0 {
                return Err(ApiError::internal(format!(
                    "missing aggregate for cluster 0x{} with {ever_minted} indexed spores",
                    hex::encode(cluster_id)
                )));
            }
        }
    }

    let clusters =
        build_cluster_responses_from_cached_entries(cached, &spore_map, &cluster_agg_map)?;

    // clusters follow (created_at_block DESC, id ASC); resume strictly after
    // the cursor row so same-block groups larger than the limit stay listable.
    // An inferred cluster has no creation block; cursor position 0 is an
    // explicit pagination sentinel, while its JSON field remains null.
    let start = match &cursor {
        None => 0,
        Some(cur) => clusters
            .iter()
            .position(|(id, c)| is_after_block_id_cursor(c.created_at_block.unwrap_or(0), id, cur))
            .unwrap_or(clusters.len()),
    };

    let remaining = &clusters[start..];
    let has_more = remaining.len() > limit;
    let page = &remaining[..remaining.len().min(limit)];

    let next_cursor = if has_more {
        page.last()
            .map(|(id, c)| encode_block_id_cursor(c.created_at_block.unwrap_or(0), id))
    } else {
        None
    };

    // Review P3: each served row carries its derived activity count — one
    // point read per row (≤ 100), in the request's pinned view — or `null`
    // while it is not derived; never a synthetic 0.
    // Each served row's creating block's time: one batched header read for
    // the page, in the request's pinned view.
    let mut blocks: Vec<i64> = page
        .iter()
        .filter_map(|(_, c)| c.created_at_block)
        .collect();
    blocks.sort_unstable();
    blocks.dedup();
    let headers = state
        .store
        .get_block_headers_batch(&blocks)
        .map_err(|e| ApiError::internal(format!("cluster creating headers: {e:#}")))?;
    let rows = page
        .iter()
        .map(|(id, cluster)| {
            let mut cluster = cluster.clone();
            cluster.activities_count =
                super::assets::derived_collection_activity_count(state.store.as_ref(), id)?;
            cluster.created_block_timestamp =
                created_block_timestamp(&headers, id, cluster.created_at_block)?;
            Ok(cluster)
        })
        .collect::<Result<Vec<_>, ApiRouteError>>()?;
    ok(CursorPaginatedResponse::without_total(
        rows,
        limit as i64,
        next_cursor,
    ))
}

fn cluster_id_bytes_from_cached_entry(entry: &CachedAssetEntry) -> Option<Vec<u8>> {
    if entry.standard != "spore" {
        return None;
    }
    let cluster_id_hex = entry.cluster_id.as_ref().unwrap_or(&entry.id);
    hex::decode(cluster_id_hex.strip_prefix("0x").unwrap_or(cluster_id_hex)).ok()
}

fn unique_cluster_ids_from_cached_entries(cached: &[CachedAssetEntry]) -> Vec<Vec<u8>> {
    let mut unique_ids = Vec::new();
    let mut seen: HashSet<Vec<u8>> = HashSet::new();
    for cluster_id in cached.iter().filter_map(cluster_id_bytes_from_cached_entry) {
        if seen.insert(cluster_id.clone()) {
            unique_ids.push(cluster_id);
        }
    }
    unique_ids
}

/// Build `(cluster_id_bytes, response)` rows in `(created_at_block DESC,
/// id ASC)` order — the order the composite pagination cursor resumes in.
fn build_cluster_responses_from_cached_entries(
    cached: Vec<CachedAssetEntry>,
    spore_map: &HashMap<Vec<u8>, ckbadger_store::ObjectEntry>,
    cluster_agg_map: &HashMap<Vec<u8>, ckbadger_store::ClusterAggregate>,
) -> Result<Vec<(Vec<u8>, ClusterResponse)>, ApiRouteError> {
    let mut clusters = Vec::new();

    for entry in cached {
        let Some(cluster_id) = cluster_id_bytes_from_cached_entry(&entry) else {
            continue;
        };

        let cluster_entry = spore_map.get(&cluster_id);
        let cluster_aggregate = cluster_agg_map.get(&cluster_id).ok_or_else(|| {
            ApiError::internal(format!(
                "missing ClusterAggregate for cached cluster 0x{}",
                hex::encode(&cluster_id)
            ))
        })?;
        let created_at_block = cluster_entry.map(|e| e.created_at_block);
        let description = cluster_entry.and_then(|e| e.description.clone());
        let owner_lock_hash = cluster_entry.and_then(|e| e.owner_lock_hash.clone());
        // Live count, matching the live-based holders/composition next to it.
        // The ever-minted total lives on the /assets aggregate surface.
        let spores_count = cluster_aggregate.live_count;

        let response = ClusterResponse {
            cluster_id: entry.id,
            name: entry.name,
            description,
            owner_lock_hash: owner_lock_hash
                .as_ref()
                .map(|h| format!("0x{}", hex::encode(h))),
            owner_address: None,
            spores_count: spores_count as i32,
            total_count: cluster_aggregate.total_count,
            holders_count: cluster_aggregate.owner_count,
            // Filled for the served page only (see `serve_clusters_from_cache`).
            activities_count: None,
            created_at_block,
            // Filled for the served page only, one header read for the page.
            created_block_timestamp: None,
            owned_capacity: None,
            owned_knowledge: None,
            composition: cluster_composition_from_aggregate(cluster_aggregate, spores_count)?,
            unread: crate::utils::unread::row_mark(
                cluster_entry.and_then(|entry| entry.unread.as_ref()),
            ),
            unread_count: cluster_aggregate.unread_count,
        };
        clusters.push((cluster_id, response));
    }

    clusters.sort_by(|a, b| {
        b.1.created_at_block
            .unwrap_or(0)
            .cmp(&a.1.created_at_block.unwrap_or(0))
            .then_with(|| a.0.cmp(&b.0))
    });
    Ok(clusters)
}

pub(super) fn load_spore_cache(
    state: &AppState,
) -> Result<arc_swap::Guard<Arc<Option<SporeCache>>>, ApiRouteError> {
    let guard = state.spore_cache.load();
    if guard.is_some() {
        Ok(guard)
    } else {
        Err(ApiError::warmup_pending(
            "spore cache unavailable; warmup in progress",
        ))
    }
}

async fn get_cluster_holders(
    State(state): State<Arc<AppState>>,
    Path(cluster_id): Path<String>,
    Query(params): Query<ClusterHoldersParams>,
) -> ApiResult<crate::response::CollectionHoldersPage<ClusterHolderResponse>> {
    let id = parse_cluster_id_param(&cluster_id)?;
    let limit = params.limit.clamp(1, 100) as usize;
    let cursor = params
        .cursor
        .as_deref()
        .map(decode_cluster_holders_cursor)
        .transpose()?;

    let store = state.store.clone();
    let id_c = id.clone();
    let owners = tokio::task::spawn_blocking(move || store.list_cluster_owner_counts(&id_c))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;
    if owners.is_empty() && !is_sole_spores_sentinel(&id) {
        let store = state.store.clone();
        let id_c = id.clone();
        let cluster_exists = tokio::task::spawn_blocking(move || store.get_spore(&id_c))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(e.to_string()))?
            .is_some();
        if !cluster_exists {
            return Err(ApiError::not_found("Cluster not found"));
        }
    }

    let mut rows = owners;
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let total = rows.len() as i64;
    let live_items =
        crate::response::ranking_live_items(&rows, &format!("cluster 0x{}", hex::encode(&id)))?;
    // the page starts after the cursor's place in this read's ranking (lane exactness, part A2, S1)
    let start_idx = crate::response::ranked_page_start(&rows, cursor.as_ref());

    let page: Vec<_> = rows.iter().skip(start_idx).take(limit + 1).collect();
    let has_more = page.len() > limit;
    let page: Vec<_> = page.into_iter().take(limit).collect();
    let next_cursor = if has_more {
        page.last()
            .map(|(lock_hash, count)| format!("{}:{}", count, hex::encode(lock_hash)))
    } else {
        None
    };

    let mut names = crate::utils::ScriptNamer::new(&state.store);
    let response_rows: Vec<ClusterHolderResponse> = page
        .into_iter()
        .map(|(lock_hash, count)| {
            let owner =
                super::assets::owner_lock(&state.store, &mut names, lock_hash, &state.ckb_network)?;
            Ok(ClusterHolderResponse {
                lock_script_hash: format!("0x{}", hex::encode(lock_hash)),
                address: owner.as_ref().map(|owner| owner.address.clone()),
                lock_code_hash: owner.as_ref().map(|owner| owner.lock_code_hash.clone()),
                lock_hash_type: owner.as_ref().map(|owner| owner.lock_hash_type.clone()),
                lock_kind_by: owner.as_ref().and_then(|owner| owner.lock_kind_by.clone()),
                lock_kind: owner.and_then(|owner| owner.lock_kind),
                item_count: *count,
            })
        })
        .collect::<Result<_, crate::response::ApiRouteError>>()?;

    ok(crate::response::CollectionHoldersPage {
        page: CursorPaginatedResponse::new(response_rows, total, limit as i64, next_cursor),
        // the cursor's position in the ranking this request read, plus one (lane exactness, part A, A3)
        first_rank: start_idx as u64 + 1,
        // the whole a holder's share is of, from the same ranking (polish lane K, 4.3)
        live_items,
    })
}

async fn get_cluster_activities(
    State(state): State<Arc<AppState>>,
    Path(cluster_id): Path<String>,
    Query(params): Query<ClusterActivitiesParams>,
) -> ApiResult<CursorPaginatedResponse<ClusterActivityResponse>> {
    let id = parse_cluster_id_param(&cluster_id)?;
    let limit = params.limit.clamp(1, 100);
    let cursor = params
        .cursor
        .as_deref()
        .map(decode_cluster_activity_cursor)
        .transpose()?;
    let action_filter = normalize_cluster_activity_action_filter(params.action.as_deref())?;

    // Validate cluster exists (sentinel always passes)
    if !is_sole_spores_sentinel(&id) {
        let store = state.store.clone();
        let id_c = id.clone();
        let cluster_exists = tokio::task::spawn_blocking(move || store.get_spore(&id_c))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(e.to_string()))?
            .is_some();
        if !cluster_exists {
            return Err(ApiError::not_found("Cluster not found"));
        }
    }

    // The pre-computed collection activity index: rows keyed by position are
    // canonical by construction.
    let results = list_canonical_nft_collection_activities_page(
        state.store.as_ref(),
        &id,
        (limit as usize) + 1,
        cursor,
        action_filter.as_deref(),
    )
    .map_err(|e| ApiError::internal(e.to_string()))?;

    let has_more = results.len() as i64 > limit;
    let page: Vec<ClusterActivityResponse> = results
        .into_iter()
        .take(limit as usize)
        .map(|(block_number, tx_index, entry)| {
            let actions: Vec<String> = entry
                .actions
                .iter()
                .map(|a| match a {
                    ckbadger_store::AssetAction::Mint => "mint".to_string(),
                    ckbadger_store::AssetAction::Transfer => "transfer".to_string(),
                    ckbadger_store::AssetAction::Burn => "burn".to_string(),
                    ckbadger_store::AssetAction::Recycle => "recycle".to_string(),
                    ckbadger_store::AssetAction::Renew => "renew".to_string(),
                    ckbadger_store::AssetAction::Update => "update".to_string(),
                })
                .collect();
            ClusterActivityResponse {
                tx_hash: format!("0x{}", hex::encode(&entry.tx_hash)),
                block_number,
                tx_index,
                timestamp: entry.timestamp_ms.to_string(),
                actions,
            }
        })
        .collect();

    let next_cursor = if has_more {
        page.last()
            .map(|row| format!("{}:{}", row.block_number, row.tx_index))
    } else {
        None
    };

    ok(CursorPaginatedResponse::without_total(
        page,
        limit,
        next_cursor,
    ))
}

/// Page over a cluster's member spores — the single row source shared by
/// `/spore/clusters/{id}/spores` and `/assets/objects/{id}/items`.
///
/// `by_cluster` indices follow the cache's `(created_at_block DESC, id ASC)`
/// total order and cover every member spore regardless of liveness. Resume
/// happens strictly after the cursor row over the *full* index list (the
/// resume point is a position, independent of any filter), and `matches` then
/// selects the rows the caller wants. Returns up to `limit + 1` rows so the
/// caller can detect "has more" and mint the next cursor.
pub(super) fn select_cluster_spore_page<'a>(
    cache: &'a SporeCache,
    cluster_id: &[u8],
    limit: usize,
    cursor: Option<&BlockIdCursor>,
    matches: impl Fn(&[u8], &ckbadger_store::ObjectEntry) -> bool,
) -> Vec<&'a SporeCacheRow> {
    let Some(indices) = cache.by_cluster.get(cluster_id) else {
        return Vec::new();
    };

    let start = match cursor {
        None => 0,
        Some(cur) => indices
            .iter()
            .position(|&i| {
                let (spore_id, entry) = &cache.all[i];
                is_after_block_id_cursor(entry.created_at_block, spore_id, cur)
            })
            .unwrap_or(indices.len()),
    };

    indices[start..]
        .iter()
        .map(|&i| &cache.all[i])
        .filter(|(spore_id, entry)| matches(spore_id, entry))
        .take(limit + 1)
        .collect()
}

/// Position key of a cluster member named by its spore id, for callers whose
/// own cursor contract is a bare item id (`/assets/objects/{id}/items`).
/// `None` means the id is not a member of this cluster.
pub(super) fn find_cluster_spore_position(
    cache: &SporeCache,
    cluster_id: &[u8],
    spore_id: &[u8],
) -> Option<BlockIdCursor> {
    cache.by_cluster.get(cluster_id)?.iter().find_map(|&i| {
        let (id, entry) = &cache.all[i];
        (id.as_slice() == spore_id).then(|| (entry.created_at_block, id.clone()))
    })
}

/// Get spores by cluster — served from in-memory SporeCache (zero RocksDB reads).
async fn get_spores_by_cluster(
    State(state): State<Arc<AppState>>,
    Path(cluster_id): Path<String>,
    Query(params): Query<ListParams>,
) -> ApiResult<CursorPaginatedResponse<SporeResponse>> {
    let id = parse_cluster_id_param(&cluster_id)?;

    let limit = params.limit.clamp(1, 100) as usize;
    let cursor = parse_optional_block_id_cursor(params.cursor.as_deref(), "cluster spores cursor")?;

    let guard = load_spore_cache(&state)?;
    let cache = guard.as_ref().as_ref().unwrap();

    let selected =
        select_cluster_spore_page(cache, &id, limit, cursor.as_ref(), |_, entry| entry.is_live);

    let has_more = selected.len() > limit;
    let page: Vec<_> = selected.into_iter().take(limit).collect();

    let next_cursor = if has_more {
        page.last()
            .map(|(spore_id, entry)| encode_block_id_cursor(entry.created_at_block, spore_id))
    } else {
        None
    };

    let spores: Vec<SporeResponse> = page
        .into_iter()
        .map(|(spore_id, entry)| spore_to_response(spore_id, entry))
        .collect::<Result<_, _>>()?;

    ok(CursorPaginatedResponse::without_total(
        spores,
        limit as i64,
        next_cursor,
    ))
}

type ResolvedCluster = (
    Option<ckbadger_store::ObjectEntry>,
    Option<ckbadger_store::ClusterAggregate>,
);

/// One existence/source contract for native and generic collection endpoints.
/// A cluster may be empty, inferred from membership, or virtual (sole).
///
/// `id` is a parsed 32-byte cluster id: the membership count below is a key
/// prefix scan, so a shorter id would count other clusters' members.
pub(super) fn resolve_cluster(
    store: &ckbadger_store::CkbadgerStore,
    id: &[u8],
) -> anyhow::Result<Option<ResolvedCluster>> {
    anyhow::ensure!(
        id.len() == crate::utils::HASH32_LEN,
        "cluster lookup given a {}-byte id 0x{}; a cluster id is 32 bytes",
        id.len(),
        hex::encode(id)
    );
    let entry = store.get_spore(id)?;
    if entry
        .as_ref()
        .is_some_and(|entry| entry.standard != ckbadger_store::ObjectStandard::SporeCluster)
    {
        return Ok(None);
    }
    let aggregate = store.get_cluster_aggregate(id)?;
    if aggregate.is_none() {
        let count = store.count_spores_in_cluster(id)?;
        anyhow::ensure!(
            count == 0,
            "missing aggregate for cluster 0x{} with {count} indexed spores",
            hex::encode(id)
        );
    }
    if entry.is_none()
        && !aggregate.as_ref().is_some_and(|agg| agg.total_count > 0)
        && !is_sole_spores_sentinel(id)
    {
        return Ok(None);
    }
    Ok(Some((entry, aggregate)))
}

pub(crate) fn read_cluster(state: &AppState, id: &[u8]) -> Result<ResolvedCluster, ApiRouteError> {
    resolve_cluster(&state.store, id)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Cluster not found"))
}

async fn get_cluster(
    State(state): State<Arc<AppState>>,
    Path(cluster_id): Path<String>,
) -> ApiResult<ClusterResponse> {
    let network = state.network();
    let id = parse_cluster_id_param(&cluster_id)?;

    let read_state = state.clone();
    let read_id = id.clone();
    let (cluster_entry, cluster_aggregate, current) = tokio::task::spawn_blocking(move || {
        let (entry, aggregate) = read_cluster(&read_state, &read_id)?;
        let current = super::asset_history::cluster_current(network, &read_state, &read_id)
            .map_err(|e| ApiError::internal(format!("{e:#}")))?;
        Ok::<_, ApiRouteError>((entry, aggregate, current))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;

    // Read counts from pre-computed aggregate (zero RocksDB scans). The
    // displayed count is the LIVE count: every neighbouring field (items list,
    // holders, composition) is live-based, and presenting the ever-minted
    // total here contradicted them. totalCount separately exposes all minted items.
    // Indexer must write ClusterAggregate on create; silent zero defaults hide bugs.
    let Some(cluster_aggregate) = cluster_aggregate else {
        if cluster_entry.is_none() {
            // Sole spores / empty inferred cluster with no entry and no aggregate.
            return Err(ApiError::not_found("Cluster not found"));
        }
        return Err(ApiError::internal(format!(
            "missing ClusterAggregate for cluster 0x{}",
            hex::encode(&id)
        )));
    };
    let spores_count = cluster_aggregate.live_count;
    let holders_count = cluster_aggregate.owner_count;
    let activities_count = derived_collection_activity_count(state.store.as_ref(), &id)?;

    let (name, description, created_at_block) = if is_sole_spores_sentinel(&id) {
        (
            Some("Sole Spores".to_string()),
            Some("Spores not belonging to any cluster".to_string()),
            None,
        )
    } else {
        let name = cluster_entry.as_ref().and_then(|e| e.name.clone());
        let description = cluster_entry.as_ref().and_then(|e| e.description.clone());
        let created_at_block = cluster_entry.as_ref().map(|e| e.created_at_block);
        (name, description, created_at_block)
    };
    let owned_capacity = Some(cluster_aggregate.owned_capacity.to_string());
    let owned_knowledge = Some(cluster_aggregate.owned_knowledge.to_string());
    let headers = state
        .store
        .get_block_headers_batch(&created_at_block.into_iter().collect::<Vec<_>>())
        .map_err(|e| ApiError::internal(format!("cluster creating header: {e:#}")))?;
    let created_block_timestamp = created_block_timestamp(&headers, &id, created_at_block)?;

    ok(ClusterResponse {
        cluster_id: format!("0x{}", hex::encode(&id)),
        name,
        description,
        owner_lock_hash: current
            .as_ref()
            .map(|cell| cell.response.owner_lock_hash.clone()),
        owner_address: current
            .as_ref()
            .map(|cell| cell.response.owner_address.clone()),
        spores_count: spores_count as i32,
        total_count: cluster_aggregate.total_count,
        holders_count,
        activities_count,
        created_at_block,
        created_block_timestamp,
        owned_capacity,
        owned_knowledge,
        composition: cluster_composition_from_aggregate(&cluster_aggregate, spores_count)?,
        unread: crate::utils::unread::detail_mark(
            &state.store,
            cluster_entry
                .as_ref()
                .and_then(|entry| entry.unread.as_ref()),
        )
        .map_err(|e| ApiError::internal(format!("cluster 0x{}: {e:#}", hex::encode(&id))))?,
        unread_count: cluster_aggregate.unread_count,
    })
}

/// A cluster's creating block's time from the headers read for it: null
/// exactly when it has no creating block; a creating block with no header is
/// a broken index, an internal error naming the cluster and the block.
fn created_block_timestamp(
    headers: &std::collections::HashMap<i64, ckbadger_store::types::CachedBlockHeader>,
    cluster_id: &[u8],
    created_at_block: Option<i64>,
) -> Result<Option<String>, ApiRouteError> {
    created_at_block
        .map(|block| {
            headers
                .get(&block)
                .map(|header| header.timestamp.to_string())
                .ok_or_else(|| {
                    ApiError::internal(format!(
                        "cluster 0x{} created at block {block} has no header",
                        hex::encode(cluster_id)
                    ))
                })
        })
        .transpose()
}

async fn list_spores(
    State(state): State<Arc<AppState>>,
    Query(params): Query<ListParams>,
) -> ApiResult<CursorPaginatedResponse<SporeResponse>> {
    let limit = params.limit.clamp(1, 100) as usize;
    let cursor = parse_optional_block_id_cursor(params.cursor.as_deref(), "spore list cursor")?;

    let guard = load_spore_cache(&state)?;
    let cache = guard.as_ref().as_ref().unwrap();

    // live_indices follow (created_at_block DESC, id ASC); resume strictly
    // after the cursor row so same-block groups larger than the limit stay
    // fully listable.
    let start = match &cursor {
        None => 0,
        Some(cur) => cache
            .live_indices
            .iter()
            .position(|&i| {
                let (spore_id, entry) = &cache.all[i];
                is_after_block_id_cursor(entry.created_at_block, spore_id, cur)
            })
            .unwrap_or(cache.live_indices.len()),
    };

    let selected: Vec<_> = cache.live_indices[start..]
        .iter()
        .take(limit + 1)
        .map(|&i| &cache.all[i])
        .collect();

    let has_more = selected.len() > limit;
    let page = &selected[..selected.len().min(limit)];

    let next_cursor = if has_more {
        page.last()
            .map(|(spore_id, entry)| encode_block_id_cursor(entry.created_at_block, spore_id))
    } else {
        None
    };

    let spores: Vec<SporeResponse> = page
        .iter()
        .map(|(spore_id, entry)| spore_to_response(spore_id, entry))
        .collect::<Result<_, _>>()?;

    ok(CursorPaginatedResponse::without_total(
        spores,
        limit as i64,
        next_cursor,
    ))
}

async fn get_spore(
    State(state): State<Arc<AppState>>,
    Path(spore_id): Path<String>,
) -> ApiResult<SporeDetailResponse> {
    let id = parse_hash32(&spore_id, "spore ID")?;

    let store = state.store.clone();
    let id_c = id.clone();
    let entry = tokio::task::spawn_blocking(move || store.get_spore(&id_c))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;

    match entry {
        Some(entry) if entry.standard.is_cluster() => Err(ApiError::not_found("Spore not found")),
        Some(entry) => {
            let daily = state
                .store
                .list_spore_daily_deltas(&id)
                .map_err(|e| ApiError::internal(e.to_string()))?;
            let (owned_capacity, owned_knowledge) =
                spore_owned_capacity(&id, entry.is_live, daily)?;
            let mut spore = spore_to_response(&id, &entry)?;
            spore.unread = crate::utils::unread::detail_mark(&state.store, entry.unread.as_ref())
                .map_err(|e| ApiError::internal(format!("spore {spore_id}: {e:#}")))?;
            spore.owner_address = entry
                .owner_lock_hash
                .as_deref()
                .map(|owner| {
                    crate::utils::address::resolve_lock_address(
                        &state.store,
                        owner,
                        &state.ckb_network,
                    )
                })
                .transpose()
                .map_err(|e| ApiError::internal(e.to_string()))?
                .flatten()
                .map(|resolved| resolved.address);
            // The spore's canonical cell history: the live cell (if any) and
            // the last cell, whose type script names the spore on chain.
            let versions = {
                let state = state.clone();
                let id = id.clone();
                tokio::task::spawn_blocking(move || {
                    super::asset_history::canonical_versions(
                        &state,
                        &id,
                        NftLifecycleStandard::Spore,
                    )
                })
                .await
                .map_err(|e| ApiError::internal(e.to_string()))?
                .map_err(|e| ApiError::internal(format!("spore {spore_id} cell history: {e:#}")))?
            };
            let last = versions.last().ok_or_else(|| {
                ApiError::internal(format!("spore {spore_id} has no canonical cell"))
            })?;
            if !crate::utils::unread::last_cell_agrees(
                entry.is_live,
                spore.unread.as_ref(),
                last.response.is_live,
                last.response.consumed_by_tx.as_deref(),
            ) || versions[..versions.len() - 1]
                .iter()
                .any(|version| version.response.is_live)
            {
                return Err(ApiError::internal(format!(
                    "spore {spore_id} is_live={} but its last canonical cell {}:{} is_live={}",
                    entry.is_live,
                    last.response.tx_hash,
                    last.response.output_index,
                    last.response.is_live
                )));
            }
            if entry.is_live {
                spore.tx_hash = last.response.tx_hash.clone();
                spore.output_index = Some(i32::from(last.response.output_index));
            }
            let type_script_hash = spore_cell_type_script_hash(&id, last)?;
            ok(SporeDetailResponse {
                spore,
                owned_capacity: owned_capacity.to_string(),
                owned_knowledge: owned_knowledge.to_string(),
                type_script_hash,
            })
        }
        None => Err(ApiError::not_found("Spore not found")),
    }
}

async fn list_spore_item_activities(
    State(state): State<Arc<AppState>>,
    Path(spore_id): Path<String>,
    Query(params): Query<MnftItemActivitiesParams>,
) -> ApiResult<CursorPaginatedResponse<MnftItemActivityResponse>> {
    let limit = params.limit.clamp(1, 100);
    let action_filter = normalize_activity_action_filter(params.action.as_deref())?;
    let spore_id_bytes = parse_hash32(&spore_id, "spore ID")?;
    // Validated before the existence lookup: request shape is a boundary
    // concern, so whether a malformed cursor is reported must not depend on
    // whether the spore happens to exist.
    let cursor = params
        .cursor
        .as_deref()
        .map(decode_activity_cursor)
        .transpose()?;

    // Verify the spore exists and is not a cluster
    let entry = state
        .store
        .get_spore(&spore_id_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Spore not found"))?;
    if entry.standard.is_cluster() {
        return Err(ApiError::not_found("Spore not found"));
    }

    let response = build_nft_item_activities_response(
        &state,
        &spore_id_bytes,
        NftLifecycleStandard::Spore,
        limit,
        cursor,
        action_filter.as_deref(),
    )?;
    ok(response)
}

async fn decode_spore(
    State(state): State<Arc<AppState>>,
    Path(spore_id): Path<String>,
) -> ApiResult<SporeDobDecodeResponse> {
    let id = parse_hash32(&spore_id, "spore ID")?;

    let store = state.store.clone();
    let id_c = id.clone();
    let entry = tokio::task::spawn_blocking(move || store.get_spore(&id_c))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Spore not found"))?;

    let content_type = match &entry.extra {
        ckbadger_store::ObjectExtra::Spore { content_type, .. } => content_type.clone(),
        _ => String::new(),
    };

    // Check CF_DOB_DECODED for cached decode result
    let store = state.store.clone();
    let id_for_decode = id.clone();
    let decoded = tokio::task::spawn_blocking(move || store.get_dob_decode_outcome(&id_for_decode))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let spore_id_hex = format!("0x{}", hex::encode(&id));

    match decoded {
        Some(ckbadger_store::DecodeOutcome::Decoded(decoded_entry)) => {
            // Merge traits across all steps: later steps override same-name traits,
            // earlier steps' unique traits are preserved. Insertion order maintained.
            let traits = super::asset_genetics::merged_traits(&decoded_entry);

            // One media entry per step: the stored output of that step.
            let media: Vec<DecodedMediaResponse> = decoded_entry
                .steps
                .iter()
                .map(|step| DecodedMediaResponse {
                    media_type: step.media_type.clone(),
                    size: step.size,
                    hash: step.hash.clone(),
                    step: step.step,
                    url: format!("/spore/objects/{}/media/{}", spore_id_hex, step.hash),
                })
                .collect();

            // When no stored output is an image, the picture is the one `/render`
            // draws from an SVG in the traits or from the cluster's DOB/1 pattern.
            let has_image_media = decoded_entry
                .steps
                .iter()
                .any(|s| s.media_type.starts_with("image/"));
            let mut render = None;
            if !has_image_media {
                let all_traits: Vec<_> = decoded_entry
                    .steps
                    .iter()
                    .flat_map(|s| s.traits.iter())
                    .collect();
                let has_svg_in_traits = all_traits.iter().any(|t| {
                    let trimmed = t.value.trim();
                    trimmed
                        .get(..4)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("<svg"))
                });
                let has_svg = if has_svg_in_traits {
                    true
                } else if let Some(cluster_id) = entry.collection_id.as_deref() {
                    let store = state.store.clone();
                    let cid = cluster_id.to_vec();
                    tokio::task::spawn_blocking(move || cluster_has_dob_pattern(&store, &cid))
                        .await
                        .map_err(|e| {
                            ApiError::internal(format!("cluster metadata task failed: {e}"))
                        })?
                        .map_err(|e| ApiError::internal(e.to_string()))?
                } else {
                    false
                };

                if has_svg {
                    render = Some(DecodedRenderResponse {
                        media_type: "image/svg+xml".to_string(),
                        url: format!("/spore/objects/{}/render", spore_id_hex),
                    });
                }
            }

            ok(SporeDobDecodeResponse {
                status: "decoded".to_string(),
                spore_id: spore_id_hex,
                content_type,
                dna_hex: None,
                traits,
                media,
                render,
                issues: Vec::new(),
            })
        }
        Some(ckbadger_store::DecodeOutcome::Failed(failure)) => ok(SporeDobDecodeResponse {
            status: "failed".to_string(),
            spore_id: spore_id_hex,
            content_type,
            dna_hex: None,
            traits: Vec::new(),
            media: vec![],
            render: None,
            issues: vec![failure.message],
        }),
        None => ok(SporeDobDecodeResponse {
            status: "pending".to_string(),
            spore_id: spore_id_hex,
            content_type,
            dna_hex: None,
            traits: Vec::new(),
            media: vec![],
            render: None,
            issues: vec![
                "DOB decode pending — background worker has not processed this spore yet"
                    .to_string(),
            ],
        }),
    }
}

fn cluster_has_dob_pattern(
    store: &ckbadger_store::CkbadgerStore,
    cluster_id: &[u8],
) -> anyhow::Result<bool> {
    let cluster = store.get_spore(cluster_id).map_err(|e| {
        anyhow::anyhow!(
            "failed to read cluster 0x{} for DOB rendering: {e}",
            hex::encode(cluster_id)
        )
    })?;
    Ok(cluster
        .and_then(|entry| entry.description)
        .and_then(|desc| serde_json::from_str::<serde_json::Value>(&desc).ok())
        .is_some_and(|meta| !extract_dob1_pattern(&meta).is_empty()))
}

/// Serve a content-addressed media blob for a decoded DOB spore.
///
/// `GET /spore/objects/{spore_id}/media/{hash}`
///
/// Returns the raw blob bytes with the appropriate Content-Type header.
/// Content-addressed blobs are immutable, so the response sets a long-lived
/// `Cache-Control` header.
async fn serve_media(
    State(state): State<Arc<AppState>>,
    Path((spore_id, hash)): Path<(String, String)>,
) -> Result<Response, (StatusCode, axum::Json<ApiError>)> {
    // 1. Parse spore_id and validate hash parameter
    if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(ApiError::bad_request(
            "Invalid media hash: expected exactly 64 hex characters",
        ));
    }

    let id = parse_hash32(&spore_id, "spore ID")?;

    // 2. Resolve the canonical spore first: its `dob_decoded` row is read
    //    only for a spore the chain holds. The spore also gives the collection
    //    for the blob path.
    let store = state.store.clone();
    let id_for_spore = id.clone();
    let spore_entry = tokio::task::spawn_blocking(move || store.get_spore(&id_for_spore))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Spore not found"))?;

    // 3. Load the decoded entry to validate hash membership
    let store = state.store.clone();
    let id_for_decode = id.clone();
    let decoded_entry = tokio::task::spawn_blocking(move || store.get_dob_decoded(&id_for_decode))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("No decoded data for this spore"))?;

    // 4. Validate that the requested hash exists in a decode step
    let matched_step = decoded_entry
        .steps
        .iter()
        .find(|s| s.hash == hash)
        .ok_or_else(|| ApiError::not_found("Media hash not found for this spore"))?;

    let content_type = matched_step.media_type.clone();

    let collection_id = spore_entry.collection_id.as_deref().unwrap_or(&id);

    // 5. Read blob from filesystem
    let blob_store = MediaBlobStore::new(state.dob_decode_dir.clone());
    let blob_hash = hash.clone();
    let collection_id_owned = collection_id.to_vec();
    let blob =
        tokio::task::spawn_blocking(move || blob_store.read(&collection_id_owned, &blob_hash))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(format!("Failed to read media blob: {e}")))?;

    // 6. Return binary response with security headers.
    //
    // Media blobs are untrusted on-chain data (DOB decoder output). A malicious
    // decoder could emit SVG/HTML containing <script> or event handlers. Without
    // mitigation, navigating directly to this URL would execute attacker JS in
    // the API origin, enabling cookie/localStorage theft (stored XSS).
    //
    // Defence layers:
    // - CSP `default-src 'none'` blocks all script execution, even inline
    //   handlers and <script> tags. `style-src 'unsafe-inline'` permits SVG
    //   presentation attributes. `img-src data:` permits embedded data URIs
    //   within SVG.
    // - `X-Content-Type-Options: nosniff` prevents browsers from MIME-sniffing
    //   a response into a dangerous type.
    // - `Content-Disposition: attachment` on non-image types forces download
    //   instead of inline rendering, preventing untrusted HTML/SVG execution.
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, &content_type)
        .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
        .header(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; style-src 'unsafe-inline'; img-src data:",
        )
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");

    if !content_type.starts_with("image/") {
        builder = builder.header(header::CONTENT_DISPOSITION, "attachment");
    }

    Ok(builder
        .body(axum::body::Body::from(blob))
        .map_err(|e| ApiError::internal(e.to_string()))?
        .into_response())
}

/// Render DOB SVG on-the-fly from decoded traits or cluster patterns.
///
/// `GET /spore/objects/{spore_id}/render`
///
/// Two SVG sources (tried in order):
/// 1. Inline SVG in decoded trait values (some decoders emit SVG as a trait)
/// 2. SVG built from cluster DOB1 pattern templates + decoded trait values
///
/// Returns `image/svg+xml` with security headers.
async fn render_spore_svg(
    State(state): State<Arc<AppState>>,
    Path(spore_id): Path<String>,
) -> Result<Response, (StatusCode, axum::Json<ApiError>)> {
    let id = parse_hash32(&spore_id, "spore ID")?;

    // Resolve the canonical spore first: its `dob_decoded` row is read only
    // for a spore the chain holds. The spore also names the cluster for
    // source 2.
    let store = state.store.clone();
    let id_c = id.clone();
    let spore_entry = tokio::task::spawn_blocking(move || store.get_spore(&id_c))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Spore not found"))?;

    // Load decoded traits
    let store = state.store.clone();
    let id_c = id.clone();
    let decoded = tokio::task::spawn_blocking(move || store.get_dob_decoded(&id_c))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Spore has not been decoded yet"))?;

    // Collect all traits from all steps
    let all_traits: Vec<&ckbadger_store::DobDecodedTrait> =
        decoded.steps.iter().flat_map(|s| s.traits.iter()).collect();

    // Source 1: extract inline SVG from trait values (fast path — no cluster load needed)
    if let Some(svg) = extract_svg_from_decoded_traits(&all_traits) {
        return Ok(svg_response(svg));
    }

    // Source 2: build SVG from DOB1 pattern templates + decoded trait values
    let cluster_id = spore_entry
        .collection_id
        .as_deref()
        .ok_or_else(|| ApiError::not_found("Spore has no collection"))?
        .to_vec();

    let store = state.store.clone();
    let cluster_entry = tokio::task::spawn_blocking(move || store.get_spore(&cluster_id))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Cluster not found"))?;

    let metadata: serde_json::Value = cluster_entry
        .description
        .as_deref()
        .and_then(|d| serde_json::from_str(d).ok())
        .ok_or_else(|| ApiError::not_found("Cluster has no valid JSON description"))?;

    // Merge traits for pattern rendering (later steps override same-name)
    let mut trait_map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for t in &all_traits {
        trait_map.insert(t.name.clone(), t.value.clone());
    }

    let patterns = extract_dob1_pattern(&metadata);
    let svg = build_dob1_svg(&patterns, &trait_map)
        .ok_or_else(|| ApiError::not_found("No SVG can be rendered for this spore"))?;

    Ok(svg_response(svg))
}

fn svg_response(svg: String) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "image/svg+xml")
        .header(header::CACHE_CONTROL, "public, max-age=86400")
        .header(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; style-src 'unsafe-inline'; img-src data:",
        )
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(axum::body::Body::from(svg))
        .expect("valid response")
        .into_response()
}

/// Extract SVG markup from decoded trait values across all steps.
fn extract_svg_from_decoded_traits(
    traits: &[&ckbadger_store::types::DobDecodedTrait],
) -> Option<String> {
    for t in traits {
        let trimmed = t.value.trim();
        if trimmed
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("<svg"))
        {
            return Some(t.value.clone());
        }
    }
    None
}

async fn get_cluster_capacity_chart(
    State(state): State<Arc<AppState>>,
    Path(cluster_id): Path<String>,
    Query(params): Query<ChartRangeParams>,
) -> ApiResult<super::asset_calendar::CompletedCapacityChart> {
    let (from_date, to_date) = parse_chart_date_range(params.from.as_deref(), params.to.as_deref())
        .map_err(|msg| ApiError::bad_request(&msg))?;

    let id = parse_cluster_id_param(&cluster_id)?;

    let state_c = state.clone();
    let id_c = id.clone();
    let (cluster_entry, _) = tokio::task::spawn_blocking(move || read_cluster(&state_c, &id_c))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;

    let name = if is_sole_spores_sentinel(&id) {
        "Sole Spores".to_string()
    } else {
        cluster_entry
            .as_ref()
            .and_then(|e| e.name.clone())
            .unwrap_or_else(|| "Spore Cluster".to_string())
    };
    let calendar = super::asset_calendar::CapacityCalendar::read(&state.store, from_date, to_date)?;
    if calendar.is_empty() {
        let chart = build_capacity_history_chart_with_initial(
            Vec::new(),
            format!("{name} Capacity History"),
            0,
            0,
            None,
            None,
        )
        .map_err(|e| ApiError::internal(e.to_string()))?;
        return ok(calendar.wrap(chart));
    }
    let to_date = Some(calendar.to);
    let store = state.store.clone();
    let id_c = id.clone();
    let daily = tokio::task::spawn_blocking(move || {
        store.list_cluster_daily_deltas_in_range(&id_c, from_date, to_date)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?;
    let (initial_capacity, initial_used) = if let Some(from) = from_date {
        let mut base_capacity: i128 = 0;
        let mut base_used: i128 = 0;
        let baseline = state
            .store
            .list_cluster_daily_deltas_in_range(&id, None, Some(from.saturating_sub(1)))
            .map_err(|e| ApiError::internal(e.to_string()))?;
        for (_, delta) in baseline {
            (base_capacity, base_used) = apply_owned_capacity_delta(
                base_capacity,
                base_used,
                delta.owned_capacity_delta,
                delta.owned_knowledge_delta,
                "building cluster baseline capacity history chart",
            )
            .map_err(|e| ApiError::internal(e.to_string()))?;
        }
        (base_capacity, base_used)
    } else {
        (0, 0)
    };

    ok(calendar.wrap(
        build_capacity_history_chart_with_initial(
            daily
                .into_iter()
                .map(|(date, delta)| {
                    (
                        date,
                        delta.owned_capacity_delta,
                        delta.owned_knowledge_delta,
                    )
                })
                .collect(),
            format!("{name} Capacity History"),
            initial_capacity,
            initial_used,
            from_date,
            to_date,
        )
        .map_err(|e| ApiError::internal(e.to_string()))?,
    ))
}

async fn get_spore_capacity_chart(
    State(state): State<Arc<AppState>>,
    Path(spore_id): Path<String>,
    Query(params): Query<ChartRangeParams>,
) -> ApiResult<super::asset_calendar::CompletedCapacityChart> {
    let (from_date, to_date) = parse_chart_date_range(params.from.as_deref(), params.to.as_deref())
        .map_err(|msg| ApiError::bad_request(&msg))?;

    let id = parse_hash32(&spore_id, "spore ID")?;

    let store = state.store.clone();
    let id_c = id.clone();
    let entry = tokio::task::spawn_blocking(move || store.get_spore(&id_c))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;
    if entry.is_none() {
        return Err(ApiError::not_found("Spore not found"));
    }

    let calendar = super::asset_calendar::CapacityCalendar::read(&state.store, from_date, to_date)?;
    if calendar.is_empty() {
        let chart = build_capacity_history_chart_with_initial(
            Vec::new(),
            "Spore Capacity History".to_string(),
            0,
            0,
            None,
            None,
        )
        .map_err(|e| ApiError::internal(e.to_string()))?;
        return ok(calendar.wrap(chart));
    }
    let to_date = Some(calendar.to);
    let store = state.store.clone();
    let id_c = id.clone();
    let daily = tokio::task::spawn_blocking(move || {
        store.list_spore_daily_deltas_in_range(&id_c, from_date, to_date)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?;
    let (initial_capacity, initial_used) = if let Some(from) = from_date {
        let mut base_capacity: i128 = 0;
        let mut base_used: i128 = 0;
        let baseline = state
            .store
            .list_spore_daily_deltas_in_range(&id, None, Some(from.saturating_sub(1)))
            .map_err(|e| ApiError::internal(e.to_string()))?;
        for (_, delta) in baseline {
            (base_capacity, base_used) = apply_owned_capacity_delta(
                base_capacity,
                base_used,
                delta.owned_capacity_delta,
                delta.owned_knowledge_delta,
                "building spore baseline capacity history chart",
            )
            .map_err(|e| ApiError::internal(e.to_string()))?;
        }
        (base_capacity, base_used)
    } else {
        (0, 0)
    };

    ok(calendar.wrap(
        build_capacity_history_chart_with_initial(
            daily
                .into_iter()
                .map(|(date, delta)| {
                    (
                        date,
                        delta.owned_capacity_delta,
                        delta.owned_knowledge_delta,
                    )
                })
                .collect(),
            "Spore Capacity History".to_string(),
            initial_capacity,
            initial_used,
            from_date,
            to_date,
        )
        .map_err(|e| ApiError::internal(e.to_string()))?,
    ))
}

async fn get_spores_by_owner(
    State(state): State<Arc<AppState>>,
    Path(lock_hash): Path<String>,
    Query(params): Query<ListParams>,
) -> ApiResult<CursorPaginatedResponse<SporeResponse>> {
    let hash = parse_hash32(&lock_hash, "lock_hash")?;

    let limit = params.limit.clamp(1, 100) as usize;
    let cursor = parse_optional_block_id_cursor(params.cursor.as_deref(), "owner spores cursor")?;

    let guard = load_spore_cache(&state)?;
    let cache = guard.as_ref().as_ref().unwrap();

    // by_owner indices follow (created_at_block DESC, id ASC); resume
    // strictly after the cursor row.
    let selected: Vec<_> = cache
        .by_owner
        .get(&hash)
        .map(|indices| {
            let start = match &cursor {
                None => 0,
                Some(cur) => indices
                    .iter()
                    .position(|&i| {
                        let (spore_id, entry) = &cache.all[i];
                        is_after_block_id_cursor(entry.created_at_block, spore_id, cur)
                    })
                    .unwrap_or(indices.len()),
            };

            indices[start..]
                .iter()
                .take(limit + 1)
                .map(|&i| &cache.all[i])
                .collect()
        })
        .unwrap_or_default();

    let has_more = selected.len() > limit;
    let page = &selected[..selected.len().min(limit)];

    let next_cursor = if has_more {
        page.last()
            .map(|(spore_id, entry)| encode_block_id_cursor(entry.created_at_block, spore_id))
    } else {
        None
    };

    let spores: Vec<SporeResponse> = page
        .iter()
        .map(|(spore_id, entry)| spore_to_response(spore_id, entry))
        .collect::<Result<_, _>>()?;

    ok(CursorPaginatedResponse::without_total(
        spores,
        limit as i64,
        next_cursor,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cluster_dob_metadata_read_error_is_not_absent_pattern() {
        let dir = tempfile::tempdir().unwrap();
        let store = ckbadger_store::CkbadgerStore::open_domain(dir.path()).unwrap();
        let id = [0xAC; 32];
        store
            .put_cf(store.cf_spore_data(), &id, b"invalid-cluster-row")
            .unwrap();
        let error = cluster_has_dob_pattern(&store, &id)
            .unwrap_err()
            .to_string();
        assert!(error.contains(&hex::encode(id)), "{error}");
    }

    #[test]
    fn test_format_ratio_4_preserves_large_counts_and_explicit_absence() {
        assert_eq!(format_ratio_4(0, 0).unwrap(), None);
        assert_eq!(
            format_ratio_4((i64::MAX - 1) / 2, i64::MAX - 1).unwrap(),
            Some("0.5000".into())
        );
        assert!(format_ratio_4(1, 0).is_err());
        assert!(format_ratio_4(2, 1).is_err());
    }

    #[test]
    fn test_spore_response_rejects_non_spore_extra() {
        let mut entry = make_spore_entry(123, Some(vec![0x11; 32]));
        entry.extra = ckbadger_store::ObjectExtra::SporeCluster;
        let error = spore_to_response(&[0xAA; 32], &entry).unwrap_err();
        assert!(error.1 .0.message.contains("non-Spore object extra"));
    }

    #[test]
    fn test_spore_response_represents_missing_owner_as_null() {
        let mut entry = make_spore_entry(123, None);
        entry.is_live = false;
        let response = spore_to_response(&[0xAA; 32], &entry).unwrap();
        assert_eq!(response.owner_lock_hash, None);
        let json = serde_json::to_value(response).unwrap();
        assert!(json["ownerLockHash"].is_null());
    }

    #[test]
    fn test_live_spore_requires_owner() {
        let entry = make_spore_entry(123, None);
        let error = spore_to_response(&[0xAA; 32], &entry).unwrap_err();
        assert!(error.1 .0.message.contains("live spore"));
    }

    fn make_spore_entry(
        created_at_block: i64,
        owner_lock_hash: Option<Vec<u8>>,
    ) -> ckbadger_store::ObjectEntry {
        ckbadger_store::ObjectEntry {
            unread: None,
            standard: ckbadger_store::ObjectStandard::Spore,
            collection_id: None,
            token_id: None,
            owner_lock_hash,
            name: Some("sample".to_string()),
            description: None,
            is_live: true,
            created_at_block,
            created_at_tx: vec![0x11; 32],
            extra: ckbadger_store::ObjectExtra::Spore {
                content_type: "text/plain".to_string(),
                content_length: 5,
                media_profile: ckbadger_store::SporeMediaProfile::default(),
            },
        }
    }

    #[test]
    fn test_list_spores_pagination_uses_live_indices() {
        use crate::warmup::SporeCache;

        let spores = vec![
            (vec![0x01; 32], make_spore_entry(300, Some(vec![0xAA; 32]))),
            (vec![0x02; 32], {
                let mut e = make_spore_entry(200, Some(vec![0xAA; 32]));
                e.is_live = false;
                e
            }),
            (vec![0x03; 32], make_spore_entry(100, Some(vec![0xAA; 32]))),
        ];
        let cache = SporeCache::build(spores);

        assert_eq!(cache.live_indices, vec![0, 2]);

        // Resume strictly after the first live row via the composite cursor.
        let cursor: BlockIdCursor = (300, vec![0x01; 32]);
        let start = cache
            .live_indices
            .iter()
            .position(|&i| {
                let (spore_id, entry) = &cache.all[i];
                is_after_block_id_cursor(entry.created_at_block, spore_id, &cursor)
            })
            .unwrap_or(cache.live_indices.len());
        let selected: Vec<_> = cache.live_indices[start..]
            .iter()
            .map(|&i| &cache.all[i])
            .collect();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].1.created_at_block, 100);
    }

    #[test]
    fn test_is_after_block_id_cursor_orders_block_desc_id_asc() {
        let cursor: BlockIdCursor = (100, vec![0x05; 32]);
        // Same block, greater id -> next page (the case the old numeric
        // cursor lost).
        assert!(is_after_block_id_cursor(100, &[0x06; 32], &cursor));
        // The cursor row itself and same-block earlier ids are consumed.
        assert!(!is_after_block_id_cursor(100, &[0x05; 32], &cursor));
        assert!(!is_after_block_id_cursor(100, &[0x04; 32], &cursor));
        // Older block -> next page; newer block -> already consumed.
        assert!(is_after_block_id_cursor(99, &[0x00; 32], &cursor));
        assert!(!is_after_block_id_cursor(101, &[0xFF; 32], &cursor));
    }

    #[test]
    fn test_encode_block_id_cursor_roundtrips_through_parser() {
        let encoded = encode_block_id_cursor(123, &[0xAB; 32]);
        assert_eq!(encoded, format!("123:0x{}", "ab".repeat(32)));
        let parsed = crate::utils::params::parse_block_id_cursor(&encoded, "cursor").unwrap();
        assert_eq!(parsed, (123, vec![0xAB; 32]));
    }

    #[test]
    fn test_owner_lookup_uses_by_owner_index() {
        use crate::warmup::SporeCache;

        let owner_a = vec![0xAA; 32];
        let owner_b = vec![0xBB; 32];
        let spores = vec![
            (vec![0x01; 32], make_spore_entry(300, Some(owner_a.clone()))),
            (vec![0x02; 32], make_spore_entry(200, Some(owner_b.clone()))),
            (vec![0x03; 32], make_spore_entry(100, Some(owner_a.clone()))),
        ];
        let cache = SporeCache::build(spores);

        let indices_a = cache.by_owner.get(&owner_a).unwrap();
        assert_eq!(indices_a, &vec![0, 2]);
        assert_eq!(cache.all[indices_a[0]].1.created_at_block, 300);
        assert_eq!(cache.all[indices_a[1]].1.created_at_block, 100);

        let indices_b = cache.by_owner.get(&owner_b).unwrap();
        assert_eq!(indices_b, &vec![1]);
    }

    #[test]
    fn test_build_cluster_responses_from_cached_entries_uses_maps_and_sorts() {
        let first_cluster = vec![0x11; 32];
        let second_cluster = vec![0x22; 32];

        let cached = vec![
            CachedAssetEntry {
                id: format!("0x{}", hex::encode(&first_cluster)),
                asset_type: "object".to_string(),
                standard: "spore".to_string(),
                name: Some("First".to_string()),
                symbol: None,
                icon_url: None,
                holders_count: 0,
                transfers_count: 7,
                live_count: None,
                activities_count: None,
                transfers_24h: 0,
                decimals: None,
                total_supply: None,
                maximum_supply: None,
                content_type: None,
                content_size: None,
                cluster_id: None,
                cluster_name: None,
                owned_capacity: None,
                owned_knowledge: None,
                composition_tier: None,
                onchain_ratio: None,
                onchain_count: None,
                type_code_hash: None,
                type_hash_type: None,
                type_args: None,
                description: None,
            },
            CachedAssetEntry {
                id: format!("0x{}", hex::encode(&second_cluster)),
                asset_type: "object".to_string(),
                standard: "spore".to_string(),
                name: Some("Second".to_string()),
                symbol: None,
                icon_url: None,
                holders_count: 0,
                transfers_count: 3,
                live_count: None,
                activities_count: None,
                transfers_24h: 0,
                decimals: None,
                total_supply: None,
                maximum_supply: None,
                content_type: None,
                content_size: None,
                cluster_id: None,
                cluster_name: None,
                owned_capacity: None,
                owned_knowledge: None,
                composition_tier: None,
                onchain_ratio: None,
                onchain_count: None,
                type_code_hash: None,
                type_hash_type: None,
                type_args: None,
                description: None,
            },
        ];

        let mut spore_map = HashMap::new();
        spore_map.insert(
            first_cluster.clone(),
            ckbadger_store::ObjectEntry {
                unread: None,
                standard: ckbadger_store::ObjectStandard::SporeCluster,
                collection_id: None,
                token_id: None,
                owner_lock_hash: Some(vec![0xAA; 32]),
                name: Some("Cluster A".to_string()),
                description: Some("A".to_string()),
                is_live: true,
                created_at_block: 100,
                created_at_tx: vec![0xAA; 32],
                extra: ckbadger_store::ObjectExtra::SporeCluster,
            },
        );
        spore_map.insert(
            second_cluster.clone(),
            ckbadger_store::ObjectEntry {
                unread: None,
                standard: ckbadger_store::ObjectStandard::SporeCluster,
                collection_id: None,
                token_id: None,
                owner_lock_hash: Some(vec![0xBB; 32]),
                name: Some("Cluster B".to_string()),
                description: Some("B".to_string()),
                is_live: true,
                created_at_block: 200,
                created_at_tx: vec![0xBB; 32],
                extra: ckbadger_store::ObjectExtra::SporeCluster,
            },
        );

        let mut cluster_agg_map = HashMap::new();
        cluster_agg_map.insert(
            first_cluster.clone(),
            ckbadger_store::ClusterAggregate {
                owner_count: 12,
                total_count: 9,
                live_count: 4,
                ..Default::default()
            },
        );
        cluster_agg_map.insert(
            second_cluster.clone(),
            ckbadger_store::ClusterAggregate {
                owner_count: 34,
                total_count: 3,
                live_count: 3,
                ..Default::default()
            },
        );

        let clusters =
            build_cluster_responses_from_cached_entries(cached, &spore_map, &cluster_agg_map)
                .unwrap();
        assert_eq!(clusters.len(), 2);
        assert_eq!(clusters[0].0, second_cluster);
        assert_eq!(
            clusters[0].1.cluster_id,
            format!("0x{}", hex::encode(&second_cluster))
        );
        assert_eq!(clusters[0].1.created_at_block, Some(200));
        assert_eq!(clusters[0].1.holders_count, 34);
        assert_eq!(clusters[0].1.spores_count, 3);
        assert_eq!(clusters[1].0, first_cluster);
        assert_eq!(
            clusters[1].1.cluster_id,
            format!("0x{}", hex::encode(&first_cluster))
        );
        assert_eq!(clusters[1].1.created_at_block, Some(100));
        assert_eq!(clusters[1].1.holders_count, 12);
        // The list row count is the LIVE count (4), never the cached
        // transfers_count masquerade (7) or the ever-minted total (9).
        assert_eq!(clusters[1].1.spores_count, 4);
    }

    /// Clusters created in the same block sort by id ascending — the tiebreak
    /// the composite pagination cursor requires.
    #[test]
    fn test_build_cluster_responses_breaks_same_block_ties_by_id() {
        let cluster_hi = vec![0x22; 32];
        let cluster_lo = vec![0x11; 32];
        let cached: Vec<CachedAssetEntry> = [&cluster_hi, &cluster_lo]
            .iter()
            .map(|id| CachedAssetEntry {
                id: format!("0x{}", hex::encode(id)),
                asset_type: "object".to_string(),
                standard: "spore".to_string(),
                name: None,
                symbol: None,
                icon_url: None,
                holders_count: 0,
                transfers_count: 1,
                live_count: None,
                activities_count: None,
                transfers_24h: 0,
                decimals: None,
                total_supply: None,
                maximum_supply: None,
                content_type: None,
                content_size: None,
                cluster_id: None,
                cluster_name: None,
                owned_capacity: None,
                owned_knowledge: None,
                composition_tier: None,
                onchain_ratio: None,
                onchain_count: None,
                type_code_hash: None,
                type_hash_type: None,
                type_args: None,
                description: None,
            })
            .collect();

        let mut spore_map = HashMap::new();
        for id in [&cluster_hi, &cluster_lo] {
            spore_map.insert(
                id.clone(),
                ckbadger_store::ObjectEntry {
                    unread: None,
                    standard: ckbadger_store::ObjectStandard::SporeCluster,
                    collection_id: None,
                    token_id: None,
                    owner_lock_hash: None,
                    name: None,
                    description: None,
                    is_live: true,
                    created_at_block: 500,
                    created_at_tx: vec![0xAA; 32],
                    extra: ckbadger_store::ObjectExtra::SporeCluster,
                },
            );
        }

        let err = build_cluster_responses_from_cached_entries(
            cached.clone(),
            &spore_map,
            &HashMap::new(),
        )
        .unwrap_err();
        assert_eq!(err.0, axum::http::StatusCode::INTERNAL_SERVER_ERROR);
        assert!(
            err.1 .0.message.contains("missing ClusterAggregate"),
            "{}",
            err.1 .0.message
        );

        let mut cluster_agg_map = HashMap::new();
        for id in [&cluster_hi, &cluster_lo] {
            cluster_agg_map.insert(id.clone(), ckbadger_store::ClusterAggregate::default());
        }
        let clusters =
            build_cluster_responses_from_cached_entries(cached, &spore_map, &cluster_agg_map)
                .unwrap();
        assert_eq!(clusters.len(), 2);
        assert_eq!(clusters[0].0, cluster_lo);
        assert_eq!(clusters[1].0, cluster_hi);
    }

    #[test]
    fn test_parse_cluster_id_param_rejects_non_32_bytes() {
        for raw in ["0x1234", &"ab".repeat(31), &"ab".repeat(33)] {
            let err = parse_cluster_id_param(raw).unwrap_err();
            assert_eq!(err.0, axum::http::StatusCode::BAD_REQUEST, "raw={raw}");
            assert!(err.1 .0.message.contains("cluster ID"), "raw={raw}");
        }
    }

    #[test]
    fn test_parse_cluster_id_param_sole_spores_alias() {
        let result = parse_cluster_id_param("sole-spores").unwrap();
        assert_eq!(result, SOLE_SPORES_SENTINEL_COLLECTION.to_vec());

        let result = parse_cluster_id_param("Sole-Spores").unwrap();
        assert_eq!(result, SOLE_SPORES_SENTINEL_COLLECTION.to_vec());
    }

    #[test]
    fn test_parse_cluster_id_param_hex() {
        let hex_id = "ab".repeat(32);
        let result = parse_cluster_id_param(&hex_id).unwrap();
        assert_eq!(result, vec![0xab; 32]);

        let hex_id_0x = format!("0x{}", "cd".repeat(32));
        let result = parse_cluster_id_param(&hex_id_0x).unwrap();
        assert_eq!(result, vec![0xcd; 32]);
    }

    #[test]
    fn test_is_sole_spores_sentinel() {
        assert!(is_sole_spores_sentinel(&SOLE_SPORES_SENTINEL_COLLECTION));
        assert!(!is_sole_spores_sentinel(&[0xab; 32]));
    }
}
