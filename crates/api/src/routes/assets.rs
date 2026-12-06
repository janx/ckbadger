use axum::{
    extract::{Path, Query, State},
    routing::get,
    Json, Router,
};
use ckb_types::U256;
use ckbadger_common::TokenBalance;
use ckbadger_store::{
    types::{
        identity_alias, identity_sentinel_for, identity_sentinel_standard, IdentityStandard,
        MnftCollectionAggregate, ObjectCollectionActivityEntry,
    },
    CkbadgerStore, ItemById,
};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use super::statistics::StackedAreaChartResponse;
use crate::cache::InMemoryCache;
use crate::response::{
    default_limit, ok, ApiError, ApiResult, ApiRouteError, CollectionHoldersPage,
    CursorPaginatedResponse,
};
use crate::utils::hash::parse_fixed_hex;
use crate::utils::{
    apply_owned_capacity_delta, date_keys_inclusive, parse_asset_id_max32, parse_block_tx_cursor,
    parse_chart_date_range, parse_hash32, resolve_collection_standard,
    resolve_object_collection_composition_tier_override, resolve_object_collection_name,
    HASH32_LEN,
};
use crate::warmup::{AssetCacheAnchor, CachedAssetEntry};
use crate::AppState;

fn is_identity_sentinel(collection_id: &[u8]) -> bool {
    identity_sentinel_standard(collection_id).is_some()
}

/// Which store a collection's aggregate — and therefore its item rows — comes
/// from. Resolved once by [`get_collection_aggregate`] so callers never have
/// to re-derive the collection type from the normalised aggregate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ObjectCollectionSource {
    /// `CF_IDENTITY_AGG` (.bit / bit-cell / did:ckb sentinels).
    Identity,
    /// `CF_MNFT_COLLECTION_AGG` (mNFT classes).
    Mnft,
    /// `CF_CLUSTER_AGG` (Spore/DOB clusters).
    SporeCluster,
}

/// Read-only common counts. Activity counts deliberately live outside this
/// projection: Spore clusters have canonical activity rows, not a stored count.
#[derive(Default)]
pub(crate) struct CollectionAggregate {
    name: Option<String>,
    standard: ckbadger_store::ObjectStandard,
    total_count: i64,
    live_count: i64,
    holders_count: i64,
    btc_ckb_count: i64,
    pure_ckb_count: i64,
    decentralized_mixture_count: i64,
    centralized_mixture_count: i64,
    unknown_count: i64,
    /// Items of the collection at their last readable state (the
    /// aggregate's `unread_count`, store layout 15).
    unread_count: i64,
}

impl From<MnftCollectionAggregate> for CollectionAggregate {
    fn from(agg: MnftCollectionAggregate) -> Self {
        Self {
            name: agg.name,
            standard: agg.standard,
            total_count: agg.total_count,
            live_count: agg.live_count,
            holders_count: agg.holders_count,
            btc_ckb_count: agg.btc_ckb_count,
            pure_ckb_count: agg.pure_ckb_count,
            decentralized_mixture_count: agg.decentralized_mixture_count,
            centralized_mixture_count: agg.centralized_mixture_count,
            unknown_count: agg.unknown_count,
            unread_count: agg.unread_count,
        }
    }
}

/// The owning source of a count, never a synthetic zero for unavailable data.
enum CollectionActivityCount {
    Persisted(i64),
    /// A Spore cluster: the indexer-derived `object_collection_activity_count`.
    Derived,
}

pub(super) struct ResolvedCollection {
    pub(super) source: ObjectCollectionSource,
    aggregate: CollectionAggregate,
    activities: CollectionActivityCount,
    /// A cluster's own row's unread mark (its cell is one the read refuses);
    /// an m-NFT class's is read with its row; an identity collection is no
    /// item.
    cluster_unread: Option<ckbadger_store::UnreadMark>,
}

impl ResolvedCollection {
    /// The collection's one activity count: detail and the collection feeds'
    /// `total` (persisted for identity / m-NFT, the indexer-derived count for a
    /// Spore cluster — `None`, unknown, until it is derived). Source
    /// discovery, item/holder pages and charts do not pay for it.
    pub(super) fn activities_count(
        &self,
        state: &AppState,
        id: &[u8],
    ) -> Result<Option<i64>, ApiRouteError> {
        let count = match self.activities {
            CollectionActivityCount::Persisted(count) => count,
            CollectionActivityCount::Derived => {
                match derived_collection_activity_count(state.store.as_ref(), id)? {
                    Some(count) => count,
                    None => return Ok(None),
                }
            }
        };
        if count < 0 {
            return Err(ApiError::internal(format!(
                "invalid object collection activities_count: collection_id=0x{}, activities_count={count}",
                hex::encode(id)
            )));
        }
        Ok(Some(count))
    }
}

/// Resolve the owning collection source and its common counts. Spore uses the
/// same existence/invariant checks as its native detail and feed endpoints.
pub(super) fn get_collection_aggregate(
    store: &CkbadgerStore,
    collection_id: &[u8],
) -> anyhow::Result<Option<ResolvedCollection>> {
    if is_identity_sentinel(collection_id) {
        return Ok(store
            .get_identity_collection_aggregate(collection_id)?
            .map(|agg| {
                ResolvedCollection {
                    source: ObjectCollectionSource::Identity,
                    activities: CollectionActivityCount::Persisted(agg.activities_count),
                    aggregate: CollectionAggregate {
                        name: agg.name,
                        // The sentinel owns the display standard; ObjectStandard
                        // does not represent identity standards.
                        standard: ckbadger_store::ObjectStandard::Spore,
                        total_count: agg.total_count,
                        live_count: agg.live_count,
                        holders_count: agg.holders_count,
                        unread_count: agg.unread_count,
                        ..Default::default()
                    },
                    cluster_unread: None,
                }
            }));
    }
    if let Some(agg) = store.get_mnft_collection_aggregate(collection_id)? {
        return Ok(Some(ResolvedCollection {
            source: ObjectCollectionSource::Mnft,
            activities: CollectionActivityCount::Persisted(agg.activities_count),
            aggregate: agg.into(),
            cluster_unread: None,
        }));
    }
    // A Spore cluster (and Sole Spores) is named by 32 bytes; an id of an
    // m-NFT class's width that names no class names nothing.
    if collection_id.len() != HASH32_LEN {
        return Ok(None);
    }
    let Some((entry, cluster)) = super::spore::resolve_cluster(store, collection_id)? else {
        return Ok(None);
    };
    let cluster_unread = entry.as_ref().and_then(|entry| entry.unread);
    let aggregate = match cluster {
        Some(cluster) => CollectionAggregate {
            name: cluster.name,
            standard: ckbadger_store::ObjectStandard::Spore,
            total_count: cluster.total_count,
            live_count: cluster.live_count,
            holders_count: cluster.owner_count,
            btc_ckb_count: cluster.btc_ckb_count,
            pure_ckb_count: cluster.pure_ckb_count,
            decentralized_mixture_count: cluster.decentralized_mixture_count,
            centralized_mixture_count: cluster.centralized_mixture_count,
            unknown_count: cluster.unknown_count,
            unread_count: cluster.unread_count,
        },
        // resolve_cluster proved there are no indexed members and that the
        // cluster exists (metadata or the virtual Sole Spores collection).
        None => CollectionAggregate {
            name: entry.and_then(|entry| entry.name),
            standard: ckbadger_store::ObjectStandard::Spore,
            ..Default::default()
        },
    };
    Ok(Some(ResolvedCollection {
        source: ObjectCollectionSource::SporeCluster,
        aggregate,
        activities: CollectionActivityCount::Derived,
        cluster_unread,
    }))
}

/// Object/identity daily rows share CF_STATS_MNFT; Spore clusters use their
/// own CF_STATS_SPORE family. Keep the detail and chart on the same source.
fn collection_capacity_deltas(
    store: &CkbadgerStore,
    collection_id: &[u8],
    source: ObjectCollectionSource,
    from_date: Option<u32>,
    to_date: Option<u32>,
) -> anyhow::Result<Vec<(u32, i128, i128)>> {
    match source {
        ObjectCollectionSource::Identity | ObjectCollectionSource::Mnft => store
            .list_mnft_daily_deltas_in_range(collection_id, from_date, to_date)
            .map(|rows| {
                rows.into_iter()
                    .map(|(date, delta)| {
                        (
                            date,
                            delta.owned_capacity_delta,
                            delta.owned_knowledge_delta,
                        )
                    })
                    .collect()
            }),
        ObjectCollectionSource::SporeCluster => store
            .list_cluster_daily_deltas_in_range(collection_id, from_date, to_date)
            .map(|rows| {
                rows.into_iter()
                    .map(|(date, delta)| {
                        (
                            date,
                            delta.owned_capacity_delta,
                            delta.owned_knowledge_delta,
                        )
                    })
                    .collect()
            }),
    }
}

const NFT_HOLDER_LIST_CACHE_TTL: Duration = Duration::from_secs(30);

type CellOutpoint = (Vec<u8>, i16);
pub(super) type LiveItemOutpoints = HashMap<Vec<u8>, CellOutpoint>;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/assets", get(list_assets))
        .route("/assets/summary", get(super::asset_summary::get))
        .route(
            "/assets/objects/items/{object_id}",
            get(get_object_item_detail),
        )
        .route(
            "/assets/objects/items/{object_id}/activities",
            get(list_mnft_item_activities),
        )
        .route(
            "/assets/objects/{collection_id}",
            get(get_object_collection),
        )
        .route(
            "/assets/objects/{collection_id}/items",
            get(list_object_collection_items),
        )
        .route(
            "/assets/objects/{collection_id}/holders",
            get(list_object_collection_holders),
        )
        .route(
            "/assets/objects/{collection_id}/activities",
            get(list_object_collection_activities),
        )
        .route(
            "/assets/objects/{collection_id}/charts/capacity-history",
            get(get_object_collection_capacity_chart),
        )
        .route(
            "/assets/objects/{collection_id}/insights",
            get(get_object_collection_insights),
        )
}

#[derive(Debug, Deserialize)]
pub struct ListParams {
    #[serde(default = "default_limit")]
    limit: i64,
    #[serde(rename = "type")]
    asset_type: Option<AssetFilterType>,
    standard: Option<String>,
    cursor: Option<String>,
    search: Option<String>,
    #[serde(default = "default_asset_sort_key")]
    sort_key: AssetSortKey,
    #[serde(default = "default_sort_direction")]
    sort_direction: SortDirection,
    composition_tier: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ChartRangeParams {
    from: Option<String>,
    to: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ObjectItemsParams {
    #[serde(default = "default_limit")]
    pub(crate) limit: i64,
    pub(crate) cursor: Option<String>,
    pub(crate) search: Option<String>,
    pub(crate) status: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct MnftItemActivitiesParams {
    #[serde(default = "default_limit")]
    pub(crate) limit: i64,
    pub(crate) cursor: Option<String>,
    pub(crate) action: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CollectionHoldersParams {
    #[serde(default = "default_limit")]
    limit: i64,
    cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CollectionActivitiesParams {
    #[serde(default = "default_limit")]
    pub(crate) limit: i64,
    pub(crate) cursor: Option<String>,
    pub(crate) action: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum AssetFilterType {
    Token,
    Object,
    Identity,
}

/// The words of `sort_key` (docs/API.md): each variant's snake case, written with an underscore at
/// every word as its fields are. serde's `snake_case` does not break before a digit, so the
/// 24 h activity sort is named here: it was `transfers24h`, and the Inventory's request,
/// `transfers_24h`, was a 400 (lane L3, fix round 2). One word each, no second spelling.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum AssetSortKey {
    Name,
    Type,
    Supply,
    #[serde(rename = "transfers_24h")]
    Transfers24h,
    Holders,
    Transfers,
    Used,
    Capacity,
    OnchainRatio,
    HMultiplier,
}

fn default_asset_sort_key() -> AssetSortKey {
    AssetSortKey::Capacity
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SortDirection {
    Asc,
    Desc,
}

fn default_sort_direction() -> SortDirection {
    SortDirection::Desc
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NftItemStatusFilter {
    All,
    Live,
    Recycled,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetResponse {
    pub id: String,
    pub asset_type: String,
    pub standard: String,
    pub name: Option<String>,
    pub symbol: Option<String>,
    pub icon_url: Option<String>,
    pub published: bool,
    pub famous: bool,
    pub tags: Option<Vec<String>>,
    pub holders_count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transfers_count: Option<i64>,
    pub live_count: Option<i64>,
    pub activities_count: Option<i64>,
    pub transfers_24h: i64,
    pub decimals: Option<i16>,
    pub total_supply: Option<String>,
    pub content_type: Option<String>,
    pub content_size: Option<i32>,
    pub cluster_id: Option<String>,
    pub cluster_name: Option<String>,
    pub owned_capacity: Option<String>,
    pub owned_knowledge: Option<String>,
    pub composition_tier: Option<String>,
    pub onchain_ratio: Option<String>,
    pub onchain_count: Option<i64>,
    pub h_multiplier: Option<String>,
}

/// The block an asset list page was read at.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetListAnchor {
    pub block_number: i64,
    pub block_hash: String,
}

/// One page of `/assets`.
///
/// The rows come from the snapshot the warmup built, not from the store view
/// of the request, so the page names the block that snapshot was read at:
/// a row's counts are that block's, and an asset's own endpoints, which read
/// the store, can already answer a block later.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetListResponse {
    #[serde(flatten)]
    pub page: CursorPaginatedResponse<AssetResponse>,
    /// `null` when the tip moved while the snapshot was built (its rows then
    /// span more than one block), when the token and object snapshots of an
    /// unfiltered page stand at different blocks, or on a store with no block.
    pub anchor: Option<AssetListAnchor>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionCompositionResponse {
    pub tier: String,
    pub onchain_count: i64,
    pub pure_ckb_count: i64,
    pub decentralized_mixture_count: i64,
    pub centralized_mixture_count: i64,
    pub unknown_count: i64,
    pub onchain_ratio: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NftCollectionDetailResponse {
    pub collection_id: String,
    pub standard: String,
    pub name: Option<String>,
    pub total_count: i64,
    pub live_count: i64,
    pub holders_count: i64,
    /// `null` while a Spore cluster's count is still being derived.
    pub activities_count: Option<i64>,
    pub owned_capacity: Option<String>,
    pub owned_knowledge: Option<String>,
    pub composition: CollectionCompositionResponse,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class_detail: Option<MnftClassSummaryResponse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issuer_detail: Option<MnftIssuerSummaryResponse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at_block: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_lock_hash: Option<String>,
    /// The collection's items at their last readable state (its aggregate's
    /// `unread_count`, store layout 15): counted in `live_count` as the read
    /// left them.
    pub unread_count: i64,
    /// The collection's own unread mark, when the collection is an item (a
    /// cluster, an m-NFT class) whose cell a transaction made one the read
    /// refuses (`utils::unread::mark_response`); `null` otherwise.
    pub unread: Option<crate::utils::unread::UnreadMarkResponse>,
}

/// An item's row as a collection's list and an item's detail describe it: the
/// parts of [`CollectionItemResponse`] its builders fill; the time of its
/// creating block is added once, for the whole page, by
/// [`with_created_block_timestamps`].
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionItemRow {
    pub nft_id: String,
    /// The item's name. An m-NFT token has none of its own: its row carries
    /// its class's on-chain name, read with `token_index` ("Santa Claus #0").
    pub name: Option<String>,
    pub standard: String,
    /// The owner's full lock hash. For `.cell` it is the lock the owner's
    /// 20-byte prefix resolves to, `None` when no indexed lock has that prefix.
    pub owner_lock_hash: Option<String>,
    /// The owner lock's address (the site's one lock → address encoder;
    /// every lock has one); `None` only when there is no `owner_lock_hash` or
    /// the owner lock's script is not indexed.
    pub owner_address: Option<String>,
    /// `.cell` only: the 20-byte owner prefix its data names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_hash_prefix: Option<String>,
    /// did:ckb rows and detail only: the item's DID (`did:ckb:<base32>`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub did: Option<String>,
    pub is_live: bool,
    pub created_at_block: i64,
    pub expired_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registered_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u8>,
    pub tx_hash: Option<String>,
    pub output_index: Option<i16>,
    /// m-NFT rows only: the token's index within its class (OB-K3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_index: Option<u32>,
    /// The item's unread mark (`utils::unread`): a transaction made its cell
    /// one the read refuses, and the row is the last state it read; it then
    /// has no live cell the read reads (`tx_hash`, `output_index` null where
    /// they name the live cell). A list row's carries the block and
    /// position; an item's detail adds the transaction and the cells.
    pub unread: Option<crate::utils::unread::UnreadMarkResponse>,
}

/// An item row with the time of the block that created it (polish lane L,
/// 6.3: a reader asks "when", and a height does not say it):
/// `created_block_timestamp`, the header timestamp of `created_at_block`, in
/// ms as a decimal string, the form a cell version's `timestamp` takes. Named
/// for what it is: a cell's `created_timestamp` is RFC 3339, another form, so
/// this one does not share its name. Never null: every item has a creating
/// block, and that block a header.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionItemResponse {
    #[serde(flatten)]
    pub item: CollectionItemRow,
    pub created_block_timestamp: String,
}

/// Item rows with their creating block's time: ONE batched header read for
/// the rows, in the request's pinned view (the store's reads in a handler
/// are), never one read per row. A creating block with no header is a
/// broken index, an internal error naming the item and the block.
pub(crate) fn with_created_block_timestamps(
    store: &CkbadgerStore,
    rows: Vec<CollectionItemRow>,
) -> Result<Vec<CollectionItemResponse>, ApiRouteError> {
    let mut blocks: Vec<i64> = rows.iter().map(|row| row.created_at_block).collect();
    blocks.sort_unstable();
    blocks.dedup();
    let headers = store
        .get_block_headers_batch(&blocks)
        .map_err(|e| ApiError::internal(format!("collection item creating headers: {e:#}")))?;
    rows.into_iter()
        .map(|item| {
            let header = headers.get(&item.created_at_block).ok_or_else(|| {
                ApiError::internal(format!(
                    "collection item {} created at block {} has no header",
                    item.nft_id, item.created_at_block
                ))
            })?;
            Ok(CollectionItemResponse {
                created_block_timestamp: header.timestamp.to_string(),
                item,
            })
        })
        .collect()
}

/// One item row with its creating block's time (an item's detail): the same
/// read as a page's, of one header.
pub(crate) fn with_created_block_timestamp(
    store: &CkbadgerStore,
    item: CollectionItemRow,
) -> Result<CollectionItemResponse, ApiRouteError> {
    let mut one = with_created_block_timestamps(store, vec![item])?;
    Ok(one.remove(0))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MnftClassSummaryResponse {
    pub class_id: String,
    pub issuer_id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub renderer: Option<String>,
    pub total: u32,
    pub issued: u32,
    pub configure: u8,
    pub permissions: super::asset_protocol::MnftPermissions,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MnftIssuerSummaryResponse {
    pub issuer_id: String,
    pub name: Option<String>,
    pub class_count: u32,
    pub set_count: u32,
    pub info_hex: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MnftLifecycleEventResponse {
    pub event: String,
    pub block_number: Option<i64>,
    pub tx_hash: Option<String>,
    pub output_index: Option<i16>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MnftItemDetailResponse {
    pub created_at_tx: String,
    /// The owner lock's address (every lock has one); `None` only when the
    /// token names no owner lock or that lock's script is not indexed.
    pub owner_address: Option<String>,
    pub nft_id: String,
    pub standard: String,
    pub is_live: bool,
    pub owner_lock_hash: Option<String>,
    pub created_at_block: i64,
    pub token_index: u32,
    pub characteristic_hex: String,
    pub configure: u8,
    pub permissions: super::asset_protocol::MnftPermissions,
    pub claimed: bool,
    pub locked: bool,
    pub state: u8,
    pub tx_hash: Option<String>,
    pub output_index: Option<i16>,
    pub class: MnftClassSummaryResponse,
    /// The class's issuer, `None` when the index holds no m-NFT issuer row
    /// of its id: the class contract takes any input whose type script HASH
    /// starts with the class args' 20 bytes (`check_issuer_id`), so a class
    /// can be issued from a cell under anyone's own type script, which is no
    /// m-NFT issuer here (re-sync round C, round 2, R1).
    pub issuer: Option<MnftIssuerSummaryResponse>,
    pub lifecycle: Vec<MnftLifecycleEventResponse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composition: Option<CollectionCompositionResponse>,
    /// The token's unread mark (`utils::unread::mark_response`): a
    /// transaction made its cell one the read refuses, and the fields above
    /// are the last state it read; it then has no live cell the read reads
    /// (`tx_hash`, `output_index` null). `null` otherwise.
    pub unread: Option<crate::utils::unread::UnreadMarkResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MnftItemActivityResponse {
    pub tx_hash: String,
    pub block_number: i64,
    pub tx_index: i32,
    pub timestamp: String,
    pub actions: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionHolderResponse {
    /// `None` when the chain only gave a 20-byte prefix that resolves to no
    /// known lock — a holder the API can name but not address.
    pub lock_script_hash: Option<String>,
    /// Set only for collections whose chain-level owner is a 20-byte lock-hash
    /// prefix (`.cell`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_hash_prefix: Option<String>,
    /// The holder lock's address (every lock has one); `None` only when its
    /// script is not indexed or its prefix resolves to no known lock.
    pub address: Option<String>,
    /// The holder lock's code hash; `None` when its script is not indexed.
    pub lock_code_hash: Option<String>,
    /// The holder lock's hash type beside its code hash (the pair names the
    /// lock: lane rd/api-lock-names); `None` when its script is not indexed.
    pub lock_hash_type: Option<String>,
    /// The name of the code the lock's pair runs (OB-C7; `utils::ScriptNamer`,
    /// the one rule); `None` when it runs no registered family's code —
    /// never a label guessed from the args, never a name across hash kinds.
    pub lock_kind: Option<String>,
    /// The lock's hash type where its named pair is not the registry's
    /// reference for its code (`utils::ScriptName::by`), written beside the
    /// name; `None` otherwise.
    pub lock_kind_by: Option<String>,
    pub item_count: i64,
}

/// A holder's or object owner's lock as one row shows it: its address, its
/// pair (code hash, hash type) and the name of the code the pair runs.
pub(super) struct OwnerLock {
    /// The lock's address (`encode_lock_address`): every lock has one.
    pub(super) address: String,
    pub(super) lock_code_hash: String,
    pub(super) lock_hash_type: String,
    pub(super) lock_kind: Option<String>,
    pub(super) lock_kind_by: Option<String>,
}

/// The name of a lock script (`code_hash`, `hash_type`): the one rule
/// (`utils::ScriptNamer`, the code the pair runs) every route reads. `None`
/// when it runs no registered family's code.
pub(super) fn lock_kind(
    names: &mut crate::utils::ScriptNamer<'_>,
    code_hash: &[u8],
    hash_type: i16,
) -> Result<Option<crate::utils::ScriptName>, ApiRouteError> {
    names.name_stored(code_hash, hash_type).map_err(|e| {
        ApiError::internal(format!(
            "lock 0x{} by hash type {hash_type} name: {e:#}",
            hex::encode(code_hash)
        ))
    })
}

/// A lock's hash type as the API writes it (`data`, `type`, `data1`,
/// `data2`); a stored value CKB does not define is an error, named.
pub(super) fn lock_hash_type_label(
    code_hash: &[u8],
    hash_type: i16,
) -> Result<String, ApiRouteError> {
    crate::utils::script_hash_type(code_hash, hash_type)
        .ok()
        .and_then(crate::utils::hash_type_to_string)
        .map(str::to_string)
        .ok_or_else(|| {
            ApiError::internal(format!(
                "lock 0x{} has hash type {hash_type}, not a CKB hash type",
                hex::encode(code_hash)
            ))
        })
}

/// [`OwnerLock`] of `lock_hash` from one `CF_LOCK_SCRIPTS` read; `None` when
/// the lock's script is not indexed.
pub(super) fn owner_lock(
    store: &CkbadgerStore,
    names: &mut crate::utils::ScriptNamer<'_>,
    lock_hash: &[u8],
    network: &str,
) -> Result<Option<OwnerLock>, ApiRouteError> {
    let Some(resolved) = crate::utils::address::resolve_lock_address(store, lock_hash, network)
        .map_err(|e| {
            ApiError::internal(format!(
                "owner lock 0x{} address: {e:#}",
                hex::encode(lock_hash)
            ))
        })?
    else {
        return Ok(None);
    };
    let name = lock_kind(names, &resolved.entry.code_hash, resolved.entry.hash_type)?;
    Ok(Some(OwnerLock {
        lock_kind_by: name.as_ref().and_then(|name| name.by()),
        lock_kind: name.map(|name| name.name),
        lock_hash_type: lock_hash_type_label(&resolved.entry.code_hash, resolved.entry.hash_type)?,
        lock_code_hash: format!("0x{}", hex::encode(&resolved.entry.code_hash)),
        address: resolved.address,
    }))
}

/// The wire holder row of a holder named by its full lock hash.
pub(super) fn holder_row(
    store: &CkbadgerStore,
    names: &mut crate::utils::ScriptNamer<'_>,
    lock_hash: &[u8],
    item_count: i64,
    network: &str,
) -> Result<CollectionHolderResponse, ApiRouteError> {
    let owner = owner_lock(store, names, lock_hash, network)?;
    Ok(CollectionHolderResponse {
        lock_script_hash: Some(format!("0x{}", hex::encode(lock_hash))),
        owner_hash_prefix: None,
        address: owner.as_ref().map(|owner| owner.address.clone()),
        lock_code_hash: owner.as_ref().map(|owner| owner.lock_code_hash.clone()),
        lock_hash_type: owner.as_ref().map(|owner| owner.lock_hash_type.clone()),
        lock_kind_by: owner.as_ref().and_then(|owner| owner.lock_kind_by.clone()),
        lock_kind: owner.and_then(|owner| owner.lock_kind),
        item_count,
    })
}

/// The address of `lock_hash`, through the site's one lock → address
/// encoder; `None` when the lock's script is not indexed.
pub(super) fn lock_address(
    store: &CkbadgerStore,
    lock_hash: &[u8],
    network: &str,
) -> Result<Option<String>, ApiRouteError> {
    Ok(
        crate::utils::address::resolve_lock_address(store, lock_hash, network)
            .map_err(|e| {
                ApiError::internal(format!(
                    "owner lock 0x{} address: {e:#}",
                    hex::encode(lock_hash)
                ))
            })?
            .map(|resolved| resolved.address),
    )
}

/// `(ownerLockHash, ownerAddress)` of a collection item whose entry names its
/// owner's full lock hash.
pub(super) fn item_owner(
    store: &CkbadgerStore,
    owner_lock_hash: Option<&[u8]>,
    network: &str,
) -> Result<(Option<String>, Option<String>), ApiRouteError> {
    match owner_lock_hash {
        None => Ok((None, None)),
        Some(lock_hash) => Ok((
            Some(format!("0x{}", hex::encode(lock_hash))),
            lock_address(store, lock_hash, network)?,
        )),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionActivityResponse {
    pub tx_hash: String,
    pub block_number: i64,
    pub tx_index: i32,
    pub timestamp: String,
    /// The block's indexed running-maximum chain time (ms): the clock whose
    /// UTC+8 day files this row in the collection's daily counts and weekly
    /// calendar (the raw `timestamp` can fall a day earlier).
    pub chain_time: String,
    pub actions: Vec<String>,
}

/// The wire rows of one page of a collection's activity rows: each row's
/// actions and its block's chain time, from the headers the page's completion
/// read (`CollectionActivityPage`; no header read here). The one projection of
/// the object and identity collection `/activities` lists.
pub(crate) fn collection_activity_responses(
    rows: Vec<(i64, i32, ObjectCollectionActivityEntry)>,
    headers: &HashMap<i64, ckbadger_store::CachedBlockHeader>,
) -> anyhow::Result<Vec<CollectionActivityResponse>> {
    rows.into_iter()
        .map(|(block_number, tx_index, entry)| {
            let header = headers.get(&block_number).ok_or_else(|| {
                anyhow::anyhow!(
                    "collection activity row of block {block_number} (tx=0x{}) has no header",
                    hex::encode(&entry.tx_hash)
                )
            })?;
            let actions = entry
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
            Ok(CollectionActivityResponse {
                tx_hash: format!("0x{}", hex::encode(&entry.tx_hash)),
                block_number,
                tx_index,
                timestamp: entry.timestamp_ms.to_string(),
                chain_time: header.chain_time_ms.to_string(),
                actions,
            })
        })
        .collect()
}

async fn list_assets(
    State(state): State<Arc<AppState>>,
    Query(params): Query<ListParams>,
) -> ApiResult<AssetListResponse> {
    let limit = params.limit.clamp(1, 100);

    let search_lower = params.search.as_ref().map(|s| s.to_lowercase());
    let filter_type = params.asset_type;
    let filter_standard = normalize_assets_standard(params.standard.as_deref());
    let filter_composition_tier =
        normalize_assets_composition_tier(params.composition_tier.as_deref())?;

    let request = CachedAssetsRequest {
        standard: filter_standard.as_deref(),
        composition_tier: filter_composition_tier.as_deref(),
        search: search_lower.as_deref(),
        limit,
        cursor: params.cursor.as_deref(),
        sort_key: params.sort_key,
        sort_direction: params.sort_direction,
    };

    let (total, rows, anchor) = fetch_assets_cached(&state, filter_type, request)?;

    let has_more = rows.len() as i64 > limit;
    let rows: Vec<_> = rows.into_iter().take(limit as usize).collect();

    let next_cursor = if has_more {
        rows.last().map(|r| format!("{}:{}", r.asset_type, r.id))
    } else {
        None
    };

    ok(AssetListResponse {
        page: CursorPaginatedResponse::new(rows, total, limit, next_cursor),
        anchor: anchor.map(|anchor| AssetListAnchor {
            block_number: anchor.block_number,
            block_hash: format!("0x{}", hex::encode(anchor.block_hash)),
        }),
    })
}

/// Read from in-memory cache, apply search filter + cursor-based pagination.
/// Returns an explicit error when cache is unavailable.
struct CachedAssetsRequest<'a> {
    standard: Option<&'a str>,
    composition_tier: Option<&'a str>,
    search: Option<&'a str>,
    limit: i64,
    cursor: Option<&'a str>,
    sort_key: AssetSortKey,
    sort_direction: SortDirection,
}

/// The matching rows (one more than the page, to tell whether more follow),
/// their total, and the block the snapshot they come from was built at.
type CachedAssetsPage = (i64, Vec<AssetResponse>, Option<AssetCacheAnchor>);

fn fetch_assets_cached(
    state: &Arc<AppState>,
    filter_type: Option<AssetFilterType>,
    request: CachedAssetsRequest<'_>,
) -> Result<CachedAssetsPage, (axum::http::StatusCode, Json<ApiError>)> {
    let load_tokens = || {
        state.load_token_snapshot().ok_or_else(|| {
            state.asset_cache_unavailable("token asset cache unavailable; warmup in progress")
        })
    };
    let load_objects = || {
        state.load_object_snapshot().ok_or_else(|| {
            state.asset_cache_unavailable("object cache unavailable; warmup in progress")
        })
    };

    // Collect from cache based on type filter.
    // Frontend uses "object" and "identity".
    let (mut all_cached, anchor): (Vec<CachedAssetEntry>, Option<AssetCacheAnchor>) =
        match filter_type {
            Some(AssetFilterType::Token) => {
                let tokens = load_tokens()?;
                (tokens.entries, tokens.anchor)
            }
            Some(AssetFilterType::Object) => {
                let mut objects = load_objects()?;
                objects.entries.retain(|e| e.asset_type == "object");
                (objects.entries, objects.anchor)
            }
            Some(AssetFilterType::Identity) => {
                let mut objects = load_objects()?;
                objects.entries.retain(|e| e.asset_type == "identity");
                (objects.entries, objects.anchor)
            }
            None => {
                let tokens = load_tokens()?;
                let objects = load_objects()?;
                // The two snapshots are replaced one after the other; a page
                // of both names a block only when both stand at it.
                let anchor = tokens.shared_anchor(&objects);
                let mut all = tokens.entries;
                all.extend(objects.entries);
                (all, anchor)
            }
        };

    if let Some(standard_filter) = request.standard {
        all_cached.retain(|entry| entry.standard.eq_ignore_ascii_case(standard_filter));
    }
    if let Some(composition_tier_filter) = request.composition_tier {
        all_cached.retain(|entry| {
            if entry.asset_type == "token" {
                return false;
            }
            let Some(tier) = entry.composition_tier.as_deref() else {
                return false;
            };
            tier == composition_tier_filter
        });
    }

    // Apply search filter
    if let Some(s) = request.search {
        all_cached.retain(|entry| {
            let name_match = entry
                .name
                .as_ref()
                .map(|n| n.to_lowercase().contains(s))
                .unwrap_or(false);
            let symbol_match = entry
                .symbol
                .as_ref()
                .map(|sym| sym.to_lowercase().contains(s))
                .unwrap_or(false);
            name_match || symbol_match
        });
    }

    let total = all_cached.len() as i64;

    if request.sort_key == AssetSortKey::HMultiplier {
        let ratios: Vec<Option<(u128, u128)>> = all_cached
            .iter()
            .map(CachedAssetEntry::h_multiplier_ratio)
            .collect::<anyhow::Result<_>>()
            .map_err(|error| ApiError::internal(error.to_string()))?;
        let mut keyed: Vec<_> = all_cached.into_iter().zip(ratios).collect();
        keyed.sort_by(|(left, left_ratio), (right, right_ratio)| {
            (if left_ratio.is_some() && right_ratio.is_some() {
                apply_direction(
                    compare_h_multiplier_ratios(*left_ratio, *right_ratio),
                    request.sort_direction,
                )
            } else {
                compare_h_multiplier_ratios(*left_ratio, *right_ratio)
            })
            .then_with(|| asset_display_name(left).cmp(&asset_display_name(right)))
            .then_with(|| left.asset_type.cmp(&right.asset_type))
            .then_with(|| left.id.cmp(&right.id))
        });
        all_cached = keyed.into_iter().map(|(entry, _)| entry).collect();
    } else {
        all_cached
            .sort_by(|a, b| compare_asset_entries(a, b, request.sort_key, request.sort_direction));
    }

    // Apply cursor-based pagination: skip items up to and including the cursor
    // item. A cursor that names no row in this result set is an error, not a
    // silent restart at page 1 — the row it named is gone (or the filters
    // changed under it), and re-serving page 1 would hand the client rows it
    // has already seen and never terminate. This is the same answer `/tokens`
    // gives for its own missing-row cursor.
    if let Some((c_type, c_id)) = parse_optional_asset_cursor(request.cursor)? {
        let pos = all_cached
            .iter()
            .position(|e| e.id == c_id && e.asset_type == c_type)
            .ok_or_else(|| {
                ApiError::bad_request(format!(
                    "Invalid asset cursor: {c_type}:{c_id} names no asset in this result set; \
                     drop the cursor to restart from the first page"
                ))
            })?;
        all_cached = all_cached.split_off(pos + 1);
    }

    all_cached.truncate((request.limit + 1) as usize);

    let assets: Vec<AssetResponse> = all_cached
        .into_iter()
        .map(|e| {
            e.to_asset_response()
                .map_err(|error| ApiError::internal(error.to_string()))
        })
        .collect::<Result<Vec<_>, ApiRouteError>>()?;

    Ok((total, assets, anchor))
}

fn normalize_assets_standard(value: Option<&str>) -> Option<String> {
    value.and_then(|raw| {
        let trimmed = raw.trim().to_ascii_lowercase();
        if trimmed.is_empty() {
            None
        } else if trimmed == "did:ckb" {
            Some("did_ckb".to_string())
        } else {
            Some(trimmed)
        }
    })
}

fn normalize_assets_composition_tier(
    value: Option<&str>,
) -> Result<Option<String>, (axum::http::StatusCode, Json<ApiError>)> {
    let Some(raw) = value else {
        return Ok(None);
    };
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Ok(None);
    }
    match normalized.as_str() {
        "pure_ckb"
        | "btc_ckb"
        | "decentralized_mixture"
        | "centralized_mixture"
        | "decode_pending"
        | "unknown" => Ok(Some(normalized)),
        _ => Err(ApiError::bad_request(
            "Invalid composition_tier. Expected one of: pure_ckb, btc_ckb, decentralized_mixture, centralized_mixture, unknown, decode_pending",
        )),
    }
}

/// Parse an `"<asset_type>:<id>"` `/assets` pagination cursor.
///
/// Returns `Result`, not `Option`. The `Option` form combined with the caller's
/// nested `if let Some(..)` made an unparseable cursor indistinguishable from
/// "no cursor", so `?cursor=zzzz` answered 200 with page 1 again and a client
/// resending its corrupted cursor paged forever on the first page — while
/// `/tokens?cursor=zzzz` correctly answered 400. This is the same shape
/// `parse_cell_cursor` and `parse_by_script_cursor` were converted away from;
/// `/assets` was the one that got missed.
///
/// The three asset types are the complete set `warmup` can emit (`token`, and
/// `object`/`identity` split by collection standard), so an unknown type is a
/// corrupt cursor rather than a forward-compatible one.
///
/// Splitting on the *first* colon only is load-bearing: identity ids such as
/// `did:ckb` contain one.
fn parse_asset_cursor(cursor: &str) -> Result<(&'static str, &str), ApiRouteError> {
    let invalid = |detail: String| {
        ApiError::bad_request(format!(
            "Invalid asset cursor: expected \"<token|object|identity>:<id>\", {detail}"
        ))
    };

    let (asset_type, id) = cursor
        .split_once(':')
        .ok_or_else(|| invalid(format!("got {cursor:?}")))?;

    let asset_type = match asset_type {
        "token" => "token",
        "object" => "object",
        "identity" => "identity",
        other => return Err(invalid(format!("got an unknown asset type {other:?}"))),
    };
    if id.is_empty() {
        return Err(invalid(format!("got an empty id in {cursor:?}")));
    }

    Ok((asset_type, id))
}

/// Parse an optional `/assets` cursor.
///
/// Same contract as the cursors in [`crate::utils::params`]: absent and empty
/// both mean page 1, present-but-malformed is an error.
fn parse_optional_asset_cursor(
    cursor: Option<&str>,
) -> Result<Option<(&'static str, &str)>, ApiRouteError> {
    match cursor {
        None | Some("") => Ok(None),
        Some(cursor) => Ok(Some(parse_asset_cursor(cursor)?)),
    }
}

fn apply_direction(ordering: Ordering, direction: SortDirection) -> Ordering {
    match direction {
        SortDirection::Asc => ordering,
        SortDirection::Desc => ordering.reverse(),
    }
}

fn parse_i128_opt(value: Option<&str>) -> Option<i128> {
    value?.parse::<i128>().ok()
}

fn compare_optional_i128(
    left: Option<i128>,
    right: Option<i128>,
    direction: SortDirection,
) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(l), Some(r)) => apply_direction(l.cmp(&r), direction),
    }
}

/// Parse an exact aggregate token balance for the `total_supply` sort column.
fn parse_token_balance_opt(value: Option<&str>) -> Option<TokenBalance> {
    value?.parse::<TokenBalance>().ok()
}

fn compare_optional_token_balance(
    left: Option<TokenBalance>,
    right: Option<TokenBalance>,
    direction: SortDirection,
) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(l), Some(r)) => apply_direction(l.cmp(&r), direction),
    }
}

fn compare_optional_i64(
    left: Option<i64>,
    right: Option<i64>,
    direction: SortDirection,
) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(l), Some(r)) => apply_direction(l.cmp(&r), direction),
    }
}

fn parse_ratio_1e4(value: Option<&str>) -> Option<i64> {
    let raw = value?.trim();
    if raw.is_empty() {
        return None;
    }
    let mut split = raw.split('.');
    let whole = split.next()?.parse::<i64>().ok()?;
    let frac = split.next().unwrap_or("0");
    if split.next().is_some() {
        return None;
    }
    let mut frac_buf = String::with_capacity(4);
    for ch in frac.chars().take(4) {
        if !ch.is_ascii_digit() {
            return None;
        }
        frac_buf.push(ch);
    }
    while frac_buf.len() < 4 {
        frac_buf.push('0');
    }
    let frac_num = frac_buf.parse::<i64>().ok()?;
    whole.checked_mul(10_000)?.checked_add(frac_num)
}

fn format_ratio_4(numerator: i64, denominator: i64) -> anyhow::Result<Option<String>> {
    crate::utils::exact_ratio::format_share_4(numerator, denominator).map_err(anyhow::Error::msg)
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

fn collection_composition_from_aggregate(
    agg: &CollectionAggregate,
    standard: &str,
) -> anyhow::Result<CollectionCompositionResponse> {
    for (field, count) in [
        ("live_count", agg.live_count),
        ("btc_ckb_count", agg.btc_ckb_count),
        ("pure_ckb_count", agg.pure_ckb_count),
        (
            "decentralized_mixture_count",
            agg.decentralized_mixture_count,
        ),
        ("centralized_mixture_count", agg.centralized_mixture_count),
        ("unknown_count", agg.unknown_count),
    ] {
        anyhow::ensure!(
            count >= 0,
            "collection composition {field} is negative: {count}"
        );
    }
    let has_tier_counts = agg.pure_ckb_count > 0
        || agg.btc_ckb_count > 0
        || agg.decentralized_mixture_count > 0
        || agg.centralized_mixture_count > 0;

    if has_tier_counts {
        let total_onchain = agg
            .btc_ckb_count
            .checked_add(agg.pure_ckb_count)
            .ok_or_else(|| anyhow::anyhow!("collection onchain tier count exceeds i64"))?;
        let total = [
            agg.btc_ckb_count,
            agg.pure_ckb_count,
            agg.decentralized_mixture_count,
            agg.centralized_mixture_count,
            agg.unknown_count,
        ]
        .into_iter()
        .try_fold(0_i64, |sum, count| {
            sum.checked_add(count)
                .ok_or_else(|| anyhow::anyhow!("collection tier count exceeds i64"))
        })?;
        Ok(CollectionCompositionResponse {
            tier: resolve_composition_tier(
                agg.btc_ckb_count,
                agg.pure_ckb_count,
                agg.decentralized_mixture_count,
                agg.centralized_mixture_count,
                agg.unknown_count,
            ),
            onchain_count: total_onchain,
            pure_ckb_count: agg.pure_ckb_count,
            decentralized_mixture_count: agg.decentralized_mixture_count,
            centralized_mixture_count: agg.centralized_mixture_count,
            unknown_count: agg.unknown_count,
            onchain_ratio: format_ratio_4(total_onchain, total)?,
        })
    } else {
        // No per-item tier counts available — use standard-level override
        // (e.g. dotbit / did:ckb are known pure_ckb).
        let tier = resolve_object_collection_composition_tier_override(standard)
            .unwrap_or("unknown")
            .to_string();
        let onchain_count = if matches!(tier.as_str(), "btc_ckb" | "pure_ckb") {
            agg.live_count
        } else {
            0
        };
        Ok(CollectionCompositionResponse {
            tier,
            onchain_count,
            pure_ckb_count: 0,
            decentralized_mixture_count: 0,
            centralized_mixture_count: 0,
            unknown_count: if onchain_count > 0 { 0 } else { agg.live_count },
            onchain_ratio: format_ratio_4(onchain_count, agg.live_count)?,
        })
    }
}

fn asset_display_name(entry: &CachedAssetEntry) -> String {
    if entry.asset_type == "token" {
        entry
            .symbol
            .clone()
            .or_else(|| entry.name.clone())
            .unwrap_or_else(|| "Unknown Token".to_string())
    } else {
        entry
            .name
            .clone()
            .unwrap_or_else(|| "Unnamed Collection".to_string())
    }
}

fn compare_h_multiplier_ratios(
    left: Option<(u128, u128)>,
    right: Option<(u128, u128)>,
) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some((left_capacity, left_knowledge)), Some((right_capacity, right_knowledge))) => {
            (U256::from(left_capacity) * U256::from(right_knowledge))
                .cmp(&(U256::from(right_capacity) * U256::from(left_knowledge)))
        }
    }
}

fn compare_asset_entries(
    left: &CachedAssetEntry,
    right: &CachedAssetEntry,
    sort_key: AssetSortKey,
    direction: SortDirection,
) -> Ordering {
    let compared = match sort_key {
        AssetSortKey::Name => apply_direction(
            asset_display_name(left).cmp(&asset_display_name(right)),
            direction,
        ),
        AssetSortKey::Type => apply_direction(left.standard.cmp(&right.standard), direction),
        AssetSortKey::Supply => compare_optional_token_balance(
            parse_token_balance_opt(left.total_supply.as_deref()),
            parse_token_balance_opt(right.total_supply.as_deref()),
            direction,
        ),
        AssetSortKey::Transfers24h => {
            apply_direction(left.transfers_24h.cmp(&right.transfers_24h), direction)
        }
        AssetSortKey::Holders => {
            apply_direction(left.holders_count.cmp(&right.holders_count), direction)
        }
        AssetSortKey::Transfers => {
            apply_direction(left.transfers_count.cmp(&right.transfers_count), direction)
        }
        AssetSortKey::Used => compare_optional_i128(
            parse_i128_opt(left.owned_knowledge.as_deref()),
            parse_i128_opt(right.owned_knowledge.as_deref()),
            direction,
        ),
        AssetSortKey::Capacity => compare_optional_i128(
            parse_i128_opt(left.owned_capacity.as_deref()),
            parse_i128_opt(right.owned_capacity.as_deref()),
            direction,
        ),
        AssetSortKey::OnchainRatio => compare_optional_i64(
            parse_ratio_1e4(left.onchain_ratio.as_deref()),
            parse_ratio_1e4(right.onchain_ratio.as_deref()),
            direction,
        ),
        AssetSortKey::HMultiplier => {
            unreachable!("H multiplier uses prevalidated rational sorting")
        }
    };

    if compared != Ordering::Equal {
        return compared;
    }

    asset_display_name(left)
        .cmp(&asset_display_name(right))
        .then_with(|| left.asset_type.cmp(&right.asset_type))
        .then_with(|| left.id.cmp(&right.id))
}

fn format_yyyymmdd_for_chart(date_yyyymmdd: u32) -> String {
    let date = format!("{date_yyyymmdd:08}");
    format!("{}-{}-{}", &date[0..4], &date[4..6], &date[6..8])
}

/// An m-NFT class id: the issuer's 20 bytes and the class index's 4.
const MNFT_CLASS_ID_LEN: usize = 24;
/// An m-NFT token id is its type args: issuer (20), class index (4) and token
/// index (4) at least, never wider than the 32-byte key window.
const MNFT_TOKEN_ID_MIN_LEN: usize = 28;
const OBJECT_COLLECTION_ID_FIELD: &str =
    "object collection ID (expected a 32-byte cluster or identity collection ID, or a 24-byte m-NFT class ID)";

/// An object collection is named by an identity alias, a 24-byte m-NFT class
/// id, or a 32-byte id (a Spore cluster, Sole Spores, an identity sentinel).
/// Any other id is not a collection's, and is refused here with the parser the
/// Spore cluster routes use: read further, a shorter id is a key prefix of
/// other collections' rows (`0x00` once counted the members of every cluster
/// whose id starts with that byte, and answered 500).
pub(super) fn decode_object_collection_id(raw: &str) -> Result<Vec<u8>, ApiRouteError> {
    if let Some(standard) = identity_alias(raw) {
        return Ok(identity_sentinel_for(standard).to_vec());
    }
    if raw.strip_prefix("0x").unwrap_or(raw).len() == MNFT_CLASS_ID_LEN * 2 {
        return parse_fixed_hex::<MNFT_CLASS_ID_LEN>(
            raw,
            OBJECT_COLLECTION_ID_FIELD,
            "m-NFT class ID",
        )
        .map(Vec::from);
    }
    parse_hash32(raw, OBJECT_COLLECTION_ID_FIELD)
}

/// The m-NFT item routes' id: an m-NFT token's, at least 28 bytes. A shorter
/// id names no token; read as a right-padded key it could only alias another.
pub(super) fn decode_mnft_token_id(raw: &str) -> Result<Vec<u8>, ApiRouteError> {
    const FIELD: &str = "m-NFT token ID";
    let id = parse_asset_id_max32(raw, FIELD)?;
    if id.len() < MNFT_TOKEN_ID_MIN_LEN {
        return Err(ApiError::bad_request(format!(
            "Invalid {FIELD}: expected {MNFT_TOKEN_ID_MIN_LEN}..={HASH32_LEN} bytes of hex (issuer, class and token index), got {} bytes",
            id.len()
        )));
    }
    Ok(id)
}

pub(crate) fn decode_object_item_cursor(
    raw: &str,
) -> Result<Vec<u8>, (axum::http::StatusCode, Json<ApiError>)> {
    parse_asset_id_max32(raw, "object items cursor (expected an item ID)")
}

pub(super) fn decode_item_id(
    raw: &str,
) -> Result<Vec<u8>, (axum::http::StatusCode, Json<ApiError>)> {
    parse_asset_id_max32(raw, "item ID")
}

/// Activity cursor for the asset, identity and spore item/collection feeds.
///
/// These handlers build the seek key on the axum task itself rather than inside
/// `spawn_blocking`, so a value that trips a key encoder's assert unwinds
/// straight out of the handler — not even wrapped in a 500. All validation
/// therefore lives in the shared parser.
pub(crate) fn decode_activity_cursor(
    raw: &str,
) -> Result<(i64, i32), (axum::http::StatusCode, Json<ApiError>)> {
    parse_block_tx_cursor(raw, "activity cursor")
}

fn decode_object_collection_holders_cursor(
    raw: &str,
) -> Result<(i64, Vec<u8>), (axum::http::StatusCode, Json<ApiError>)> {
    let mut parts = raw.split(':');
    let count = parts
        .next()
        .ok_or_else(|| ApiError::bad_request("Invalid object collection holders cursor"))?
        .parse::<i64>()
        .map_err(|_| ApiError::bad_request("Invalid object collection holders cursor"))?;
    let lock_hash_hex = parts
        .next()
        .ok_or_else(|| ApiError::bad_request("Invalid object collection holders cursor"))?;
    if parts.next().is_some() {
        return Err(ApiError::bad_request(
            "Invalid object collection holders cursor",
        ));
    }
    let lock_hash = hex::decode(lock_hash_hex.strip_prefix("0x").unwrap_or(lock_hash_hex))
        .map_err(|_| ApiError::bad_request("Invalid object collection holders cursor"))?;
    if lock_hash.len() != 32 {
        return Err(ApiError::bad_request(
            "Invalid object collection holders cursor",
        ));
    }
    Ok((count, lock_hash))
}

pub(super) fn normalize_activity_action_filter(
    raw: Option<&str>,
) -> Result<Option<String>, (axum::http::StatusCode, Json<ApiError>)> {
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
            "Invalid activity action filter. Expected one of: mint, transfer, burn",
        )),
    }
}

pub(crate) fn normalize_identity_activity_action_filter(
    raw: Option<&str>,
) -> Result<Option<String>, (axum::http::StatusCode, Json<ApiError>)> {
    let Some(raw_value) = raw else {
        return Ok(None);
    };
    let normalized = raw_value.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Ok(None);
    }
    match normalized.as_str() {
        "mint" | "transfer" | "burn" | "recycle" | "renew" | "update" => Ok(Some(normalized)),
        _ => Err(ApiError::bad_request(
            "Invalid identity activity action filter. Expected one of: mint, transfer, burn, recycle, renew, update",
        )),
    }
}

/// One page of a collection's activity rows, newest first, after `cursor`.
/// Every row is canonical by construction: it is keyed by its transaction's
/// position and completed from `tx_index` and `block_headers` there, and a
/// position without a transaction is an error in the store reader.
pub(crate) fn list_canonical_nft_collection_activities_page(
    store: &CkbadgerStore,
    collection_id: &[u8],
    limit: usize,
    cursor: Option<(i64, i32)>,
    action_filter: Option<&str>,
) -> anyhow::Result<Vec<(i64, i32, ObjectCollectionActivityEntry)>> {
    Ok(nft_collection_activity_page(store, collection_id, limit, cursor, action_filter)?.0)
}

/// [`list_canonical_nft_collection_activities_page`] with the block headers
/// the page's completion read.
pub(crate) fn nft_collection_activity_page(
    store: &CkbadgerStore,
    collection_id: &[u8],
    limit: usize,
    cursor: Option<(i64, i32)>,
    action_filter: Option<&str>,
) -> anyhow::Result<ckbadger_store::CollectionActivityPage> {
    if limit == 0 {
        return Ok((Vec::new(), HashMap::new(), Vec::new()));
    }
    if is_identity_sentinel(collection_id) {
        store.list_identity_collection_activity_page(collection_id, limit, cursor, action_filter)
    } else {
        store.list_object_collection_activity_page(collection_id, limit, cursor, action_filter)
    }
}

/// Holder buckets of a collection's live items: how many holders own 1, 2,
/// 3–5 and 6+ live items, and how many items those holders own. The one
/// distribution of Spore cluster insights and object-collection insights:
/// both handlers call this function with one count per current holder.
pub(crate) fn collection_holder_distribution(
    item_counts: impl IntoIterator<Item = u64>,
) -> anyhow::Result<Vec<serde_json::Value>> {
    const RANGES: [&str; 4] = ["1", "2", "3–5", "6+"];
    let mut buckets = [(0u64, 0u64); 4];
    for count in item_counts {
        let bucket = match count {
            0 => anyhow::bail!("collection holder with zero live items"),
            1 => 0,
            2 => 1,
            3..=5 => 2,
            _ => 3,
        };
        let (holders, items) = &mut buckets[bucket];
        *holders = holders
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("holder distribution holder count overflow"))?;
        *items = items
            .checked_add(count)
            .ok_or_else(|| anyhow::anyhow!("holder distribution item count overflow"))?;
    }
    Ok(RANGES
        .iter()
        .zip(buckets)
        .map(|(range, (holders, items))| {
            serde_json::json!({"range": range, "holders": holders, "items": items})
        })
        .collect())
}

/// One completed week of a collection's activity history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CollectionWeekResponse {
    week_start: String,
    mint_transactions: u64,
    transfer_transactions: u64,
    burn_transactions: u64,
}

/// A collection's completed-week calendar. It counts only rows of weeks that
/// ended before the tip's day, so it is a function of completed days alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CompletedWeekCalendar {
    weekly: Vec<CollectionWeekResponse>,
    complete_through: Option<String>,
}

/// Bounds memory only: the key, not the TTL, keeps a cached calendar exact.
const COLLECTION_WEEKLY_CACHE_TTL: Duration = Duration::from_secs(3600);

/// The calendar's cache key: the collection plus the chain's last complete
/// day and the first block of its incomplete day. A new day, or a fork that
/// rewrites any completed day, changes the key.
fn collection_weekly_cache_key(
    collection_id: &[u8],
    chain: Option<crate::utils::stats_bucket::ChainTime>,
) -> anyhow::Result<String> {
    crate::utils::stats_bucket::complete_days_cache_key(
        &format!(
            "assets:collection_weekly:v1:0x{}",
            hex::encode(collection_id)
        ),
        chain,
    )
    .map_err(|(_, error)| anyhow::anyhow!(error.0.message))
}

/// Exact completed-week mint/transfer/burn counts from the collection's
/// persisted `collection_activity_daily` rows — the one weekly calendar of
/// Spore cluster insights and object-collection insights (OB-K2): both
/// handlers call this function. A calendar computed by
/// [`completed_week_calendar`] is reused for every request with the same
/// complete-day key; `calendarAnchor`, the tip the request read, is per request.
pub(crate) fn nft_collection_weekly_activity(
    store: &CkbadgerStore,
    mem_cache: &InMemoryCache,
    collection_id: &[u8],
) -> anyhow::Result<(
    Vec<CollectionWeekResponse>,
    Option<String>,
    serde_json::Value,
)> {
    let chain = crate::utils::stats_bucket::ChainTime::load(store)
        .map_err(|(_, error)| anyhow::anyhow!(error.0.message))?;
    let anchor = match chain {
        Some(chain) => {
            let tip = chain.tip_number();
            let header = store
                .get_block_header(tip)?
                .ok_or_else(|| anyhow::anyhow!("calendar anchor block {tip} missing"))?;
            serde_json::json!({
                "blockNumber": tip,
                "blockHash": format!("0x{}", hex::encode(&header.hash)),
                "chainTime": header.chain_time_ms.to_string(),
            })
        }
        None => serde_json::Value::Null,
    };
    let key = collection_weekly_cache_key(collection_id, chain)?;
    let calendar = match mem_cache.get::<CompletedWeekCalendar>(&key) {
        Some(calendar) => calendar,
        None => {
            let calendar = completed_week_calendar(store, collection_id, chain)?;
            mem_cache.set(&key, &calendar, COLLECTION_WEEKLY_CACHE_TTL);
            calendar
        }
    };
    Ok((calendar.weekly, calendar.complete_through, anchor))
}

/// Fold a collection's `collection_activity_daily` rows (UTC+8 stats days,
/// written by the indexer beside its activity rows) into completed weeks
/// (Monday starts) ending before the week of `chain`'s tip, with quiet weeks
/// filled as zero rows. Reads O(days the collection was active) rows and no
/// activity row, transaction or header.
fn completed_week_calendar(
    store: &CkbadgerStore,
    collection_id: &[u8],
    chain: Option<crate::utils::stats_bucket::ChainTime>,
) -> anyhow::Result<CompletedWeekCalendar> {
    use chrono::Datelike;
    let mut weeks: BTreeMap<String, [u64; 3]> = BTreeMap::new();
    for (day, counts) in store.list_collection_activity_daily(collection_id)? {
        let date = chrono::NaiveDate::from_ymd_opt(
            i32::try_from(day / 10_000)?,
            day / 100 % 100,
            day % 100,
        )
        .ok_or_else(|| {
            anyhow::anyhow!(
                "collection_activity_daily row names no date: collection=0x{} day={day}",
                hex::encode(collection_id)
            )
        })?;
        let monday = date - chrono::Duration::days(date.weekday().num_days_from_monday() as i64);
        let week = weeks.entry(monday.to_string()).or_default();
        for (slot, count) in [
            counts.mint_transactions,
            counts.transfer_transactions,
            counts.burn_transactions,
        ]
        .into_iter()
        .enumerate()
        {
            week[slot] = week[slot].checked_add(count).ok_or_else(|| {
                anyhow::anyhow!(
                    "collection weekly count overflow: collection=0x{} week={monday}",
                    hex::encode(collection_id)
                )
            })?;
        }
    }
    let complete_through = match chain {
        Some(chain) => {
            let day = chain
                .tip_day()
                .map_err(|(_, error)| anyhow::anyhow!(error.0.message))?;
            let current_monday =
                day - chrono::Duration::days(day.weekday().num_days_from_monday() as i64);
            let last_sunday = current_monday
                .pred_opt()
                .ok_or_else(|| anyhow::anyhow!("weekly cutoff underflow"))?;
            weeks.retain(|start, _| start.as_str() < current_monday.to_string().as_str());
            if let Some(first) = weeks.keys().next().cloned() {
                let mut week = chrono::NaiveDate::parse_from_str(&first, "%Y-%m-%d")?;
                while week < current_monday {
                    weeks.entry(week.to_string()).or_default();
                    week = week
                        .checked_add_signed(chrono::Duration::weeks(1))
                        .ok_or_else(|| anyhow::anyhow!("weekly range overflow"))?;
                }
            }
            Some(last_sunday.to_string())
        }
        None => {
            anyhow::ensure!(
                weeks.is_empty(),
                "collection activity calendar has no canonical tip"
            );
            None
        }
    };
    Ok(CompletedWeekCalendar {
        weekly: weeks
            .into_iter()
            .map(|(week_start, n)| CollectionWeekResponse {
                week_start,
                mint_transactions: n[0],
                transfer_transactions: n[1],
                burn_transactions: n[2],
            })
            .collect(),
        complete_through,
    })
}

/// A Spore cluster's (or the Sole Spores collection's) activity count: its
/// `object_collection_activity_count` row, derived by the indexer from the
/// `object_collection_activities` rows (J5). `None` (unknown) until the
/// derivation is complete — there is no walk of the activity rows to fall
/// back to. A complete aggregate stores no row for an all-zero sum, so a
/// collection without activity rows has none. The caller reads this inside
/// one pinned read view, so the meta and the row are of one view.
pub(crate) fn derived_collection_activity_count(
    store: &CkbadgerStore,
    collection_id: &[u8],
) -> Result<Option<i64>, ApiRouteError> {
    use ckbadger_store::derive_ops::OBJECT_COLLECTION_ACTIVITY_COUNT;
    if !crate::derived::is_derived(store, &OBJECT_COLLECTION_ACTIVITY_COUNT)? {
        return Ok(None);
    }
    let key = ckbadger_store::keys::encode_object_collection_activity_prefix(collection_id);
    let value = store
        .get_derived_value(OBJECT_COLLECTION_ACTIVITY_COUNT.cf_name, &key)
        .map_err(|e| ApiError::internal(format!("{e:#}")))?;
    match value.as_deref() {
        None => Ok(Some(0)),
        Some([count]) if *count > 0 => i64::try_from(*count).map(Some).map_err(|_| {
            ApiError::internal(format!(
                "collection activity count exceeds i64: collection_id=0x{}",
                hex::encode(collection_id)
            ))
        }),
        Some(other) => Err(ApiError::internal(format!(
            "invalid object_collection_activity_count row: collection_id=0x{}, value={other:?}",
            hex::encode(collection_id)
        ))),
    }
}

pub(crate) fn normalize_nft_items_search(search: Option<&str>) -> Option<String> {
    search.and_then(|value| {
        let trimmed = value.trim().to_ascii_lowercase();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    })
}

pub(crate) fn normalize_nft_items_status(
    status: Option<&str>,
) -> Result<NftItemStatusFilter, (axum::http::StatusCode, Json<ApiError>)> {
    let Some(raw_status) = status else {
        return Ok(NftItemStatusFilter::All);
    };
    let normalized = raw_status.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Ok(NftItemStatusFilter::All);
    }
    match normalized.as_str() {
        "all" => Ok(NftItemStatusFilter::All),
        "live" => Ok(NftItemStatusFilter::Live),
        "recycled" => Ok(NftItemStatusFilter::Recycled),
        _ => Err(ApiError::bad_request(
            "Invalid object item status filter. Expected one of: all, live, recycled",
        )),
    }
}

fn nft_item_matches_status(
    status_filter: NftItemStatusFilter,
    entry: &ckbadger_store::types::ObjectEntry,
) -> bool {
    match status_filter {
        NftItemStatusFilter::All => true,
        NftItemStatusFilter::Live => entry.is_live,
        NftItemStatusFilter::Recycled => !entry.is_live,
    }
}

fn nft_item_matches_search(
    search_lower: Option<&str>,
    nft_id: &[u8],
    entry: &ckbadger_store::types::ObjectEntry,
) -> bool {
    let Some(search) = search_lower else {
        return true;
    };

    if entry
        .name
        .as_deref()
        .map(|name| name.to_ascii_lowercase().contains(search))
        .unwrap_or(false)
    {
        return true;
    }

    let nft_id_hex = hex::encode(nft_id);
    nft_id_hex.contains(search) || format!("0x{nft_id_hex}").contains(search)
}

fn pad_collection_id_32(id: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let len = id.len().min(32);
    out[..len].copy_from_slice(&id[..len]);
    out
}

fn nft_entry_matches_collection(
    collection_id: &[u8],
    entry: &ckbadger_store::types::ObjectEntry,
) -> bool {
    entry
        .collection_id
        .as_deref()
        .map(|id| pad_collection_id_32(id) == pad_collection_id_32(collection_id))
        .unwrap_or(false)
}

fn build_capacity_history_chart(
    deltas: Vec<(u32, i128, i128)>,
    title: String,
) -> anyhow::Result<StackedAreaChartResponse> {
    build_capacity_history_chart_with_initial(deltas, title, 0, 0, None, None)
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
            "invalid initial capacity for capacity history chart: {}",
            initial_capacity
        );
    }
    if initial_used < 0 {
        anyhow::bail!(
            "invalid initial common knowledge size for capacity history chart: {}",
            initial_used
        );
    }
    if initial_used > initial_capacity {
        anyhow::bail!(
            "invalid initial common knowledge size/capacity for capacity history chart: used={}, capacity={}",
            initial_used,
            initial_capacity
        );
    }
    let mut daily_deltas: std::collections::BTreeMap<u32, (i128, i128)> =
        std::collections::BTreeMap::new();
    for (date, cap_delta, used_delta) in deltas {
        let entry = daily_deltas.entry(date).or_insert((0, 0));
        entry.0 = entry.0.checked_add(cap_delta).ok_or_else(|| {
            anyhow::anyhow!(
                "capacity delta overflow while building capacity history chart: date={}",
                date
            )
        })?;
        entry.1 = entry.1.checked_add(used_delta).ok_or_else(|| {
            anyhow::anyhow!(
                "used delta overflow while building capacity history chart: date={}",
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

    let mut cumulative_capacity = initial_capacity;
    let mut cumulative_used = initial_used;
    let mut data = Vec::with_capacity(dates.len());

    for date in dates {
        let (cap_delta, used_delta) = daily_deltas.get(&date).copied().unwrap_or((0, 0));
        (cumulative_capacity, cumulative_used) = apply_owned_capacity_delta(
            cumulative_capacity,
            cumulative_used,
            cap_delta,
            used_delta,
            &format!("building capacity history chart at date {}", date),
        )?;
        data.push(
            super::asset_calendar::held_point(
                format_yyyymmdd_for_chart(date),
                cumulative_capacity,
                cumulative_used,
                "capacity history",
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

fn latest_capacity_from_chart(
    chart: &StackedAreaChartResponse,
) -> anyhow::Result<Option<(String, String)>> {
    let Some(last) = chart.data.last() else {
        return Ok(None);
    };
    let read = |key: &str| -> anyhow::Result<i128> {
        let raw = last.values.get(key).ok_or_else(|| {
            anyhow::anyhow!("collection capacity chart {} missing {key}", last.date)
        })?;
        let value = raw.parse::<i128>().map_err(|error| {
            anyhow::anyhow!(
                "collection capacity chart {} invalid {key} {raw:?}: {error}",
                last.date
            )
        })?;
        anyhow::ensure!(
            value >= 0,
            "collection capacity chart {} negative {key}: {value}",
            last.date
        );
        Ok(value)
    };
    let used = read("occupiedCapacity")?;
    // the day's capacity, which the point states (lane exactness, part A2, N6: the total was
    // used + unused here)
    let total = read("capacity")?;
    Ok(Some((total.to_string(), used.to_string())))
}

async fn get_object_item_detail(
    State(state): State<Arc<AppState>>,
    Path(object_id): Path<String>,
) -> ApiResult<MnftItemDetailResponse> {
    let object_id_bytes = decode_mnft_token_id(&object_id)?;
    let entry = state
        .store
        .get_mnft(&object_id_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Object item not found"))?;

    if !matches!(
        entry.standard,
        ckbadger_store::types::ObjectStandard::MnftToken
    ) {
        return Err(ApiError::bad_request(
            "Object item detail currently supports mNFT token only",
        ));
    }

    let (token_index, characteristic, token_configure, token_state) = match &entry.extra {
        ckbadger_store::types::ObjectExtra::MnftToken {
            token_index,
            characteristic,
            configure,
            state,
        } => (*token_index, characteristic.clone(), *configure, *state),
        _ => {
            return Err(ApiError::internal(format!(
                "invalid object entry extra type for mNFT token: object_id=0x{}",
                hex::encode(&object_id_bytes)
            )))
        }
    };

    let class_id = entry.collection_id.clone().ok_or_else(|| {
        ApiError::internal(format!(
            "mNFT token missing class_id: object_id=0x{}",
            hex::encode(&object_id_bytes)
        ))
    })?;
    let class_entry = state
        .store
        .get_mnft(&class_id)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "mNFT class entry missing: class_id=0x{}, object_id=0x{}",
                hex::encode(&class_id),
                hex::encode(&object_id_bytes)
            ))
        })?;
    let (class_description, class_renderer, class_total, class_issued, class_configure) =
        match &class_entry.extra {
            ckbadger_store::types::ObjectExtra::MnftClass {
                description,
                renderer,
                total,
                issued,
                configure,
                ..
            } => (
                description.clone(),
                renderer.clone(),
                *total,
                *issued,
                *configure,
            ),
            _ => {
                return Err(ApiError::internal(format!(
                    "invalid class extra type for mNFT token: class_id=0x{}, object_id=0x{}",
                    hex::encode(&class_id),
                    hex::encode(&object_id_bytes)
                )))
            }
        };

    let issuer_id = class_entry.collection_id.clone().ok_or_else(|| {
        ApiError::internal(format!(
            "mNFT class missing issuer_id: class_id=0x{}, object_id=0x{}",
            hex::encode(&class_id),
            hex::encode(&object_id_bytes)
        ))
    })?;
    let issuer = state
        .store
        .get_mnft(&issuer_id)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map(|issuer_entry| match &issuer_entry.extra {
            ckbadger_store::types::ObjectExtra::MnftIssuer {
                class_count,
                set_count,
                info,
            } => Ok(MnftIssuerSummaryResponse {
                issuer_id: format!("0x{}", hex::encode(&issuer_id)),
                name: issuer_entry.name.clone(),
                class_count: *class_count,
                set_count: *set_count,
                info_hex: info.as_ref().map(|v| format!("0x{}", hex::encode(v))),
            }),
            _ => Err(ApiError::internal(format!(
                "invalid issuer extra type for mNFT token: issuer_id=0x{}, class_id=0x{}, object_id=0x{}",
                hex::encode(&issuer_id),
                hex::encode(&class_id),
                hex::encode(&object_id_bytes)
            ))),
        })
        .transpose()?;

    let unread =
        crate::utils::unread::detail_mark(&state.store, entry.unread.as_ref()).map_err(|e| {
            ApiError::internal(format!(
                "mNFT token 0x{}: {e:#}",
                hex::encode(&object_id_bytes)
            ))
        })?;
    let live_outpoint = if crate::utils::unread::reads_live(entry.is_live, entry.unread.as_ref()) {
        let map = state
            .store
            .get_live_mnft_token_outpoints_by_token_ids(
                std::slice::from_ref(&object_id_bytes),
                &state.append_only_store,
            )
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let (tx_hash, output_index) = map.get(&object_id_bytes).ok_or_else(|| {
            ApiError::internal(format!(
                "live mNFT token missing outpoint index: object_id=0x{}",
                hex::encode(&object_id_bytes)
            ))
        })?;
        Some((format!("0x{}", hex::encode(tx_hash)), *output_index))
    } else {
        None
    };

    let mut lifecycle = vec![MnftLifecycleEventResponse {
        event: "mint".to_string(),
        block_number: Some(entry.created_at_block),
        tx_hash: None,
        output_index: None,
        note: Some("Minted at the first observed block for this token.".to_string()),
    }];
    if let Some(mark) = &unread {
        lifecycle.push(MnftLifecycleEventResponse {
            event: "unread".to_string(),
            block_number: Some(mark.block_number),
            tx_hash: mark.tx_hash.clone(),
            output_index: None,
            note: Some(
                "This transaction made the token's cell one this explorer could not read."
                    .to_string(),
            ),
        });
    } else if let Some((tx_hash, output_index)) = &live_outpoint {
        lifecycle.push(MnftLifecycleEventResponse {
            event: "live".to_string(),
            block_number: None,
            tx_hash: Some(tx_hash.clone()),
            output_index: Some(*output_index),
            note: Some("Current live outpoint resolved from mNFT outpoint index.".to_string()),
        });
    } else {
        lifecycle.push(MnftLifecycleEventResponse {
            event: "burned".to_string(),
            block_number: None,
            tx_hash: None,
            output_index: None,
            note: Some("Token is currently not live.".to_string()),
        });
    }

    // Fetch collection composition from class aggregate.
    let composition = state
        .store
        .get_mnft_collection_aggregate(&class_id)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map(|agg| collection_composition_from_aggregate(&agg.into(), "m-nft"))
        .transpose()
        .map_err(|error| {
            ApiError::internal(format!(
                "object collection 0x{} composition: {error}",
                hex::encode(&class_id)
            ))
        })?;

    ok(MnftItemDetailResponse {
        created_at_tx: format!("0x{}", hex::encode(&entry.created_at_tx)),
        owner_address: entry
            .owner_lock_hash
            .as_deref()
            .map(|hash| {
                crate::utils::address::resolve_lock_address(&state.store, hash, &state.ckb_network)
            })
            .transpose()
            .map_err(|e| ApiError::internal(e.to_string()))?
            .flatten()
            .map(|resolved| resolved.address),
        nft_id: format!("0x{}", hex::encode(&object_id_bytes)),
        standard: "m-nft".to_string(),
        is_live: entry.is_live,
        owner_lock_hash: entry
            .owner_lock_hash
            .as_ref()
            .map(|h| format!("0x{}", hex::encode(h))),
        created_at_block: entry.created_at_block,
        token_index,
        characteristic_hex: format!("0x{}", hex::encode(characteristic)),
        configure: token_configure,
        permissions: super::asset_protocol::mnft_permissions(token_configure),
        claimed: token_state & 1 != 0,
        locked: token_state & 2 != 0,
        state: token_state,
        tx_hash: live_outpoint.as_ref().map(|(tx_hash, _)| tx_hash.clone()),
        output_index: live_outpoint
            .as_ref()
            .map(|(_, output_index)| *output_index),
        class: MnftClassSummaryResponse {
            class_id: format!("0x{}", hex::encode(&class_id)),
            issuer_id: format!("0x{}", hex::encode(&issuer_id)),
            name: class_entry.name,
            description: class_description,
            renderer: class_renderer,
            total: class_total,
            issued: class_issued,
            configure: class_configure,
            permissions: super::asset_protocol::mnft_permissions(class_configure),
        },
        issuer,
        lifecycle,
        composition,
        unread,
    })
}

/// The cell of an m-NFT item's class that one transaction outputs (OB-M10):
/// the party whose lock this is "holds the class cell" on that row.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MnftClassCellRef {
    pub output_index: i16,
    pub lock_hash: String,
    pub address: String,
}

/// The cell of class `class_id` that transaction `tx_hash` outputs, read
/// from that transaction's indexed class outputs (one prefix seek) and the
/// output's own payload. An m-NFT mint carries its class cell from input to
/// output (`issued` + 1); class cells are indexed by the transaction that
/// creates them, so the output is the side the stored rows give exactly.
/// `None` when the transaction outputs no cell of this class.
pub(crate) fn mnft_class_cell_of_tx(
    state: &AppState,
    tx_hash: &[u8],
    class_id: &[u8],
) -> anyhow::Result<Option<MnftClassCellRef>> {
    let context = || {
        format!(
            "class=0x{} tx=0x{}",
            hex::encode(class_id),
            hex::encode(tx_hash)
        )
    };
    let outputs: Vec<i16> = state
        .store
        .list_mnft_class_outputs_of_tx(tx_hash)?
        .into_iter()
        .filter(|(_, id)| id.as_slice() == class_id)
        .map(|(index, _)| index)
        .collect();
    // Rule M (re-sync round E, round 6, L2): an m-NFT class id can have
    // several cells (round C, round 2, R1), so a transaction can output more
    // than one of them; the class cell it names is the one created last, the
    // highest output index.
    let Some(output_index) = outputs.into_iter().max() else {
        return Ok(None);
    };
    let key = ckbadger_store::keys::encode_outpoint(tx_hash, output_index);
    let cell = state
        .append_only_store
        .get_cell_by_outpoint_key(&key)?
        .ok_or_else(|| {
            anyhow::anyhow!(
                "class outpoint index row has no cell payload: {} output={output_index}",
                context()
            )
        })?;
    anyhow::ensure!(
        cell.type_args.as_deref() == Some(class_id),
        "class outpoint index row disagrees with its cell's type args: {} output={output_index}",
        context()
    );
    // Every lock has an address; a lock that is no CKB script is an error
    // naming its lock hash (`encode_lock_address`).
    let address = crate::utils::address::encode_lock_address(
        &cell.lock_script_hash(),
        &cell.lock_code_hash,
        cell.lock_hash_type,
        &cell.lock_args,
        &state.ckb_network,
    )?;
    Ok(Some(MnftClassCellRef {
        output_index,
        lock_hash: format!("0x{}", hex::encode(cell.lock_script_hash())),
        address,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NftLifecycleStandard {
    MnftToken,
    DotBit,
    BitCell,
    DidCkb,
    DotCell,
    Spore,
}

impl NftLifecycleStandard {
    /// The lifecycle standard of an identity standard's items.
    pub(super) const fn of_identity(standard: IdentityStandard) -> Self {
        match standard {
            IdentityStandard::DotBit => NftLifecycleStandard::DotBit,
            IdentityStandard::BitCell => NftLifecycleStandard::BitCell,
            IdentityStandard::DidCkb => NftLifecycleStandard::DidCkb,
            IdentityStandard::DotCell => NftLifecycleStandard::DotCell,
        }
    }
}

fn asset_action_name(action: ckbadger_store::AssetAction) -> &'static str {
    use ckbadger_store::AssetAction::*;
    match action {
        Mint => "mint",
        Transfer => "transfer",
        Burn => "burn",
        Recycle => "recycle",
        Renew => "renew",
        Update => "update",
    }
}

/// What one transaction did to one item, coarsely: one of the indexer's
/// asset actions, or (lane "protocol drift", U) the item passing out of the
/// read there: the transaction consumed the item's last readable cell and
/// made, under its type script, a cell the read refuses; the item is at its
/// last readable state since (the indexer froze it), never burnt or
/// recycled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ItemTxAction {
    Asset(ckbadger_store::AssetAction),
    Unread,
}

/// The action's name in the feeds: an asset action's, or `unread`.
pub(super) fn item_action_name(action: ItemTxAction) -> &'static str {
    match action {
        ItemTxAction::Asset(action) => asset_action_name(action),
        ItemTxAction::Unread => UNREAD_ACTION,
    }
}

/// The name of [`ItemTxAction::Unread`] in the feeds (an item's lifecycle
/// rows, its activities, `itemContext.action`); also the indexer's `.cell`
/// action of a name it froze (`dotcell_detector::DOTCELL_UNREAD_ACTION`, not
/// exported; `api_unread_items` holds the two together through a real sync).
pub(super) const UNREAD_ACTION: &str = "unread";

/// What a lifecycle transaction of an item is to the read (lane "protocol
/// drift", U), from the indexer's own two rules over the store's rows:
/// computed once per item by [`read_passages`] and handed to
/// [`nft_item_tx_meaning`], the one meaning the item feeds read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum ReadPassage {
    #[default]
    None,
    /// The transaction consumed the item's readable cell, created none of
    /// it, and created under that cell's type script a cell the read refused
    /// (`protocol_cell::freezes`): the indexer froze the item there.
    Freeze,
    /// While the item is frozen, the transaction created a readable cell of
    /// it, consumed none, and consumed a cell the read refused under the
    /// created cell's type script (`protocol_cell::reads_back_with_consumed_
    /// side`): the indexer recorded the consume of the frozen state there, as
    /// if that cell were readable.
    RereadWithConsumedSide,
}

/// What one lifecycle transaction means for one item. Computed once, here, and
/// shared by the lifecycle action list and every item feed row's
/// `itemContext`, so readers never re-derive it.
#[derive(Debug, Clone)]
pub(super) struct NftLifecycleRow {
    pub(super) tx_hash: Vec<u8>,
    /// The transaction's canonical position and `tx_index` entry, resolved
    /// once for every lifecycle transaction of the item.
    pub(super) block_number: i64,
    pub(super) tx_index: i32,
    pub(super) entry: ckbadger_store::types::TxIndexEntry,
    /// The collection-level action name ("mint", "transfer", "update", ...).
    pub(super) action: &'static str,
    /// The item's own protocol actions in this transaction, in protocol
    /// (output) order: for `.cell`, every `dotcell` action whose `metadata.id`
    /// is this name (a buy and re-list in one tx is two). No other item
    /// standard writes item-naming protocol actions, so it is empty for them.
    pub(super) protocol_actions: Vec<String>,
    /// Set only when the transaction rewrote this name's cell as a ring
    /// neighbour and the name has no own action in it.
    pub(super) ring_relink: Option<RingRelink>,
    /// Whether the transaction's protocol actions are about this item
    /// (`self`) or only about another one whose change rewrote this item's
    /// cell (`neighbour`): a `.cell` ring relink, or a `.bit` transaction
    /// whose `dotbit` actions all name other accounts.
    pub(super) acted_on: ActedOn,
    /// A `.bit` neighbour's row only: the transaction's own `dotbit` actions
    /// (none of them this account's), distinct, in protocol order: what the
    /// feed names such a row by (its activity's actions). Empty otherwise.
    pub(super) neighbour_actions: Vec<String>,
}

/// Who a lifecycle transaction's protocol actions were about, seen from one
/// item. Serialized as `itemContext.actedOn`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum ActedOn {
    #[serde(rename = "self")]
    Own,
    Neighbour,
}

/// Why a `.cell` name's cell was rewritten as a ring neighbour.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RingRelink {
    /// `register`, `register_subname` or `recycle` — the action whose
    /// `metadata.relinked` names this name — or `unattributed` for a rewrite
    /// the indexer recorded as `ring_relink`.
    pub(super) by: String,
    /// The registered or recycled name's id; `None` for `unattributed`.
    pub(super) by_id: Option<String>,
}

/// The meaning of one `.cell` lifecycle transaction for one name.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DotcellLifecycle {
    asset_action: ckbadger_store::AssetAction,
    protocol_actions: Vec<String>,
    ring_relink: Option<RingRelink>,
}

/// What one lifecycle transaction of a `.cell` name means for that name:
/// the name's entry of the indexer's one reading of the transaction's
/// `dotcell:*` actions (`ckbadger_indexer::db::dotcell_name_changes`, which
/// the `.cell` collection row takes too: lane "the `.bit` collection row says
/// what its items' cells did", round 2; this function held the reading, and
/// the row read the actions another way):
///
/// - its own actions (`metadata.id` is this name; never `ring_relink`), in
///   protocol order, take precedence; each maps through `dotcell_asset_action`
///   and the row's coarse action is the coarse action of them;
/// - otherwise the transaction rewrote only this name's ring `next` pointer
///   and the row is an `Update`: either a `register` / `register_subname` /
///   `recycle` names this name in `metadata.relinked` (when both a
///   registration and a recycle relinked it, `by` is the registration — the
///   name it now points at), or the indexer recorded the rewrite as an
///   unattributed `ring_relink` naming it in `metadata.id`;
/// - a transaction that consumed or created this name's cell with none of
///   these is one the indexer did not record, and is an error — never
///   classified from whether the cell was created or consumed. So is a
///   contradiction in the transaction's actions (the reading's errors): own
///   actions together with a `ring_relink`, a relink reference from an
///   action that cannot relink.
fn dotcell_lifecycle_action(
    item_id: &[u8],
    tx_hash: &[u8],
    protocol_actions: &[ckbadger_store::types::ProtocolAction],
) -> Result<DotcellLifecycle, ApiRouteError> {
    let item_id = format!("0x{}", hex::encode(item_id));
    let changes = ckbadger_indexer::db::dotcell_name_changes(tx_hash, protocol_actions)
        .map_err(|e| ApiError::internal(format!("{e:#}")))?;
    let change = changes.get(&item_id).ok_or_else(|| {
        ApiError::internal(format!(
            ".cell lifecycle transaction 0x{} touched {item_id} without a dotcell action naming it, relinking it or recording its ring relink",
            hex::encode(tx_hash)
        ))
    })?;
    Ok(DotcellLifecycle {
        asset_action: change.asset_action,
        protocol_actions: change.own_actions.clone(),
        ring_relink: change.relink.as_ref().map(|relink| RingRelink {
            by: relink.by.clone(),
            by_id: relink.by_id.clone(),
        }),
    })
}

/// What one transaction did to one item: the one meaning the item feeds
/// (`itemContext`), the item activity lists and the collection feeds
/// (`collectionContext`) all read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NftItemTxMeaning {
    pub(super) action: ItemTxAction,
    pub(super) protocol_actions: Vec<String>,
    pub(super) ring_relink: Option<RingRelink>,
    pub(super) acted_on: ActedOn,
}

/// The `dotbit` protocol actions of a transaction that are about `item_id`
/// (`metadata.accountId`), as `dotbit:<action>` in protocol order, and
/// whether the transaction's `dotbit` actions were only about other accounts.
fn dotbit_item_actions(
    item_id: &[u8],
    tx_hash: &[u8],
    protocol_actions: &[ckbadger_store::types::ProtocolAction],
) -> Result<(Vec<String>, ActedOn), ApiRouteError> {
    let item_id = format!("0x{}", hex::encode(item_id));
    let mut any = false;
    let mut own = Vec::new();
    for action in protocol_actions
        .iter()
        .filter(|action| action.protocol == "dotbit")
    {
        any = true;
        let metadata = action
            .metadata_value()
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let account = metadata["accountId"].as_str().ok_or_else(|| {
            ApiError::internal(format!(
                ".bit action {:?} in 0x{} has no metadata.accountId",
                action.action,
                hex::encode(tx_hash)
            ))
        })?;
        if account.eq_ignore_ascii_case(&item_id) {
            own.push(format!("dotbit:{}", action.action));
        }
    }
    let acted_on = if any && own.is_empty() {
        ActedOn::Neighbour
    } else {
        ActedOn::Own
    };
    Ok((own, acted_on))
}

/// What `tx_hash` did to item `item_id` of `standard`, given the output (if
/// any) of `tx_hash` that holds the item's new cell, whether the transaction
/// consumed the item's previous cell, what it is to the read (`passage`,
/// [`read_passages`]; [`ReadPassage::None`] where the caller's facts already
/// hold it, the collection feeds: their deltas carry a re-read's consumed
/// side and list no freeze) and the transaction's protocol actions (read for
/// `.cell` and `.bit`, whose actions name items).
///
/// - `.cell`: its `dotcell` actions alone ([`dotcell_lifecycle_action`]);
///   the indexer's `dotcell:unread` alone is [`ItemTxAction::Unread`];
/// - `.bit`, `.bit Cell`, did:ckb: the action the indexer recorded on the
///   created outpoint, or — when the transaction only consumed the item —
///   `unread` where it froze the item, else `recycle` (`.bit`) / `burn`;
/// - Spore, m-NFT: created and consumed is a transfer, and so is a re-read
///   with its consumed side; created only a mint; consumed only `unread`
///   where it froze the item, else a burn.
#[allow(clippy::too_many_arguments)]
pub(super) fn nft_item_tx_meaning(
    store: &CkbadgerStore,
    standard: NftLifecycleStandard,
    item_id: &[u8],
    tx_hash: &[u8],
    created_output: Option<i16>,
    consumed: bool,
    passage: ReadPassage,
    protocol_actions: &[ckbadger_store::types::ProtocolAction],
) -> Result<NftItemTxMeaning, ApiRouteError> {
    use ckbadger_store::AssetAction;
    if matches!(standard, NftLifecycleStandard::DotCell) {
        let meaning = dotcell_lifecycle_action(item_id, tx_hash, protocol_actions)?;
        let acted_on = if meaning.ring_relink.is_some() {
            ActedOn::Neighbour
        } else {
            ActedOn::Own
        };
        let unread = meaning
            .protocol_actions
            .iter()
            .any(|action| action == UNREAD_ACTION);
        if unread && meaning.protocol_actions.len() > 1 {
            return Err(ApiError::internal(format!(
                ".cell lifecycle transaction 0x{} records {:?} for 0x{}: an unread name has no \
                 other action",
                hex::encode(tx_hash),
                meaning.protocol_actions,
                hex::encode(item_id)
            )));
        }
        return Ok(NftItemTxMeaning {
            action: if unread {
                ItemTxAction::Unread
            } else {
                ItemTxAction::Asset(meaning.asset_action)
            },
            protocol_actions: meaning.protocol_actions,
            ring_relink: meaning.ring_relink,
            acted_on,
        });
    }
    let recorded = match (standard, created_output) {
        (NftLifecycleStandard::DotBit, Some(output)) => Some(
            store
                .get_dotbit_item_action(item_id, tx_hash, output)
                .map_err(|e| ApiError::internal(e.to_string()))?,
        ),
        (NftLifecycleStandard::DidCkb, Some(output)) => Some(
            store
                .get_identity_item_action(ItemById::DidCkb, item_id, tx_hash, output)
                .map_err(|e| ApiError::internal(e.to_string()))?,
        ),
        (NftLifecycleStandard::BitCell, Some(output)) => Some(
            store
                .get_identity_item_action(ItemById::BitCell, item_id, tx_hash, output)
                .map_err(|e| ApiError::internal(e.to_string()))?,
        ),
        _ => None,
    };
    let consumed = match (passage, created_output.is_some(), consumed) {
        (ReadPassage::None, ..) => consumed,
        (ReadPassage::Freeze, false, true) => true,
        // The frozen state is the transaction's consumed side.
        (ReadPassage::RereadWithConsumedSide, true, false) => true,
        (passage, created, consumed) => {
            return Err(ApiError::internal(format!(
                "nft lifecycle transaction 0x{} of 0x{} is a {passage:?} but created a cell of \
                 it: {created}, consumed one: {consumed}",
                hex::encode(tx_hash),
                hex::encode(item_id)
            )))
        }
    };
    let action = match (recorded, created_output.is_some(), consumed) {
        (Some(action), _, _) => ItemTxAction::Asset(action),
        (None, true, true) => ItemTxAction::Asset(AssetAction::Transfer),
        (None, true, false) => ItemTxAction::Asset(AssetAction::Mint),
        (None, false, true) if passage == ReadPassage::Freeze => ItemTxAction::Unread,
        (None, false, true) if matches!(standard, NftLifecycleStandard::DotBit) => {
            ItemTxAction::Asset(AssetAction::Recycle)
        }
        (None, false, true) => ItemTxAction::Asset(AssetAction::Burn),
        (None, false, false) => {
            return Err(ApiError::internal(format!(
                "invalid nft lifecycle action state: nft_id=0x{}, tx_hash=0x{}",
                hex::encode(item_id),
                hex::encode(tx_hash)
            )))
        }
    };
    let (protocol_actions, acted_on) = if matches!(standard, NftLifecycleStandard::DotBit) {
        dotbit_item_actions(item_id, tx_hash, protocol_actions)?
    } else {
        (Vec::new(), ActedOn::Own)
    };
    Ok(NftItemTxMeaning {
        action,
        protocol_actions,
        ring_relink: None,
        acted_on,
    })
}

/// The protocol actions of lifecycle transactions of item `item_id`, by
/// transaction hash, from their canonical activity rows: one `tx_hash_map` +
/// `tx_index` read, one `block_headers` read and one `activities` read for
/// all of them.
fn item_txs_protocol_actions(
    state: &AppState,
    item_id: &[u8],
    tx_hashes: &[Vec<u8>],
) -> Result<HashMap<Vec<u8>, Vec<ckbadger_store::types::ProtocolAction>>, ApiRouteError> {
    let rows = locate_item_txs(state, item_id, tx_hashes)?;
    item_located_txs_protocol_actions(state, item_id, &rows)
}

/// A lifecycle transaction of an item: its hash, canonical position and
/// `tx_index` entry.
type LocatedItemTx = (Vec<u8>, i64, i32, ckbadger_store::types::TxIndexEntry);

fn item_read_error(item_id: &[u8]) -> impl Fn(anyhow::Error) -> ApiRouteError + Copy + '_ {
    move |e: anyhow::Error| {
        ApiError::internal(format!(
            "lifecycle transactions of item 0x{}: {e:#}",
            hex::encode(item_id)
        ))
    }
}

/// The canonical position and entry of each of item `item_id`'s lifecycle
/// transactions `tx_hashes`, in order: one `tx_hash_map` + `tx_index` read.
fn locate_item_txs(
    state: &AppState,
    item_id: &[u8],
    tx_hashes: &[Vec<u8>],
) -> Result<Vec<LocatedItemTx>, ApiRouteError> {
    state
        .store
        .get_txs_by_hash_batch(tx_hashes)
        .map_err(item_read_error(item_id))?
        .into_iter()
        .map(|(hash, row)| {
            row.map(|(block, index, entry)| (hash.clone(), block, index, entry))
                .ok_or_else(|| {
                    ApiError::internal(format!(
                        "missing lifecycle transaction 0x{} of item 0x{}",
                        hex::encode(&hash),
                        hex::encode(item_id)
                    ))
                })
        })
        .collect()
}

/// [`item_txs_protocol_actions`] of transactions already located: one
/// `block_headers` read and one `activities` read for all of them.
fn item_located_txs_protocol_actions(
    state: &AppState,
    item_id: &[u8],
    rows: &[LocatedItemTx],
) -> Result<HashMap<Vec<u8>, Vec<ckbadger_store::types::ProtocolAction>>, ApiRouteError> {
    let item = item_read_error(item_id);
    let mut blocks: Vec<i64> = rows.iter().map(|(_, block, _, _)| *block).collect();
    blocks.sort_unstable();
    blocks.dedup();
    let headers = state.store.get_block_headers_batch(&blocks).map_err(item)?;
    let resolved = rows
        .iter()
        .map(|(hash, block, index, entry)| {
            let header = headers.get(block).ok_or_else(|| {
                ApiError::internal(format!(
                    "lifecycle transaction 0x{} of item 0x{}: block {block} has no header",
                    hex::encode(hash),
                    hex::encode(item_id)
                ))
            })?;
            Ok(ckbadger_store::ResolvedTx {
                block_number: *block,
                tx_index: *index,
                entry,
                block_hash: &header.hash,
            })
        })
        .collect::<Result<Vec<_>, ApiRouteError>>()?;
    let actions = state.store.tx_actions_of(&resolved).map_err(item)?;
    rows.iter()
        .zip(actions)
        .map(|((hash, ..), actions)| {
            let actions = actions.ok_or_else(|| {
                ApiError::internal(format!(
                    "lifecycle transaction 0x{} of item 0x{} is a cellbase",
                    hex::encode(hash),
                    hex::encode(item_id)
                ))
            })?;
            Ok((hash.clone(), actions.protocol_actions))
        })
        .collect()
}

/// A `.cell` name's own protocol actions in each of `tx_hashes`, some of its
/// lifecycle transactions — the classification its item feed rows carry as
/// `protocolActions` — by transaction hash, read with one
/// [`item_txs_protocol_actions`] call for all of them.
pub(super) fn dotcell_own_actions(
    state: &AppState,
    item_id: &[u8],
    tx_hashes: &[Vec<u8>],
) -> Result<HashMap<Vec<u8>, Vec<String>>, ApiRouteError> {
    item_txs_protocol_actions(state, item_id, tx_hashes)?
        .into_iter()
        .map(|(tx_hash, actions)| {
            let own = dotcell_lifecycle_action(item_id, &tx_hash, &actions)?.protocol_actions;
            Ok((tx_hash, own))
        })
        .collect()
}

/// The [`ReadPassage`] of each of an item's lifecycle transactions that has
/// one, by transaction hash (lane "protocol drift", U): the indexer's two
/// rules, `protocol_cell::freezes` and `protocol_cell::reads_back_with_
/// consumed_side`, each asked with the arguments both sync paths give it,
/// from the store's rows, in chain order.
///
/// The item's row is frozen from a freeze to its next readable creation, as
/// both sync paths keep it: a freeze sets the mark (a second freeze of a
/// frozen item keeps it: `UnreadMark::after_freeze`), every readable creation
/// of the item ends it, and an ordinary consume of another readable cell of
/// the item (a second live cell) leaves it.
///
/// - A transaction that consumed readable cells of the item and created none
///   freezes it when `freezes` holds for one of them, over the type scripts
///   of the transaction's outputs that carry the unreadable-protocol marker
///   (no readable output is the item: the transaction created none of it).
/// - A transaction that created a readable cell of the item while it is
///   frozen reads it back with its consumed side when
///   `reads_back_with_consumed_side` holds over the type scripts of the cells
///   carrying the marker that it consumed (any of them: not only the ones a
///   freeze made), the created cell's type script, the item, and the item's
///   readable cells it consumed.
///
/// `.cell` has none here: its feed reads the indexer's recorded `dotcell`
/// actions alone (a freeze is its `dotcell:unread`). Cost: an item no read
/// ever refused, one marker read per output of each transaction that
/// consumed and created none of it; a frozen item's readable creations, one
/// walk of the markers for all of them
/// ([`crate::utils::unread::unreadable_inputs_at`]).
fn read_passages(
    state: &AppState,
    item_id: &[u8],
    standard: NftLifecycleStandard,
    located: &[LocatedItemTx],
    created_outputs: &HashMap<Vec<u8>, i16>,
    consumed_by: &HashMap<Vec<u8>, Vec<(Vec<u8>, i16)>>,
) -> Result<HashMap<Vec<u8>, ReadPassage>, ApiRouteError> {
    use ckbadger_indexer::parser::protocol_cell::{
        freezes, reads_back_with_consumed_side, ItemStandard,
    };
    let item_standard = match standard {
        NftLifecycleStandard::DotCell => return Ok(HashMap::new()),
        NftLifecycleStandard::Spore => ItemStandard::Spore,
        NftLifecycleStandard::MnftToken => ItemStandard::MnftToken,
        NftLifecycleStandard::DotBit => ItemStandard::DotbitAccount,
        NftLifecycleStandard::BitCell => ItemStandard::BitCell,
        NftLifecycleStandard::DidCkb => ItemStandard::DidCkb,
    };
    let item = (item_standard, item_id);
    let error = item_read_error(item_id);
    // A stored cell's type script hash (any cell the chain created).
    let type_script = |tx_hash: &[u8], index: i16| -> Result<[u8; 32], ApiRouteError> {
        state
            .append_only_store
            .get_cell_by_outpoint_key(&ckbadger_store::keys::encode_outpoint(tx_hash, index))
            .map_err(error)?
            .and_then(|cell| cell.type_script_hash())
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "item 0x{}: cell 0x{}:{index} has no stored cell with a type script",
                    hex::encode(item_id),
                    hex::encode(tx_hash)
                ))
            })
    };
    let mut order: Vec<&LocatedItemTx> = located.iter().collect();
    order.sort_by_key(|(_, block, index, _)| (*block, *index));
    let mut passages = HashMap::new();
    // The freezes, and the readable creations made while the item is frozen
    // (each with its created output): the way-back rule's candidates.
    let mut frozen = false;
    let mut candidates: Vec<(&LocatedItemTx, i16)> = Vec::new();
    for located_tx in order {
        let (tx_hash, _, _, entry) = located_tx;
        match created_outputs.get(tx_hash).copied() {
            None => {
                let Some(cells) = consumed_by.get(tx_hash) else {
                    continue;
                };
                // The type scripts of its outputs the read refused.
                let mut unread_outputs = Vec::new();
                for index in 0..entry.outputs_count {
                    if state
                        .store
                        .get_unreadable_protocol_outpoint(tx_hash, index)
                        .map_err(error)?
                        .is_some()
                    {
                        unread_outputs.push(type_script(tx_hash, index)?);
                    }
                }
                let mut freeze = false;
                for (cell_tx, cell_index) in cells {
                    let consumed_script = type_script(cell_tx, *cell_index)?;
                    freeze |= freezes(&unread_outputs, &consumed_script, item, std::iter::empty());
                }
                if freeze {
                    passages.insert(tx_hash.clone(), ReadPassage::Freeze);
                    frozen = true;
                }
            }
            Some(output) => {
                if frozen {
                    candidates.push((located_tx, output));
                }
                frozen = false;
            }
        }
    }
    if candidates.is_empty() {
        return Ok(passages);
    }
    let positions: HashSet<(i64, i32)> = candidates
        .iter()
        .map(|((_, block, index, _), _)| (*block, *index))
        .collect();
    let mut unread_inputs = crate::utils::unread::unreadable_inputs_at(
        &state.store,
        &state.append_only_store,
        &positions,
    )
    .map_err(error)?;
    for ((tx_hash, block, index, _), output) in candidates {
        let unread = unread_inputs.remove(&(*block, *index)).ok_or_else(|| {
            ApiError::internal(format!(
                "item 0x{}: the unreadable inputs of block {block} transaction {index} were not \
                 read",
                hex::encode(item_id)
            ))
        })?;
        // Every readable cell of the item the transaction consumed is the
        // item.
        let consumed_items = consumed_by.get(tx_hash).into_iter().flatten().map(|_| item);
        if reads_back_with_consumed_side(
            &unread,
            &type_script(tx_hash, output)?,
            item,
            consumed_items,
        ) {
            passages.insert(tx_hash.clone(), ReadPassage::RereadWithConsumedSide);
        }
    }
    Ok(passages)
}

pub(super) fn collect_nft_item_lifecycle_actions(
    state: &Arc<AppState>,
    nft_id_bytes: &[u8],
    standard: NftLifecycleStandard,
) -> Result<Vec<NftLifecycleRow>, ApiRouteError> {
    let outpoints = match standard {
        NftLifecycleStandard::MnftToken => state
            .store
            .list_mnft_token_outpoints_by_token_id(nft_id_bytes)
            .map_err(|e| ApiError::internal(e.to_string()))?,
        NftLifecycleStandard::DotBit => state
            .store
            .list_dotbit_account_outpoints_by_account_id(nft_id_bytes)
            .map_err(|e| ApiError::internal(e.to_string()))?,
        NftLifecycleStandard::BitCell => state
            .store
            .list_item_outpoints_by_id(ItemById::BitCell, nft_id_bytes)
            .map_err(|e| ApiError::internal(e.to_string()))?,
        NftLifecycleStandard::DidCkb => state
            .store
            .list_item_outpoints_by_id(ItemById::DidCkb, nft_id_bytes)
            .map_err(|e| ApiError::internal(e.to_string()))?,
        NftLifecycleStandard::DotCell => state
            .store
            .list_item_outpoints_by_id(ItemById::DotCell, nft_id_bytes)
            .map_err(|e| ApiError::internal(e.to_string()))?,
        NftLifecycleStandard::Spore => state
            .store
            .list_item_outpoints_by_id(ItemById::Spore, nft_id_bytes)
            .map_err(|e| ApiError::internal(e.to_string()))?,
    };

    // The output of each lifecycle transaction that holds the item's new cell.
    let mut created_outputs: HashMap<Vec<u8>, i16> = HashMap::new();
    let mut consumed_txs: HashSet<Vec<u8>> = HashSet::new();

    let outpoint_refs: Vec<(&[u8], i16)> = outpoints
        .iter()
        .map(|(tx_hash, output_index)| (tx_hash.as_slice(), *output_index))
        .collect();
    let consumed_meta = state
        .store
        .get_consumed_cell_meta_batch(&outpoint_refs, &state.append_only_store)
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let mut consumer_positions = Vec::new();
    // The item's cells each consumer consumed, in `consumer_positions` order.
    let mut consumed_cells: Vec<(Vec<u8>, i16)> = Vec::new();
    for (tx_hash, output_index) in outpoints {
        if let Some(meta) = consumed_meta.get(&(tx_hash.clone(), output_index)) {
            consumer_positions.push(meta.consumer_position());
            consumed_cells.push((tx_hash.clone(), output_index));
        }
        // Rule M (re-sync round E, round 4, J1): a transaction can create
        // two cells of one m-NFT token id (round C, round 2, R1); its created
        // cell is the one created last, the higher output index (it was
        // whichever the out-point order put last). Every other item has one
        // cell an id, so it has one output here.
        created_outputs
            .entry(tx_hash)
            .and_modify(|first| *first = (*first).max(output_index))
            .or_insert(output_index);
    }
    let mut consumed_by: HashMap<Vec<u8>, Vec<(Vec<u8>, i16)>> = HashMap::new();
    for (consumer, cell) in state
        .store
        .consumer_tx_hashes(&consumer_positions)
        .map_err(|e| {
            ApiError::internal(format!(
                "object lifecycle of 0x{}: {e:#}",
                hex::encode(nft_id_bytes)
            ))
        })?
        .into_iter()
        .zip(consumed_cells)
    {
        consumed_txs.insert(consumer.to_vec());
        consumed_by.entry(consumer.to_vec()).or_default().push(cell);
    }

    let mut lifecycle_txs: HashSet<Vec<u8>> = created_outputs.keys().cloned().collect();
    lifecycle_txs.extend(consumed_txs.iter().cloned());
    // Every lifecycle transaction located once; the feeds use the position.
    let hashes: Vec<Vec<u8>> = lifecycle_txs.into_iter().collect();
    let located = locate_item_txs(state, nft_id_bytes, &hashes)?;

    // Only `.cell` and `.bit` name items in their protocol actions: one
    // batched read of every lifecycle transaction's actions.
    let names_items = matches!(
        standard,
        NftLifecycleStandard::DotCell | NftLifecycleStandard::DotBit
    );
    let mut protocol_actions_by_tx = if names_items {
        item_located_txs_protocol_actions(state, nft_id_bytes, &located)?
    } else {
        HashMap::new()
    };
    let passages = read_passages(
        state,
        nft_id_bytes,
        standard,
        &located,
        &created_outputs,
        &consumed_by,
    )?;
    let mut rows = Vec::with_capacity(located.len());
    for (tx_hash, block_number, tx_index, entry) in located {
        let protocol_actions = if names_items {
            protocol_actions_by_tx
                .remove(&tx_hash)
                .expect("every lifecycle transaction's actions were read")
        } else {
            Vec::new()
        };
        let meaning = nft_item_tx_meaning(
            &state.store,
            standard,
            nft_id_bytes,
            &tx_hash,
            created_outputs.get(&tx_hash).copied(),
            consumed_txs.contains(&tx_hash),
            passages.get(&tx_hash).copied().unwrap_or_default(),
            &protocol_actions,
        )?;
        let mut neighbour_actions: Vec<String> = Vec::new();
        if matches!(standard, NftLifecycleStandard::DotBit)
            && meaning.acted_on == ActedOn::Neighbour
        {
            for action in protocol_actions.iter().filter(|a| a.protocol == "dotbit") {
                if !neighbour_actions.contains(&action.action) {
                    neighbour_actions.push(action.action.clone());
                }
            }
        }
        rows.push(NftLifecycleRow {
            tx_hash,
            block_number,
            tx_index,
            entry,
            action: item_action_name(meaning.action),
            protocol_actions: meaning.protocol_actions,
            ring_relink: meaning.ring_relink,
            acted_on: meaning.acted_on,
            neighbour_actions,
        });
    }

    Ok(rows)
}

pub(super) fn build_nft_item_activities_response(
    state: &Arc<AppState>,
    nft_id_bytes: &[u8],
    lifecycle_standard: NftLifecycleStandard,
    limit: i64,
    cursor: Option<(i64, i32)>,
    action_filter: Option<&str>,
) -> Result<CursorPaginatedResponse<MnftItemActivityResponse>, ApiRouteError> {
    // The lifecycle rows carry each transaction's position and entry.
    let lifecycle_rows =
        collect_nft_item_lifecycle_actions(state, nft_id_bytes, lifecycle_standard)?;

    let mut rows = Vec::with_capacity(lifecycle_rows.len());
    for NftLifecycleRow {
        tx_hash,
        block_number,
        tx_index,
        entry: tx_entry,
        action,
        ..
    } in lifecycle_rows
    {
        if action_filter
            .map(|filter| filter != action)
            .unwrap_or(false)
        {
            continue;
        }

        rows.push(MnftItemActivityResponse {
            tx_hash: format!("0x{}", hex::encode(&tx_hash)),
            block_number,
            tx_index,
            timestamp: tx_entry.timestamp.to_string(),
            actions: vec![action.to_string()],
        });
    }

    rows.sort_by(|a, b| {
        b.block_number
            .cmp(&a.block_number)
            .then_with(|| b.tx_index.cmp(&a.tx_index))
            .then_with(|| b.tx_hash.cmp(&a.tx_hash))
    });

    if let Some((cursor_block, cursor_tx_index)) = cursor {
        rows.retain(|row| {
            row.block_number < cursor_block
                || (row.block_number == cursor_block && row.tx_index < cursor_tx_index)
        });
    }

    let has_more = rows.len() as i64 > limit;
    let page: Vec<_> = rows.into_iter().take(limit as usize).collect();
    let next_cursor = if has_more {
        page.last()
            .map(|row| format!("{}:{}", row.block_number, row.tx_index))
    } else {
        None
    };

    Ok(CursorPaginatedResponse::without_total(
        page,
        limit,
        next_cursor,
    ))
}

async fn list_mnft_item_activities(
    State(state): State<Arc<AppState>>,
    Path(object_id): Path<String>,
    Query(params): Query<MnftItemActivitiesParams>,
) -> ApiResult<CursorPaginatedResponse<MnftItemActivityResponse>> {
    let limit = params.limit.clamp(1, 100);
    let action_filter = normalize_activity_action_filter(params.action.as_deref())?;
    let object_id_bytes = decode_mnft_token_id(&object_id)?;
    // Validated before the existence lookup: request shape is a boundary
    // concern, so whether a malformed cursor is reported must not depend on
    // whether the item happens to exist.
    let cursor = params
        .cursor
        .as_deref()
        .map(decode_activity_cursor)
        .transpose()?;

    let entry = state
        .store
        .get_mnft(&object_id_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Object item not found"))?;
    if !matches!(
        entry.standard,
        ckbadger_store::types::ObjectStandard::MnftToken
    ) {
        return Err(ApiError::bad_request(
            "Object item activities currently support mNFT token only",
        ));
    }

    let response = build_nft_item_activities_response(
        &state,
        &object_id_bytes,
        NftLifecycleStandard::MnftToken,
        limit,
        cursor,
        action_filter.as_deref(),
    )?;
    ok(response)
}

async fn get_object_collection(
    State(state): State<Arc<AppState>>,
    Path(collection_id): Path<String>,
) -> ApiResult<NftCollectionDetailResponse> {
    tokio::task::spawn_blocking(move || object_collection_detail(&state, &collection_id))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
}

fn object_collection_detail(
    state: &AppState,
    collection_id: &str,
) -> ApiResult<NftCollectionDetailResponse> {
    let collection_id_bytes = decode_object_collection_id(collection_id)?;

    let agg = get_collection_aggregate(state.store.as_ref(), &collection_id_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let resolved = agg.ok_or_else(|| ApiError::not_found("Object collection not found"))?;
    let activities_count = resolved.activities_count(state, &collection_id_bytes)?;
    let mut own_unread = resolved.cluster_unread;
    let agg = resolved.aggregate;

    let daily = collection_capacity_deltas(
        state.store.as_ref(),
        &collection_id_bytes,
        resolved.source,
        None,
        None,
    )
    .map_err(|e| ApiError::internal(e.to_string()))?;
    let chart =
        build_capacity_history_chart(daily, "Object Collection Capacity History".to_string())
            .map_err(|e| ApiError::internal(e.to_string()))?;
    let owned = latest_capacity_from_chart(&chart).map_err(|error| {
        ApiError::internal(format!(
            "object collection 0x{}: {error}",
            hex::encode(&collection_id_bytes)
        ))
    })?;
    if owned.is_none() && agg.live_count > 0 {
        return Err(ApiError::internal(format!(
            "object collection 0x{} has {} live items but no daily capacity history",
            hex::encode(&collection_id_bytes),
            agg.live_count
        )));
    }
    let (owned_capacity, owned_knowledge) = match owned {
        Some((capacity, knowledge)) => (Some(capacity), Some(knowledge)),
        // A same-day mint and burn deletes its net-zero daily row. With no
        // live items and no remaining deltas, the exact owned totals are zero.
        None => (Some("0".to_string()), Some("0".to_string())),
    };

    let raw_standard = agg.standard.asset_standard().to_string();
    let standard = resolve_collection_standard(&collection_id_bytes, &raw_standard);
    let name = resolve_object_collection_name(&standard, agg.name.as_deref());
    let composition = collection_composition_from_aggregate(&agg, &standard).map_err(|error| {
        ApiError::internal(format!(
            "object collection 0x{} composition: {error}",
            hex::encode(&collection_id_bytes)
        ))
    })?;

    if agg.holders_count < 0 {
        return Err(ApiError::internal(format!(
            "invalid object collection aggregate holders_count: collection_id=0x{}, holders_count={}",
            hex::encode(&collection_id_bytes),
            agg.holders_count
        )));
    }
    let holders_count = agg.holders_count;

    // Enrich with mNFT class/issuer metadata when the collection is an mNFT class.
    let (class_detail, issuer_detail, created_at_block, owner_lock_hash) = if standard == "m-nft" {
        match state
            .store
            .get_mnft(&collection_id_bytes)
            .map_err(|e| ApiError::internal(e.to_string()))?
        {
            Some(class_entry)
                if matches!(
                    class_entry.standard,
                    ckbadger_store::types::ObjectStandard::MnftClass
                ) =>
            {
                let (desc, renderer, total, issued, configure) = match &class_entry.extra {
                    ckbadger_store::types::ObjectExtra::MnftClass {
                        description,
                        renderer,
                        total,
                        issued,
                        configure,
                        ..
                    } => (
                        description.clone(),
                        renderer.clone(),
                        *total,
                        *issued,
                        *configure,
                    ),
                    _ => {
                        return Err(ApiError::internal(format!(
                            "mNFT class entry has wrong extra variant: collection_id=0x{}",
                            hex::encode(&collection_id_bytes)
                        )))
                    }
                };

                let issuer_id = class_entry
                    .collection_id
                    .clone()
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| {
                        ApiError::internal(format!(
                            "mNFT class missing issuer_id: collection_id=0x{}",
                            hex::encode(&collection_id_bytes)
                        ))
                    })?;

                let issuer_detail = if !issuer_id.is_empty() {
                    match state
                        .store
                        .get_mnft(&issuer_id)
                        .map_err(|e| ApiError::internal(e.to_string()))?
                    {
                        Some(issuer_entry) => {
                            let (class_count, set_count, info) = match &issuer_entry.extra {
                                    ckbadger_store::types::ObjectExtra::MnftIssuer {
                                        class_count,
                                        set_count,
                                        info,
                                    } => (*class_count, *set_count, info.clone()),
                                    _ => {
                                        return Err(ApiError::internal(format!(
                                            "mNFT issuer entry has wrong extra variant: issuer_id=0x{}, collection_id=0x{}",
                                            hex::encode(&issuer_id),
                                            hex::encode(&collection_id_bytes)
                                        )))
                                    }
                                };
                            Some(MnftIssuerSummaryResponse {
                                issuer_id: format!("0x{}", hex::encode(&issuer_id)),
                                name: issuer_entry.name,
                                class_count,
                                set_count,
                                info_hex: info.map(|v| format!("0x{}", hex::encode(v))),
                            })
                        }
                        None => None,
                    }
                } else {
                    None
                };

                let class_detail = Some(MnftClassSummaryResponse {
                    class_id: format!("0x{}", hex::encode(&collection_id_bytes)),
                    issuer_id: format!("0x{}", hex::encode(&issuer_id)),
                    name: class_entry.name,
                    description: desc,
                    renderer,
                    total,
                    issued,
                    configure,
                    permissions: super::asset_protocol::mnft_permissions(configure),
                });

                own_unread = class_entry.unread;
                let created_at = Some(class_entry.created_at_block);
                let owner = class_entry
                    .owner_lock_hash
                    .as_ref()
                    .map(|h| format!("0x{}", hex::encode(h)));

                (class_detail, issuer_detail, created_at, owner)
            }
            _ => (None, None, None, None),
        }
    } else {
        (None, None, None, None)
    };

    ok(NftCollectionDetailResponse {
        collection_id: format!("0x{}", hex::encode(&collection_id_bytes)),
        standard,
        name,
        total_count: agg.total_count,
        live_count: agg.live_count,
        holders_count,
        activities_count,
        owned_capacity,
        owned_knowledge,
        composition,
        class_detail,
        issuer_detail,
        created_at_block,
        owner_lock_hash,
        unread_count: agg.unread_count,
        unread: crate::utils::unread::detail_mark(&state.store, own_unread.as_ref()).map_err(
            |e| {
                ApiError::internal(format!(
                    "object collection 0x{}: {e:#}",
                    hex::encode(&collection_id_bytes)
                ))
            },
        )?,
    })
}

fn fetch_identity_collection_entries_by_ids(
    store: &CkbadgerStore,
    collection_id_bytes: &[u8],
    nft_ids: &[Vec<u8>],
    expected_standard: IdentityStandard,
) -> Result<Vec<(Vec<u8>, ckbadger_store::types::IdentityEntry)>, ApiRouteError> {
    let mut out = Vec::with_capacity(nft_ids.len());

    for nft_id in nft_ids {
        // The collection's standard's item of the id: `identity_data` is
        // keyed by the standard and the id.
        let entry = store
            .get_identity(expected_standard, nft_id)
            .map_err(|e| ApiError::internal(e.to_string()))?
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "identity_by_collection index points to missing identity_data entry: collection_id=0x{}, nft_id=0x{}, expected_standard={}",
                    hex::encode(collection_id_bytes),
                    hex::encode(nft_id),
                    expected_standard.as_str()
                ))
            })?;
        out.push((nft_id.clone(), entry));
    }

    Ok(out)
}

/// THE live cell each of `identity_ids`, items of ONE identity standard,
/// answers: of the id's live out points (its by-id rows,
/// [`super::asset_history::item_outpoints`]; liveness by `live_cells`), the
/// one created last by the chain's order: block, then transaction index (the
/// creating transaction's `get_tx_location`), then output index. Round 2
/// after the gate, N1, the ruling: "取最后创建的那个 cell，即 token 已经在用的规则"
/// (the store's token lookup, `get_live_mnft_token_outpoints_by_token_ids`,
/// answers the token's so). A standard whose ids can have two live cells
/// ([`super::asset_history::several_live_cells_an_id`]: did:ckb, the `.bit
/// Cell`, the `.bit` account) keeps ONE row an id, its last event's: a live
/// row's last event is a creation, written from the cell created last, which
/// is live, so the cell answered is the one whose holder the row names. Any
/// other standard (a `.cell` name) has one live cell an id: a second is
/// refused, naming both. An id with no live out point is absent; the
/// creating transaction's location is read only for an id with more than one
/// live out point, and a live out point whose transaction has no location is
/// the store contradicting itself.
pub(super) fn get_live_item_outpoints_by_ids(
    store: &CkbadgerStore,
    append_only_store: &CkbadgerStore,
    standard: IdentityStandard,
    identity_ids: &[Vec<u8>],
) -> Result<LiveItemOutpoints, ApiRouteError> {
    let lifecycle = NftLifecycleStandard::of_identity(standard);
    let item = standard.as_str();
    let mut identity_by_outpoint: HashMap<CellOutpoint, Vec<u8>> = HashMap::new();
    for identity_id in identity_ids {
        let outpoints = super::asset_history::item_outpoints(store, identity_id, lifecycle)
            .map_err(|e| ApiError::internal(format!("{e:#}")))?;
        for outpoint in outpoints {
            if identity_by_outpoint
                .insert(outpoint.clone(), identity_id.clone())
                .is_some()
            {
                return Err(ApiError::internal(format!(
                    "{item} outpoint belongs to multiple items: outpoint=0x{}:{}",
                    hex::encode(&outpoint.0),
                    outpoint.1
                )));
            }
        }
    }

    let outpoint_refs = identity_by_outpoint
        .keys()
        .map(|(tx_hash, output_index)| (tx_hash.as_slice(), *output_index))
        .collect::<Vec<_>>();
    let live_cells = store
        .get_cells_batch(&outpoint_refs, append_only_store)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let mut live: HashMap<Vec<u8>, Vec<CellOutpoint>> = HashMap::with_capacity(identity_ids.len());
    for ((tx_hash, output_index), _cell) in live_cells {
        let identity_id = identity_by_outpoint
            .get(&(tx_hash.clone(), output_index))
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "live {item} outpoint missing reverse lookup: outpoint=0x{}:{}",
                    hex::encode(&tx_hash),
                    output_index
                ))
            })?;
        live.entry(identity_id.clone())
            .or_default()
            .push((tx_hash, output_index));
    }

    let several = super::asset_history::several_live_cells_an_id(lifecycle);
    let mut result = HashMap::with_capacity(live.len());
    for (identity_id, outpoints) in live {
        let answered = if outpoints.len() == 1 || several {
            created_last(store, item, &identity_id, outpoints)?
        } else {
            let (first, second) = (&outpoints[0], &outpoints[1]);
            return Err(ApiError::internal(format!(
                "{item} item has multiple live outpoints: id=0x{}, first=0x{}:{}, \
                 second=0x{}:{}",
                hex::encode(&identity_id),
                hex::encode(&first.0),
                first.1,
                hex::encode(&second.0),
                second.1
            )));
        };
        result.insert(identity_id, answered);
    }
    Ok(result)
}

/// Of an item's live out points, the one created last: block, then
/// transaction index, then output index. One out point is the answer as it
/// is (no location read: one live cell an id costs no extra read).
fn created_last(
    store: &CkbadgerStore,
    item: &str,
    identity_id: &[u8],
    outpoints: Vec<CellOutpoint>,
) -> Result<CellOutpoint, ApiRouteError> {
    if let [one] = outpoints.as_slice() {
        return Ok(one.clone());
    }
    let mut last: Option<((i64, i32, i16), CellOutpoint)> = None;
    for outpoint in outpoints {
        let (block, tx_index) = store
            .get_tx_location(&outpoint.0)
            .map_err(|e| ApiError::internal(e.to_string()))?
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "live {item} out point 0x{}:{} of id 0x{} has no transaction location: \
                     the store contradicts itself",
                    hex::encode(&outpoint.0),
                    outpoint.1,
                    hex::encode(identity_id)
                ))
            })?;
        let place = (block, tx_index, outpoint.1);
        let later = match &last {
            Some((at, _)) => place > *at,
            None => true,
        };
        if later {
            last = Some((place, outpoint));
        }
    }
    last.map(|(_, outpoint)| outpoint).ok_or_else(|| {
        ApiError::internal(format!(
            "{item} id 0x{} has no live out point to answer",
            hex::encode(identity_id)
        ))
    })
}

fn fetch_nft_collection_entries_by_ids(
    store: &CkbadgerStore,
    collection_id_bytes: &[u8],
    nft_ids: &[Vec<u8>],
) -> Result<Vec<(Vec<u8>, ckbadger_store::types::ObjectEntry)>, ApiRouteError> {
    let entries = store
        .get_mnfts_batch(nft_ids)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let mut out = Vec::with_capacity(entries.len());

    for (nft_id, entry_opt) in entries {
        let entry = entry_opt.ok_or_else(|| {
            ApiError::internal(format!(
                "nft_by_collection index points to missing nft_data entry: collection_id=0x{}, nft_id=0x{}",
                hex::encode(collection_id_bytes),
                hex::encode(&nft_id)
            ))
        })?;
        if !nft_entry_matches_collection(collection_id_bytes, &entry) {
            return Err(ApiError::internal(format!(
                "nft_by_collection index mismatch: collection_id=0x{}, nft_id=0x{}, entry_standard={}, entry_collection_id={}",
                hex::encode(collection_id_bytes),
                hex::encode(&nft_id),
                entry.standard.as_str(),
                entry
                    .collection_id
                    .as_ref()
                    .map(|id| format!("0x{}", hex::encode(id)))
                    .unwrap_or_else(|| "null".to_string())
            )));
        }
        out.push((nft_id, entry));
    }

    Ok(out)
}

/// Shared identity item listing logic for dotbit and did:ckb collections.
///
/// Called by both the `/assets/objects/{collection_id}/items` handler and
/// the `/assets/identities/{collection_id}/items` handler.
#[allow(clippy::too_many_arguments)]
pub(crate) fn list_identity_items_inner(
    store: &CkbadgerStore,
    append_only_store: &CkbadgerStore,
    network: &str,
    collection_id_bytes: &[u8],
    limit: i64,
    cursor_bytes: Option<Vec<u8>>,
    search_lower: Option<&str>,
    status_filter: NftItemStatusFilter,
    agg: &CollectionAggregate,
) -> ApiResult<CursorPaginatedResponse<CollectionItemResponse>> {
    let identity_standard = identity_sentinel_standard(collection_id_bytes).ok_or_else(|| {
        ApiError::internal(format!(
            "unsupported identity collection sentinel: collection_id=0x{}",
            hex::encode(collection_id_bytes)
        ))
    })?;

    let mut matched_items: Vec<(Vec<u8>, ckbadger_store::types::IdentityEntry)> =
        Vec::with_capacity((limit + 1) as usize);

    if search_lower.is_some() || !matches!(status_filter, NftItemStatusFilter::All) {
        let scan_batch_size = (limit * 4).clamp(64, 400) as usize;
        let mut scan_cursor = cursor_bytes.clone();

        loop {
            let nft_ids = store
                .list_identity_ids_by_collection(
                    collection_id_bytes,
                    scan_cursor.as_deref(),
                    scan_batch_size,
                )
                .map_err(|e| ApiError::internal(e.to_string()))?;

            if nft_ids.is_empty() {
                break;
            }

            let entries = fetch_identity_collection_entries_by_ids(
                store,
                collection_id_bytes,
                &nft_ids,
                identity_standard,
            )?;

            for (nft_id, entry) in entries {
                let status_match = match status_filter {
                    NftItemStatusFilter::All => true,
                    NftItemStatusFilter::Live => entry.is_live,
                    NftItemStatusFilter::Recycled => !entry.is_live,
                };
                if !status_match {
                    continue;
                }

                if let Some(search) = search_lower {
                    let name_match = entry
                        .name
                        .as_deref()
                        .map(|name| name.to_ascii_lowercase().contains(search))
                        .unwrap_or(false);
                    let nft_id_hex = hex::encode(&nft_id);
                    let id_match =
                        nft_id_hex.contains(search) || format!("0x{nft_id_hex}").contains(search);
                    if !name_match && !id_match {
                        continue;
                    }
                }

                matched_items.push((nft_id, entry));
                if matched_items.len() > limit as usize {
                    break;
                }
            }

            if matched_items.len() > limit as usize || nft_ids.len() < scan_batch_size {
                break;
            }

            scan_cursor = nft_ids.last().cloned();
        }
    } else {
        let nft_ids = store
            .list_identity_ids_by_collection(
                collection_id_bytes,
                cursor_bytes.as_deref(),
                (limit + 1) as usize,
            )
            .map_err(|e| ApiError::internal(e.to_string()))?;

        let entries = fetch_identity_collection_entries_by_ids(
            store,
            collection_id_bytes,
            &nft_ids,
            identity_standard,
        )?;
        matched_items.extend(entries);
    }

    let has_more = matched_items.len() as i64 > limit;
    let page_items: Vec<(Vec<u8>, ckbadger_store::types::IdentityEntry)> =
        matched_items.into_iter().take(limit as usize).collect();

    let mut rows = Vec::with_capacity(page_items.len());

    if identity_standard == IdentityStandard::DotBit {
        // Resolve live outpoints for dotbit accounts
        let live_account_ids: Vec<Vec<u8>> = page_items
            .iter()
            .filter(|(_, entry)| {
                crate::utils::unread::reads_live(entry.is_live, entry.unread.as_ref())
            })
            .map(|(nft_id, _)| nft_id.clone())
            .collect();
        let live_outpoints = get_live_item_outpoints_by_ids(
            store,
            append_only_store,
            IdentityStandard::DotBit,
            &live_account_ids,
        )?;

        for (nft_id, entry) in &page_items {
            let (expired_at, registered_at, status) = match &entry.extra {
                ckbadger_store::types::IdentityExtra::DotBit {
                    expired_at,
                    registered_at,
                    status,
                } => (*expired_at, *registered_at, *status),
                _ => (None, None, None),
            };

            let (tx_hash, output_index) = if crate::utils::unread::reads_live(
                entry.is_live,
                entry.unread.as_ref(),
            ) {
                match live_outpoints.get(nft_id) {
                    Some((tx_hash, output_index)) => (
                        Some(format!("0x{}", hex::encode(tx_hash))),
                        Some(*output_index),
                    ),
                    None => {
                        return Err(ApiError::internal(format!(
                            "live dotbit account missing outpoint index: collection_id=0x{}, nft_id=0x{}",
                            hex::encode(collection_id_bytes),
                            hex::encode(nft_id)
                        )));
                    }
                }
            } else {
                (None, None)
            };

            let (owner_lock_hash, owner_address) =
                item_owner(store, entry.owner_lock_hash.as_deref(), network)?;
            rows.push(CollectionItemRow {
                nft_id: format!("0x{}", hex::encode(nft_id)),
                name: entry.name.clone(),
                standard: "dotbit".to_string(),
                owner_lock_hash,
                owner_address,
                owner_hash_prefix: None,
                did: None,
                is_live: entry.is_live,
                created_at_block: entry.created_at_block,
                expired_at,
                registered_at,
                status,
                tx_hash,
                output_index,
                token_index: None,
                unread: crate::utils::unread::row_mark(entry.unread.as_ref()),
            });
        }
    } else if identity_standard == IdentityStandard::BitCell {
        let live_identity_ids: Vec<Vec<u8>> = page_items
            .iter()
            .filter(|(_, entry)| {
                crate::utils::unread::reads_live(entry.is_live, entry.unread.as_ref())
            })
            .map(|(identity_id, _)| identity_id.clone())
            .collect();
        let live_outpoints = get_live_item_outpoints_by_ids(
            store,
            append_only_store,
            IdentityStandard::BitCell,
            &live_identity_ids,
        )?;

        for (identity_id, entry) in &page_items {
            let expired_at = match &entry.extra {
                ckbadger_store::types::IdentityExtra::BitCell { expired_at, .. } => {
                    Some(*expired_at)
                }
                _ => {
                    return Err(ApiError::internal(format!(
                        ".bit Cell identity has wrong extra variant: identity_id=0x{}",
                        hex::encode(identity_id)
                    )))
                }
            };
            let (tx_hash, output_index) =
                if crate::utils::unread::reads_live(entry.is_live, entry.unread.as_ref()) {
                    let (tx_hash, output_index) =
                        live_outpoints.get(identity_id).ok_or_else(|| {
                            ApiError::internal(format!(
                                "live .bit Cell identity missing outpoint index: identity_id=0x{}",
                                hex::encode(identity_id)
                            ))
                        })?;
                    (
                        Some(format!("0x{}", hex::encode(tx_hash))),
                        Some(*output_index),
                    )
                } else {
                    (None, None)
                };

            let (owner_lock_hash, owner_address) =
                item_owner(store, entry.owner_lock_hash.as_deref(), network)?;
            rows.push(CollectionItemRow {
                nft_id: format!("0x{}", hex::encode(identity_id)),
                name: entry.name.clone(),
                standard: IdentityStandard::BitCell.asset_standard().to_string(),
                owner_lock_hash,
                owner_address,
                owner_hash_prefix: None,
                did: None,
                is_live: entry.is_live,
                created_at_block: entry.created_at_block,
                expired_at,
                registered_at: None,
                status: None,
                tx_hash,
                output_index,
                token_index: None,
                unread: crate::utils::unread::row_mark(entry.unread.as_ref()),
            });
        }
    } else if identity_standard == IdentityStandard::DotCell {
        let resolver = super::identities::DotCellPartyResolver::new(store, network);
        let live_identity_ids: Vec<Vec<u8>> = page_items
            .iter()
            .filter(|(_, entry)| {
                crate::utils::unread::reads_live(entry.is_live, entry.unread.as_ref())
            })
            .map(|(identity_id, _)| identity_id.clone())
            .collect();
        let live_outpoints = get_live_item_outpoints_by_ids(
            store,
            append_only_store,
            IdentityStandard::DotCell,
            &live_identity_ids,
        )?;

        for (identity_id, entry) in &page_items {
            // The owner at the width the name's data stores it (store layout
            // 15, lane "protocol drift", V): a prefix under layout 3, the
            // whole lock hash under layout 4.
            let (expired_at, owner_party) = match &entry.extra {
                ckbadger_store::types::IdentityExtra::DotCell {
                    expired_at, owner, ..
                } => (Some(*expired_at), *owner),
                _ => {
                    return Err(ApiError::internal(format!(
                        ".cell identity has wrong extra variant: identity_id=0x{}",
                        hex::encode(identity_id)
                    )))
                }
            };
            let (tx_hash, output_index) =
                if crate::utils::unread::reads_live(entry.is_live, entry.unread.as_ref()) {
                    let (tx_hash, output_index) =
                        live_outpoints.get(identity_id).ok_or_else(|| {
                            ApiError::internal(format!(
                                "live .cell name missing outpoint index: identity_id=0x{}",
                                hex::encode(identity_id)
                            ))
                        })?;
                    (
                        Some(format!("0x{}", hex::encode(tx_hash))),
                        Some(*output_index),
                    )
                } else {
                    (None, None)
                };
            // The owner as the name's data stores it, resolved by the one
            // resolution of a name's party.
            let owner = resolver.resolve_party(&owner_party)?;
            rows.push(CollectionItemRow {
                nft_id: format!("0x{}", hex::encode(identity_id)),
                name: entry.name.clone(),
                standard: IdentityStandard::DotCell.asset_standard().to_string(),
                owner_lock_hash: owner.lock_hash,
                owner_address: owner.address,
                owner_hash_prefix: Some(owner.hash_prefix),
                did: None,
                is_live: entry.is_live,
                created_at_block: entry.created_at_block,
                expired_at,
                registered_at: None,
                status: None,
                tx_hash,
                output_index,
                token_index: None,
                unread: crate::utils::unread::row_mark(entry.unread.as_ref()),
            });
        }
    } else {
        // did:ckb — no outpoint resolution needed
        for (nft_id, entry) in &page_items {
            if !matches!(entry.extra, ckbadger_store::types::IdentityExtra::DidCkb) {
                return Err(ApiError::internal(format!(
                    "did:ckb identity has wrong extra variant: identity_id=0x{}",
                    hex::encode(nft_id)
                )));
            }
            let (owner_lock_hash, owner_address) =
                item_owner(store, entry.owner_lock_hash.as_deref(), network)?;
            let did = super::asset_protocol::did_ckb_string(nft_id).map_err(|e| {
                ApiError::internal(format!("did:ckb item 0x{}: {e}", hex::encode(nft_id)))
            })?;
            rows.push(CollectionItemRow {
                nft_id: format!("0x{}", hex::encode(nft_id)),
                name: entry.name.clone(),
                standard: "did_ckb".to_string(),
                owner_lock_hash,
                owner_address,
                owner_hash_prefix: None,
                did: Some(did),
                is_live: entry.is_live,
                created_at_block: entry.created_at_block,
                expired_at: None,
                registered_at: None,
                status: None,
                tx_hash: None,
                output_index: None,
                token_index: None,
                unread: crate::utils::unread::row_mark(entry.unread.as_ref()),
            });
        }
    }

    let next_cursor = if has_more {
        page_items
            .last()
            .map(|(id, _)| format!("0x{}", hex::encode(id)))
    } else {
        None
    };

    let rows = with_created_block_timestamps(store, rows)?;
    if search_lower.is_some() {
        ok(CursorPaginatedResponse::without_total(
            rows,
            limit,
            next_cursor,
        ))
    } else {
        let total = match status_filter {
            NftItemStatusFilter::All => agg.total_count,
            NftItemStatusFilter::Live => agg.live_count,
            NftItemStatusFilter::Recycled => {
                agg.total_count
                    .checked_sub(agg.live_count)
                    .ok_or_else(|| {
                        ApiError::internal(format!(
                            "invalid identity collection aggregate counts: collection_id=0x{}, total_count={}, live_count={}",
                            hex::encode(collection_id_bytes),
                            agg.total_count,
                            agg.live_count
                        ))
                    })?
            }
        };
        ok(CursorPaginatedResponse::new(
            rows,
            total,
            limit,
            next_cursor,
        ))
    }
}

/// Item rows of a Spore/DOB cluster collection.
///
/// Rows come from [`super::spore::select_cluster_spore_page`] — the same
/// source `/spore/clusters/{id}/spores` serves — so rows and the
/// cluster-aggregate totals reported next to them always describe the same
/// set of member spores.
///
/// This endpoint's cursor contract is a bare item id (shared with the mNFT
/// and identity branches), so the cursor is resolved to its position in the
/// cluster's `(created_at_block DESC, id ASC)` order before paging. A cursor
/// naming an item that is not a member of this collection is a client error,
/// not a silent page-one restart.
fn list_spore_cluster_items(
    state: &AppState,
    collection_id: &[u8],
    limit: i64,
    cursor_bytes: Option<Vec<u8>>,
    search_lower: Option<&str>,
    status_filter: NftItemStatusFilter,
    agg: &CollectionAggregate,
) -> ApiResult<CursorPaginatedResponse<CollectionItemResponse>> {
    let guard = super::spore::load_spore_cache(state)?;
    let cache = guard
        .as_ref()
        .as_ref()
        .expect("load_spore_cache returns Err when the cache is absent");

    let cursor_position = match cursor_bytes.as_deref() {
        None => None,
        Some(item_id) => Some(
            super::spore::find_cluster_spore_position(cache, collection_id, item_id).ok_or_else(
                || {
                    ApiError::bad_request(format!(
                        "Invalid object items cursor: item 0x{} is not in collection 0x{}",
                        hex::encode(item_id),
                        hex::encode(collection_id)
                    ))
                },
            )?,
        ),
    };

    let selected = super::spore::select_cluster_spore_page(
        cache,
        collection_id,
        limit as usize,
        cursor_position.as_ref(),
        |spore_id, entry| {
            nft_item_matches_status(status_filter, entry)
                && nft_item_matches_search(search_lower, spore_id, entry)
        },
    );

    let has_more = selected.len() as i64 > limit;
    let page_items: Vec<_> = selected.into_iter().take(limit as usize).collect();

    let rows: Vec<CollectionItemRow> = page_items
        .iter()
        .map(|(spore_id, entry)| {
            let (owner_lock_hash, owner_address) = item_owner(
                &state.store,
                entry.owner_lock_hash.as_deref(),
                &state.ckb_network,
            )?;
            Ok(CollectionItemRow {
                nft_id: format!("0x{}", hex::encode(spore_id)),
                name: entry.name.clone(),
                standard: entry.standard.asset_standard().to_string(),
                owner_lock_hash,
                owner_address,
                owner_hash_prefix: None,
                did: None,
                is_live: entry.is_live,
                created_at_block: entry.created_at_block,
                expired_at: None,
                registered_at: None,
                status: None,
                // Spores carry their creation outpoint's tx hash, exactly like
                // /spore/clusters/{id}/spores; ObjectEntry has no output_index.
                tx_hash: Some(format!("0x{}", hex::encode(&entry.created_at_tx))),
                output_index: None,
                token_index: None,
                unread: crate::utils::unread::row_mark(entry.unread.as_ref()),
            })
        })
        .collect::<Result<_, ApiRouteError>>()?;

    let next_cursor = if has_more {
        page_items
            .last()
            .map(|(spore_id, _)| format!("0x{}", hex::encode(spore_id)))
    } else {
        None
    };

    let rows = with_created_block_timestamps(&state.store, rows)?;
    if search_lower.is_some() {
        return ok(CursorPaginatedResponse::without_total(
            rows,
            limit,
            next_cursor,
        ));
    }

    let total = collection_total_for_status(status_filter, agg, collection_id)?;
    ok(CursorPaginatedResponse::new(
        rows,
        total,
        limit,
        next_cursor,
    ))
}

/// Total item count reported alongside a status-filtered item page.
///
/// `recycled` is `total - live`; a negative result means the aggregate itself
/// is corrupt, which is reported rather than clamped.
fn collection_total_for_status(
    status_filter: NftItemStatusFilter,
    agg: &CollectionAggregate,
    collection_id: &[u8],
) -> Result<i64, ApiRouteError> {
    match status_filter {
        NftItemStatusFilter::All => Ok(agg.total_count),
        NftItemStatusFilter::Live => Ok(agg.live_count),
        NftItemStatusFilter::Recycled => agg
            .total_count
            .checked_sub(agg.live_count)
            .filter(|recycled| *recycled >= 0)
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "invalid object collection aggregate counts: collection_id=0x{}, total_count={}, live_count={}",
                    hex::encode(collection_id),
                    agg.total_count,
                    agg.live_count
                ))
            }),
    }
}

async fn list_object_collection_items(
    State(state): State<Arc<AppState>>,
    Path(collection_id): Path<String>,
    Query(params): Query<ObjectItemsParams>,
) -> ApiResult<CursorPaginatedResponse<CollectionItemResponse>> {
    let limit = params.limit.clamp(1, 100);
    let collection_id_bytes = decode_object_collection_id(&collection_id)?;
    let search_lower = normalize_nft_items_search(params.search.as_deref());
    let status_filter = normalize_nft_items_status(params.status.as_deref())?;
    let cursor_bytes = params
        .cursor
        .as_deref()
        .map(decode_object_item_cursor)
        .transpose()?;

    let resolved = get_collection_aggregate(state.store.as_ref(), &collection_id_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Object collection not found"))?;
    let agg = resolved.aggregate;

    // Item rows must come from the row source that owns this collection's
    // members — the same source its aggregate/total came from.
    match resolved.source {
        ObjectCollectionSource::Identity => {
            return list_identity_items_inner(
                state.store.as_ref(),
                state.append_only_store.as_ref(),
                &state.ckb_network,
                &collection_id_bytes,
                limit,
                cursor_bytes,
                search_lower.as_deref(),
                status_filter,
                &agg,
            );
        }
        ObjectCollectionSource::SporeCluster => {
            return list_spore_cluster_items(
                &state,
                &collection_id_bytes,
                limit,
                cursor_bytes,
                search_lower.as_deref(),
                status_filter,
                &agg,
            );
        }
        ObjectCollectionSource::Mnft => {}
    }

    let mut matched_items: Vec<(Vec<u8>, ckbadger_store::types::ObjectEntry)> =
        Vec::with_capacity((limit + 1) as usize);

    if search_lower.is_some() || !matches!(status_filter, NftItemStatusFilter::All) {
        let scan_batch_size = (limit * 4).clamp(64, 400) as usize;
        let mut scan_cursor = cursor_bytes;

        loop {
            let nft_ids = state
                .store
                .list_mnft_ids_by_collection(
                    &collection_id_bytes,
                    scan_cursor.as_deref(),
                    scan_batch_size,
                )
                .map_err(|e| ApiError::internal(e.to_string()))?;

            if nft_ids.is_empty() {
                break;
            }

            for (nft_id, entry) in fetch_nft_collection_entries_by_ids(
                state.store.as_ref(),
                &collection_id_bytes,
                &nft_ids,
            )? {
                if !nft_item_matches_status(status_filter, &entry) {
                    continue;
                }

                if !nft_item_matches_search(search_lower.as_deref(), &nft_id, &entry) {
                    continue;
                }

                matched_items.push((nft_id, entry));
                if matched_items.len() > limit as usize {
                    break;
                }
            }

            if matched_items.len() > limit as usize || nft_ids.len() < scan_batch_size {
                break;
            }

            scan_cursor = nft_ids.last().cloned();
        }
    } else {
        let nft_ids = state
            .store
            .list_mnft_ids_by_collection(
                &collection_id_bytes,
                cursor_bytes.as_deref(),
                (limit + 1) as usize,
            )
            .map_err(|e| ApiError::internal(e.to_string()))?;

        matched_items.extend(fetch_nft_collection_entries_by_ids(
            state.store.as_ref(),
            &collection_id_bytes,
            &nft_ids,
        )?);
    }

    let has_more = matched_items.len() as i64 > limit;
    let page_items: Vec<(Vec<u8>, ckbadger_store::types::ObjectEntry)> =
        matched_items.into_iter().take(limit as usize).collect();

    let mnft_live_token_ids: Vec<Vec<u8>> = page_items
        .iter()
        .filter_map(|(nft_id, entry)| {
            (matches!(
                entry.standard,
                ckbadger_store::types::ObjectStandard::MnftToken
            ) && crate::utils::unread::reads_live(entry.is_live, entry.unread.as_ref()))
            .then_some(nft_id.clone())
        })
        .collect();
    let mnft_live_outpoints = state
        .store
        .get_live_mnft_token_outpoints_by_token_ids(&mnft_live_token_ids, &state.append_only_store)
        .map_err(|e| ApiError::internal(e.to_string()))?;

    // An m-NFT token has no name of its own; its row reads as its class's
    // name and its index ("Santa Claus #0", OB-K3) — the class name the
    // collection detail reports.
    let class_name =
        resolve_object_collection_name(agg.standard.asset_standard(), agg.name.as_deref());
    let mut rows = Vec::with_capacity(page_items.len());
    for (nft_id, entry) in &page_items {
        // A class's member index lists only its tokens (both sync paths).
        let token_index = match &entry.extra {
            ckbadger_store::types::ObjectExtra::MnftToken { token_index, .. } => *token_index,
            other => {
                return Err(ApiError::internal(format!(
                    "mNFT class member is not a token: collection_id=0x{}, nft_id=0x{}, extra={other:?}",
                    hex::encode(&collection_id_bytes),
                    hex::encode(nft_id)
                )))
            }
        };
        let (tx_hash, output_index) =
            if crate::utils::unread::reads_live(entry.is_live, entry.unread.as_ref()) {
                let (tx_hash, output_index) = mnft_live_outpoints.get(nft_id).ok_or_else(|| {
                    ApiError::internal(format!(
                        "live mNFT token missing outpoint index: collection_id=0x{}, nft_id=0x{}",
                        hex::encode(&collection_id_bytes),
                        hex::encode(nft_id)
                    ))
                })?;
                (
                    Some(format!("0x{}", hex::encode(tx_hash))),
                    Some(*output_index),
                )
            } else {
                (None, None)
            };

        let (owner_lock_hash, owner_address) = item_owner(
            &state.store,
            entry.owner_lock_hash.as_deref(),
            &state.ckb_network,
        )?;
        rows.push(CollectionItemRow {
            nft_id: format!("0x{}", hex::encode(nft_id)),
            name: class_name.clone(),
            standard: entry.standard.asset_standard().to_string(),
            owner_lock_hash,
            owner_address,
            owner_hash_prefix: None,
            did: None,
            is_live: entry.is_live,
            created_at_block: entry.created_at_block,
            expired_at: None,
            registered_at: None,
            status: None,
            tx_hash,
            output_index,
            token_index: Some(token_index),
            unread: crate::utils::unread::row_mark(entry.unread.as_ref()),
        });
    }

    let next_cursor = if has_more {
        page_items
            .last()
            .map(|(id, _)| format!("0x{}", hex::encode(id)))
    } else {
        None
    };

    let rows = with_created_block_timestamps(&state.store, rows)?;
    if search_lower.is_some() {
        ok(CursorPaginatedResponse::without_total(
            rows,
            limit,
            next_cursor,
        ))
    } else {
        let total = collection_total_for_status(status_filter, &agg, &collection_id_bytes)?;
        ok(CursorPaginatedResponse::new(
            rows,
            total,
            limit,
            next_cursor,
        ))
    }
}

fn collect_nft_collection_holder_counts(
    store: &CkbadgerStore,
    collection_id_bytes: &[u8],
) -> Result<HashMap<Vec<u8>, i64>, ApiRouteError> {
    let rows = if is_identity_sentinel(collection_id_bytes) {
        store.list_identity_owner_counts(collection_id_bytes)
    } else {
        store.list_mnft_collection_owner_counts(collection_id_bytes)
    }
    .map_err(|e| ApiError::internal(e.to_string()))?;
    let mut holder_counts: HashMap<Vec<u8>, i64> = HashMap::with_capacity(rows.len());
    for (lock_hash, count) in rows {
        if count <= 0 {
            continue;
        }
        if holder_counts.insert(lock_hash.clone(), count).is_some() {
            return Err(ApiError::internal(format!(
                "duplicate object collection owner counter key while collecting holders: collection_id=0x{}, lock_hash=0x{}",
                hex::encode(collection_id_bytes),
                hex::encode(&lock_hash)
            )));
        }
    }

    Ok(holder_counts)
}

fn list_object_collection_holders_ranked(
    store: &CkbadgerStore,
    collection_id_bytes: &[u8],
) -> Result<Vec<(Vec<u8>, i64)>, ApiRouteError> {
    let mut holders: Vec<(Vec<u8>, i64)> =
        collect_nft_collection_holder_counts(store, collection_id_bytes)?
            .into_iter()
            .collect();
    holders.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Ok(holders)
}

/// The read view's tip, number and hash, as a part of a cache key (lane exactness, part A, A3): a value cached
/// under it was read at that block, so a request at another block reads its own.
pub(crate) fn view_tip_key(store: &CkbadgerStore) -> Result<String, ApiRouteError> {
    Ok(
        match store
            .get_sync_tip_block()
            .map_err(|e| ApiError::internal(e.to_string()))?
        {
            Some((number, header)) => format!("{number}:{}", hex::encode(header.hash)),
            None => "no-tip".to_string(),
        },
    )
}

fn list_object_collection_holders_ranked_cached(
    store: &CkbadgerStore,
    mem_cache: &InMemoryCache,
    collection_id_bytes: &[u8],
) -> Result<Vec<(Vec<u8>, i64)>, ApiRouteError> {
    // keyed by the read view's tip, so the ranking a page is cut from and the total beside it are
    // read in one view (lane exactness, part A, A3: a 30 s entry could serve the ranking of an older block)
    let cache_key = format!(
        "assets:nft_collection_holders_ranked:0x{}:{}",
        hex::encode(collection_id_bytes),
        view_tip_key(store)?
    );
    if let Some(cached) = mem_cache.get::<Vec<(Vec<u8>, i64)>>(&cache_key) {
        return Ok(cached);
    }

    let holders = list_object_collection_holders_ranked(store, collection_id_bytes)?;
    mem_cache.set(&cache_key, &holders, NFT_HOLDER_LIST_CACHE_TTL);
    Ok(holders)
}

async fn list_object_collection_holders(
    State(state): State<Arc<AppState>>,
    Path(collection_id): Path<String>,
    Query(params): Query<CollectionHoldersParams>,
) -> ApiResult<CollectionHoldersPage<CollectionHolderResponse>> {
    let limit = params.limit.clamp(1, 100) as usize;
    let collection_id_bytes = decode_object_collection_id(&collection_id)?;
    let cursor = params
        .cursor
        .as_deref()
        .map(decode_object_collection_holders_cursor)
        .transpose()?;

    let agg = get_collection_aggregate(state.store.as_ref(), &collection_id_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Object collection not found"))?
        .aggregate;
    if agg.holders_count < 0 {
        return Err(ApiError::internal(format!(
            "invalid object collection aggregate holders_count: collection_id=0x{}, holders_count={}",
            hex::encode(&collection_id_bytes),
            agg.holders_count
        )));
    }

    let holders = list_object_collection_holders_ranked_cached(
        state.store.as_ref(),
        &state.mem_cache,
        &collection_id_bytes,
    )?;

    let total = agg.holders_count;
    let live_items = crate::response::ranking_live_items(
        &holders,
        &format!("object collection 0x{}", hex::encode(&collection_id_bytes)),
    )?;
    // the page starts after the cursor's place in this view's ranking (lane exactness, part A2, S1)
    let start_idx = crate::response::ranked_page_start(&holders, cursor.as_ref());

    let page: Vec<_> = holders.iter().skip(start_idx).take(limit + 1).collect();
    let has_more = page.len() > limit;
    let page: Vec<_> = page.into_iter().take(limit).collect();

    let next_cursor = if has_more {
        page.last()
            .map(|(lock_hash, count)| format!("{}:{}", count, hex::encode(lock_hash)))
    } else {
        None
    };

    let mut names = crate::utils::ScriptNamer::new(&state.store);
    let rows: Vec<CollectionHolderResponse> = page
        .into_iter()
        .map(|(lock_hash, count)| {
            holder_row(
                state.store.as_ref(),
                &mut names,
                lock_hash,
                *count,
                &state.ckb_network,
            )
        })
        .collect::<Result<_, ApiRouteError>>()?;

    ok(CollectionHoldersPage {
        page: CursorPaginatedResponse::new(rows, total, limit as i64, next_cursor),
        // the cursor's position in the ranking read in this request's view, plus one
        first_rank: start_idx as u64 + 1,
        // the whole a holder's share is of, from the same ranking (polish lane K, 4.3)
        live_items,
    })
}

async fn list_object_collection_activities(
    State(state): State<Arc<AppState>>,
    Path(collection_id): Path<String>,
    Query(params): Query<CollectionActivitiesParams>,
) -> ApiResult<CursorPaginatedResponse<CollectionActivityResponse>> {
    let limit = params.limit.clamp(1, 100);
    let collection_id_bytes = decode_object_collection_id(&collection_id)?;
    let cursor = params
        .cursor
        .as_deref()
        .map(decode_activity_cursor)
        .transpose()?;
    let action_filter = normalize_activity_action_filter(params.action.as_deref())?;

    // Validate collection exists
    let _agg = get_collection_aggregate(state.store.as_ref(), &collection_id_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Object collection not found"))?;

    // Rows keyed by position are canonical by construction.
    let (results, headers, _) = nft_collection_activity_page(
        state.store.as_ref(),
        &collection_id_bytes,
        (limit as usize) + 1,
        cursor,
        action_filter.as_deref(),
    )
    .map_err(|e| ApiError::internal(e.to_string()))?;

    let has_more = results.len() as i64 > limit;
    let page =
        collection_activity_responses(results.into_iter().take(limit as usize).collect(), &headers)
            .map_err(|e| ApiError::internal(e.to_string()))?;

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

/// Collection insights for `/assets/objects/{id}` (OB-K2).
///
/// A Spore cluster has one insights producer, DOB genetics included
/// ([`super::asset_genetics::cluster_insights`]). m-NFT classes and identity
/// collections hold no DOB items, so their genetics block reports every live
/// item as non-DOB: zero eligible, zero decoded/pending/failed, an empty trait
/// list, `complete = true` (there is nothing to decode) — the same values
/// Spore insights give a cluster with no DOB items.
async fn get_object_collection_insights(
    State(state): State<Arc<AppState>>,
    Path(collection_id): Path<String>,
) -> ApiResult<serde_json::Value> {
    tokio::task::spawn_blocking(move || {
        let collection_id_bytes = decode_object_collection_id(&collection_id)?;
        let resolved = get_collection_aggregate(state.store.as_ref(), &collection_id_bytes)
            .map_err(|e| ApiError::internal(e.to_string()))?
            .ok_or_else(|| ApiError::not_found("Object collection not found"))?;
        if resolved.source == ObjectCollectionSource::SporeCluster {
            return ok(super::asset_genetics::cluster_insights(
                &state,
                &collection_id_bytes,
            )?);
        }
        ok(
            non_dob_collection_insights(&state, &collection_id_bytes, &resolved.aggregate)
                .map_err(|e| {
                    ApiError::internal(format!(
                        "object collection 0x{} insights: {e:#}",
                        hex::encode(&collection_id_bytes)
                    ))
                })?,
        )
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
}

/// Insights of an m-NFT class or identity collection. The holder buckets read
/// the same per-owner live counts as `/assets/objects/{id}/holders`, and both
/// must agree with the collection aggregate the detail page shows.
fn non_dob_collection_insights(
    state: &AppState,
    collection_id: &[u8],
    aggregate: &CollectionAggregate,
) -> anyhow::Result<serde_json::Value> {
    let holder_counts = collect_nft_collection_holder_counts(state.store.as_ref(), collection_id)
        .map_err(|(_, error)| anyhow::anyhow!(error.0.message))?;
    let mut live_items = 0u64;
    let mut item_counts = Vec::with_capacity(holder_counts.len());
    for (lock_hash, count) in &holder_counts {
        let count = u64::try_from(*count).map_err(|_| {
            anyhow::anyhow!(
                "negative owner live count {count} for lock_hash=0x{}",
                hex::encode(lock_hash)
            )
        })?;
        live_items = live_items
            .checked_add(count)
            .ok_or_else(|| anyhow::anyhow!("owner live count sum overflow"))?;
        item_counts.push(count);
    }
    anyhow::ensure!(
        i64::try_from(holder_counts.len()).ok() == Some(aggregate.holders_count),
        "owner rows hold {} holders, aggregate holders_count={}",
        holder_counts.len(),
        aggregate.holders_count
    );
    anyhow::ensure!(
        i64::try_from(live_items).ok() == Some(aggregate.live_count),
        "owner rows hold {live_items} live items, aggregate live_count={}",
        aggregate.live_count
    );
    let holders = collection_holder_distribution(item_counts)?;
    let (weekly, complete_through, calendar_anchor) =
        nft_collection_weekly_activity(state.store.as_ref(), &state.mem_cache, collection_id)?;
    Ok(serde_json::json!({
        "holderDistribution": holders,
        "weeklyActivity": weekly,
        "calendarSource": "indexedChainTimeUtc8",
        "completeThrough": complete_through,
        "calendarAnchor": calendar_anchor,
        "genetics": {
            "liveItems": live_items,
            "eligibleItems": 0,
            "nonDobItems": live_items,
            "decodedItems": 0,
            "pendingItems": 0,
            "failedItems": 0,
            "complete": true,
            "traits": []
        },
        "currentPattern": { "status": "notDob", "steps": [] }
    }))
}

async fn get_object_collection_capacity_chart(
    State(state): State<Arc<AppState>>,
    Path(collection_id): Path<String>,
    Query(params): Query<ChartRangeParams>,
) -> ApiResult<super::asset_calendar::CompletedCapacityChart> {
    let (from_date, to_date) = parse_chart_date_range(params.from.as_deref(), params.to.as_deref())
        .map_err(|msg| ApiError::bad_request(&msg))?;

    let collection_id_bytes = decode_object_collection_id(&collection_id)?;

    let agg = get_collection_aggregate(state.store.as_ref(), &collection_id_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let resolved = agg.ok_or_else(|| ApiError::not_found("Object collection not found"))?;
    let agg = resolved.aggregate;

    let raw_standard = agg.standard.asset_standard().to_string();
    let standard = resolve_collection_standard(&collection_id_bytes, &raw_standard);
    let title = resolve_object_collection_name(&standard, agg.name.as_deref())
        .unwrap_or_else(|| format!("0x{}", hex::encode(&collection_id_bytes)));

    let calendar = super::asset_calendar::CapacityCalendar::read(&state.store, from_date, to_date)?;
    if calendar.is_empty() {
        let chart = build_capacity_history_chart_with_initial(
            Vec::new(),
            format!("{title} Capacity History"),
            0,
            0,
            None,
            None,
        )
        .map_err(|e| ApiError::internal(e.to_string()))?;
        return ok(calendar.wrap(chart));
    }
    let to_date = Some(calendar.to);
    let daily = collection_capacity_deltas(
        state.store.as_ref(),
        &collection_id_bytes,
        resolved.source,
        from_date,
        to_date,
    )
    .map_err(|e| ApiError::internal(e.to_string()))?;
    let (initial_capacity, initial_used) = if let Some(from) = from_date {
        let mut base_capacity: i128 = 0;
        let mut base_used: i128 = 0;
        let baseline = collection_capacity_deltas(
            state.store.as_ref(),
            &collection_id_bytes,
            resolved.source,
            None,
            Some(from.saturating_sub(1)),
        )
        .map_err(|e| ApiError::internal(e.to_string()))?;
        for (_, capacity_delta, knowledge_delta) in baseline {
            (base_capacity, base_used) = apply_owned_capacity_delta(
                base_capacity,
                base_used,
                capacity_delta,
                knowledge_delta,
                "building object baseline capacity history chart",
            )
            .map_err(|e| ApiError::internal(e.to_string()))?;
        }
        (base_capacity, base_used)
    } else {
        (0, 0)
    };

    ok(calendar.wrap(
        build_capacity_history_chart_with_initial(
            daily,
            format!("{title} Capacity History"),
            initial_capacity,
            initial_used,
            from_date,
            to_date,
        )
        .map_err(|e| ApiError::internal(e.to_string()))?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::statistics::StackedAreaDataPoint;
    use ckbadger_store::batch::StoreBatch;
    use ckbadger_store::types::{AssetAction, CachedBlockHeader, ProtocolAction, TxIndexEntry};

    fn dotcell_action(action: &str, metadata: serde_json::Value) -> ProtocolAction {
        ProtocolAction::new("dotcell", action, metadata)
    }

    fn hex_id(id: [u8; 20]) -> String {
        format!("0x{}", hex::encode(id))
    }

    fn dotbit_action(action: &str, account: [u8; 20]) -> ProtocolAction {
        ProtocolAction::new(
            "dotbit",
            action,
            serde_json::json!({ "accountId": hex_id(account) }),
        )
    }

    /// §5.1: a `.bit` row names the account's own `dotbit` actions as
    /// `dotbit:<action>`; a transaction whose `dotbit` actions are all about
    /// other accounts (valar.bit's cell rewritten while a neighbour is
    /// recycled) was acted on as a neighbour. The coarse action stays the one
    /// the indexer recorded on the created outpoint.
    #[test]
    fn dotbit_item_meaning_names_own_actions_and_neighbour_rewrites() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let valar = [0x2d; 20];
        let neighbour = [0x2e; 20];
        let renew_tx = [0x71; 32];
        let recycle_tx = [0x72; 32];
        let legacy_tx = [0x73; 32];
        let mut batch = StoreBatch::new(&store);
        batch.put_dotbit_outpoint_by_account_id(&valar, &renew_tx, 0, AssetAction::Renew);
        batch.put_dotbit_outpoint_by_account_id(&valar, &recycle_tx, 1, AssetAction::Update);
        batch.put_dotbit_outpoint_by_account_id(&valar, &legacy_tx, 0, AssetAction::Update);
        batch.commit().unwrap();
        let meaning =
            |item: [u8; 20], tx: [u8; 32], created: Option<i16>, actions: &[ProtocolAction]| {
                nft_item_tx_meaning(
                    &store,
                    NftLifecycleStandard::DotBit,
                    &item,
                    &tx,
                    created,
                    true,
                    ReadPassage::None,
                    actions,
                )
                .unwrap()
            };

        let renew = meaning(
            valar,
            renew_tx,
            Some(0),
            &[dotbit_action("renew_account", valar)],
        );
        assert_eq!(renew.action, ItemTxAction::Asset(AssetAction::Renew));
        assert_eq!(renew.protocol_actions, ["dotbit:renew_account"]);
        assert_eq!(renew.acted_on, ActedOn::Own);

        let recycle = [dotbit_action("recycle_expired_account", neighbour)];
        let rewritten = meaning(valar, recycle_tx, Some(1), &recycle);
        assert_eq!(rewritten.action, ItemTxAction::Asset(AssetAction::Update));
        assert!(rewritten.protocol_actions.is_empty());
        assert_eq!(rewritten.acted_on, ActedOn::Neighbour);

        let recycled = meaning(neighbour, recycle_tx, None, &recycle);
        assert_eq!(recycled.action, ItemTxAction::Asset(AssetAction::Recycle));
        assert_eq!(
            recycled.protocol_actions,
            ["dotbit:recycle_expired_account"]
        );
        assert_eq!(recycled.acted_on, ActedOn::Own);

        // A transaction with no `dotbit` action is about the item itself.
        let legacy = meaning(valar, legacy_tx, Some(0), &[]);
        assert!(legacy.protocol_actions.is_empty());
        assert_eq!(legacy.acted_on, ActedOn::Own);

        // Every `dotbit` action names its account; one that does not is an error.
        let unnamed = [ProtocolAction::new(
            "dotbit",
            "edit_records",
            serde_json::json!({}),
        )];
        let error = nft_item_tx_meaning(
            &store,
            NftLifecycleStandard::DotBit,
            &valar,
            &renew_tx,
            Some(0),
            true,
            ReadPassage::None,
            &unnamed,
        )
        .unwrap_err();
        assert!(
            error.1 .0.message.contains("metadata.accountId"),
            "{:?}",
            error.1 .0.message
        );
    }

    fn relink(by: &str, by_id: Option<String>) -> DotcellLifecycle {
        DotcellLifecycle {
            asset_action: AssetAction::Update,
            protocol_actions: Vec::new(),
            ring_relink: Some(RingRelink {
                by: by.to_string(),
                by_id,
            }),
        }
    }

    /// A registration, a sub-name registration or a recycle rewrites its ring
    /// predecessor's cell (only `next` changes) and names it in
    /// `metadata.relinked`; on the predecessor's history that transaction is
    /// an `Update` relinked by that action, never a transfer.
    #[test]
    fn dotcell_lifecycle_names_the_action_that_relinked_a_neighbour() {
        let neighbour = [0xC1u8; 20];
        let moved = "0x62d71147ac82b83c8531126cacb0d2f072bfd94a";
        for by in ["register", "register_subname", "recycle"] {
            let actions = vec![dotcell_action(
                by,
                serde_json::json!({ "id": moved, "relinked": hex_id(neighbour) }),
            )];
            assert_eq!(
                dotcell_lifecycle_action(&neighbour, &[0xAB; 32], &actions).unwrap(),
                relink(by, Some(moved.to_string())),
                "{by}"
            );
        }
    }

    /// An unattributed rewrite the indexer recorded as `ring_relink` is an
    /// exact `unattributed` relink, not the name's own action.
    #[test]
    fn dotcell_lifecycle_maps_a_recorded_ring_relink_to_unattributed() {
        let neighbour = [0xC4u8; 20];
        let actions = vec![dotcell_action(
            ckbadger_indexer::db::DOTCELL_RING_RELINK_ACTION,
            serde_json::json!({ "id": hex_id(neighbour), "changes": ["next"] }),
        )];
        assert_eq!(
            dotcell_lifecycle_action(&neighbour, &[0xAB; 32], &actions).unwrap(),
            relink("unattributed", None)
        );
    }

    /// The item's own action wins over any relink reference; when both a
    /// registration and a recycle relinked it, `by` is the registration.
    #[test]
    fn dotcell_lifecycle_precedence() {
        let item = [0xC2u8; 20];
        let actions = vec![
            dotcell_action(
                "register",
                serde_json::json!({ "id": "0x01", "relinked": hex_id(item) }),
            ),
            dotcell_action("edit_records", serde_json::json!({ "id": hex_id(item) })),
        ];
        assert_eq!(
            dotcell_lifecycle_action(&item, &[0xAB; 32], &actions).unwrap(),
            DotcellLifecycle {
                asset_action: AssetAction::Update,
                protocol_actions: vec!["edit_records".to_string()],
                ring_relink: None,
            }
        );
        let actions = vec![
            dotcell_action(
                "recycle",
                serde_json::json!({ "id": "0x02", "relinked": hex_id(item) }),
            ),
            dotcell_action(
                "register",
                serde_json::json!({ "id": "0x03", "relinked": hex_id(item) }),
            ),
        ];
        assert_eq!(
            dotcell_lifecycle_action(&item, &[0xAB; 32], &actions).unwrap(),
            relink("register", Some("0x03".to_string()))
        );
        let actions = vec![dotcell_action(
            "transfer",
            serde_json::json!({ "id": hex_id(item) }),
        )];
        assert_eq!(
            dotcell_lifecycle_action(&item, &[0xAB; 32], &actions)
                .unwrap()
                .asset_action,
            AssetAction::Transfer
        );
    }

    /// No real transaction buys and re-lists one name yet; this one is built
    /// from the real testnet buy (T7) and list (T6) of `cartaoprova3695`, in
    /// the order the indexer emits a buy-and-relist: buy, then list. Both are
    /// the name's own actions, and the row is a transfer — not a 500.
    #[test]
    fn dotcell_lifecycle_buy_and_relist_is_both_own_actions_and_a_transfer() {
        let item = [
            0xac, 0x48, 0x5e, 0xeb, 0xad, 0x1a, 0x64, 0x2c, 0xc7, 0x59, 0x55, 0x9e, 0x02, 0x78,
            0x27, 0x91, 0xad, 0x3a, 0xe8, 0x9c,
        ];
        let actions = vec![
            dotcell_action(
                "buy",
                serde_json::json!({
                    "label": "cartaoprova3695",
                    "name": "cartaoprova3695.cell",
                    "id": hex_id(item),
                    "changes": ["owner"],
                    "from": "0xcb736f437a28b77ecb038cc147c2171ed83fc371",
                    "to": "0x58e6c6f873af57732daae458be3c56c2c847b141",
                    "buyer": "0x58e6c6f873af57732daae458be3c56c2c847b141",
                    "price": "10000000000",
                }),
            ),
            dotcell_action(
                "list",
                serde_json::json!({
                    "label": "cartaoprova3695",
                    "name": "cartaoprova3695.cell",
                    "id": hex_id(item),
                    "changes": ["owner"],
                    "from": "0x9d602bfc26415da790c79526703cbbc1e9267cbe",
                    "to": "0xcb736f437a28b77ecb038cc147c2171ed83fc371",
                    "price": "10000000000",
                }),
            ),
        ];
        assert_eq!(
            dotcell_lifecycle_action(&item, &[0xAB; 32], &actions).unwrap(),
            DotcellLifecycle {
                asset_action: AssetAction::Transfer,
                protocol_actions: vec!["buy".to_string(), "list".to_string()],
                ring_relink: None,
            }
        );
    }

    /// A name's several own actions are one coarse action (the precedence
    /// itself is pinned beside it in the indexer,
    /// `coarse_asset_action_precedence`; this test held both halves while the
    /// precedence was decided here, lane "the `.bit` collection row says what
    /// its items' cells did", round 2).
    #[test]
    fn dotcell_lifecycle_takes_the_coarse_action_of_a_names_own_actions() {
        use AssetAction::*;
        // cancel_sale + list (re-pricing) and takeover + list.
        let item = [0xC5u8; 20];
        let own = |actions: &[&str]| {
            actions
                .iter()
                .map(|a| dotcell_action(a, serde_json::json!({ "id": hex_id(item) })))
                .collect::<Vec<_>>()
        };
        for (actions, expected) in [
            (own(&["cancel_sale", "list"]), Update),
            (own(&["takeover", "list"]), Mint),
            (own(&["buy", "list"]), Transfer),
        ] {
            assert_eq!(
                dotcell_lifecycle_action(&item, &[0xAB; 32], &actions)
                    .unwrap()
                    .asset_action,
                expected
            );
        }
    }

    /// Own actions together with an unattributed ring relink for the same name
    /// contradict each other (the indexer writes `ring_relink` only for a
    /// next-only rewrite): an error naming both.
    #[test]
    fn dotcell_lifecycle_rejects_own_actions_with_a_ring_relink() {
        let item = [0xC6u8; 20];
        let actions = vec![
            dotcell_action("edit_records", serde_json::json!({ "id": hex_id(item) })),
            dotcell_action(
                ckbadger_indexer::db::DOTCELL_RING_RELINK_ACTION,
                serde_json::json!({ "id": hex_id(item) }),
            ),
        ];
        let (_, body) = dotcell_lifecycle_action(&item, &[0xAE; 32], &actions).unwrap_err();
        let message = serde_json::to_string(&body.0).unwrap();
        assert!(message.contains("edit_records"), "{message}");
        assert!(message.contains(&hex::encode(item)), "{message}");
    }

    /// A transaction that touched the name's cell with no action naming it, no
    /// relink reference and no recorded ring relink is unexplained: an error
    /// with the item and tx, never a created/consumed guess. So is a relink
    /// reference from an action that cannot relink.
    #[test]
    fn dotcell_lifecycle_rejects_an_unexplained_transaction() {
        let item = [0xC3u8; 20];
        let tx_hash = [0xAD; 32];
        let actions = vec![dotcell_action(
            "register",
            serde_json::json!({ "id": "0x01", "relinked": "0x02" }),
        )];
        let (status, body) = dotcell_lifecycle_action(&item, &tx_hash, &actions).unwrap_err();
        assert_eq!(status, axum::http::StatusCode::INTERNAL_SERVER_ERROR);
        let message = serde_json::to_string(&body.0).unwrap();
        assert!(message.contains(&hex::encode(item)), "{message}");
        assert!(message.contains(&hex::encode(tx_hash)), "{message}");
        assert!(dotcell_lifecycle_action(&item, &tx_hash, &[]).is_err());

        let actions = vec![dotcell_action(
            "transfer",
            serde_json::json!({ "id": "0x01", "relinked": hex_id(item) }),
        )];
        assert!(dotcell_lifecycle_action(&item, &tx_hash, &actions).is_err());
    }

    #[test]
    fn zero_denominator_ratio_is_not_a_fabricated_zero() {
        assert_eq!(format_ratio_4(0, 0).unwrap(), None);
    }

    #[test]
    fn ratio_uses_wide_exact_intermediate() {
        assert_eq!(
            format_ratio_4(i64::MAX, i64::MAX).unwrap().as_deref(),
            Some("1.0000")
        );
    }

    #[test]
    fn malformed_chart_capacity_is_not_repaired_to_zero() {
        let chart = StackedAreaChartResponse {
            data: vec![StackedAreaDataPoint {
                date: "2026-10-24".to_string(),
                values: HashMap::from([
                    ("occupiedCapacity".to_string(), "oops".to_string()),
                    ("freeCapacity".to_string(), "1".to_string()),
                ]),
            }],
            series: vec![],
            title: "test".to_string(),
            bands: None,
        };
        assert!(latest_capacity_from_chart(&chart).is_err());
    }

    #[test]
    fn h_multiplier_sort_rejects_the_same_invalid_pairs_as_rendering() {
        let mut entry: CachedAssetEntry = serde_json::from_value(serde_json::json!({
            "id": "0x01", "asset_type": "token", "standard": "udt",
            "holders_count": 0, "transfers_count": 0, "transfers_24h": 0
        }))
        .unwrap();
        for (capacity, knowledge) in [
            (Some("42"), None),
            (None, Some("1")),
            (Some("1"), Some("2")),
            (Some("-1"), Some("0")),
        ] {
            entry.owned_capacity = capacity.map(str::to_owned);
            entry.owned_knowledge = knowledge.map(str::to_owned);
            assert!(entry.to_asset_response().is_err());
            assert!(
                entry.h_multiplier_ratio().is_err(),
                "pair {capacity:?}/{knowledge:?}"
            );
        }
    }

    #[test]
    fn h_multiplier_sort_distinguishes_ratios_beyond_f64_precision() {
        let base = 1_000_000_000_000_000_000_000_000_000_000u128;
        assert_eq!(
            compare_h_multiplier_ratios(Some((base + 1, base)), Some((base, base))),
            Ordering::Greater
        );
        assert_eq!(
            compare_h_multiplier_ratios(Some((base, base)), Some((base + 1, base))),
            Ordering::Less
        );
    }

    #[test]
    fn h_multiplier_rejects_bad_present_data_even_when_other_operand_is_missing() {
        let mut entry: CachedAssetEntry = serde_json::from_value(serde_json::json!({
            "id": "0x01", "asset_type": "token", "standard": "udt",
            "holders_count": 0, "transfers_count": 0, "transfers_24h": 0
        }))
        .unwrap();
        entry.owned_capacity = Some("not-a-number".into());
        let error = entry.h_multiplier_ratio().unwrap_err().to_string();
        assert!(
            error.contains("owned_capacity") && error.contains("0x01"),
            "{error}"
        );
        entry.owned_capacity = None;
        entry.owned_knowledge = Some("invalid".into());
        assert!(entry
            .h_multiplier_ratio()
            .unwrap_err()
            .to_string()
            .contains("owned_knowledge"));
        entry.owned_knowledge = None;
        assert_eq!(entry.h_multiplier_ratio().unwrap(), None);
        entry.owned_capacity = Some("42".into());
        entry.owned_knowledge = Some("0".into());
        assert_eq!(entry.h_multiplier_ratio().unwrap(), None);
    }

    /// Identity ids contain a colon, so only the first one separates the type.
    #[test]
    fn test_parse_asset_cursor_keeps_colons_inside_the_id() {
        assert_eq!(
            parse_asset_cursor("identity:did:ckb").unwrap(),
            ("identity", "did:ckb")
        );
    }

    /// Each of these used to be swallowed into "no cursor" and answered with
    /// page 1.
    #[test]
    fn test_parse_asset_cursor_rejects_malformed_shapes() {
        let long = format!("0x{}", "ab".repeat(600));
        for raw in [
            "zzzz",
            "-1",
            "-1:0",
            "99999999999999999999999999:0",
            &long,
            "token:",
            "spore:0xdeadbeef",
            "",
            ":0xabcd",
        ] {
            let err = parse_asset_cursor(raw).unwrap_err();
            assert_eq!(err.0, axum::http::StatusCode::BAD_REQUEST, "raw={raw:?}");
        }
    }

    #[test]
    fn test_parse_optional_asset_cursor_distinguishes_absent_from_malformed() {
        assert_eq!(parse_optional_asset_cursor(None).unwrap(), None);
        assert_eq!(parse_optional_asset_cursor(Some("")).unwrap(), None);
        assert_eq!(
            parse_optional_asset_cursor(Some("token:0x01")).unwrap(),
            Some(("token", "0x01"))
        );
        assert!(parse_optional_asset_cursor(Some("zzzz")).is_err());
    }

    fn make_header(hash_byte: u8) -> CachedBlockHeader {
        CachedBlockHeader {
            hash: vec![hash_byte; 32],
            timestamp: 1_700_000_000_000,
            epoch_number: 0,
            epoch_index: 0,
            epoch_length: 1,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_000_000,
        }
    }

    fn make_collection_activity(
        tx_hash: &[u8],
        block_hash: &[u8],
        timestamp_ms: i64,
        action: AssetAction,
    ) -> ObjectCollectionActivityEntry {
        ObjectCollectionActivityEntry {
            tx_hash: tx_hash.to_vec(),
            block_hash: block_hash.to_vec(),
            timestamp_ms,
            actions: vec![action],
        }
    }

    /// Unchanged cases, restated against the `Result` API: the shapes that were
    /// accepted are still accepted and the shapes that were `None` are now the
    /// 400 they always should have been.
    #[test]
    fn test_parse_asset_cursor_accepts_only_current_format() {
        assert_eq!(
            parse_asset_cursor("token:0xabc").unwrap(),
            ("token", "0xabc")
        );
        assert_eq!(
            parse_asset_cursor("object:0xabc").unwrap(),
            ("object", "0xabc")
        );
        assert_eq!(
            parse_asset_cursor("identity:0xabc").unwrap(),
            ("identity", "0xabc")
        );
        assert!(parse_asset_cursor("nft:0xdef").is_err());
        assert!(parse_asset_cursor("dob:0xdef").is_err());
        assert!(parse_asset_cursor("1:2:3:nft").is_err());
    }

    #[test]
    fn test_collection_activity_helpers_fail_on_a_row_whose_tx_is_not_canonical() {
        let root = tempfile::tempdir().unwrap();
        let domain = CkbadgerStore::open_domain(root.path().join("domain")).unwrap();
        let collection_id = [0xAB; 32];

        let stale_tx = vec![0x30; 32];
        let canonical_tx_new = vec![0x20; 32];
        let canonical_tx_old = vec![0x10; 32];

        let tx_index = TxIndexEntry {
            tx_hash: [0u8; 32],
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 1,
            cycles: None,
            semantic_tags: 0,
        };
        let mut domain_batch = StoreBatch::new(&domain);
        domain_batch.put_object_collection_activity(
            &collection_id,
            30,
            0,
            &make_collection_activity(
                &stale_tx,
                &[0x30; 32],
                1_700_000_030_000,
                AssetAction::Transfer,
            ),
        );
        domain_batch.put_object_collection_activity(
            &collection_id,
            20,
            0,
            &make_collection_activity(
                &canonical_tx_new,
                &[0x20; 32],
                1_700_000_020_000,
                AssetAction::Transfer,
            ),
        );
        domain_batch.put_object_collection_activity(
            &collection_id,
            10,
            0,
            &make_collection_activity(
                &canonical_tx_old,
                &[0x10; 32],
                1_700_000_010_000,
                AssetAction::Mint,
            ),
        );
        domain_batch.put_tx_hash_map(&canonical_tx_new, 20, 0);
        domain_batch.put_tx_hash_map(&canonical_tx_old, 10, 0);
        domain_batch.put_tx_index(
            20,
            0,
            &TxIndexEntry {
                tx_hash: canonical_tx_new.as_slice().try_into().unwrap(),
                ..tx_index.clone()
            },
        );
        domain_batch.put_tx_index(
            10,
            0,
            &TxIndexEntry {
                tx_hash: canonical_tx_old.as_slice().try_into().unwrap(),
                ..tx_index
            },
        );
        domain_batch.put_block_header(30, &make_header(0x30));
        domain_batch.put_block_header(20, &make_header(0x20));
        domain_batch.put_block_header(10, &make_header(0x10));
        domain_batch.commit().unwrap();

        // Per REORG_HANDLING.md rollback deletes a rolled-back block's
        // collection rows, so a row at a position with no transaction is a
        // rollback bug: the feed names it instead of hiding it.
        let error =
            list_canonical_nft_collection_activities_page(&domain, &collection_id, 3, None, None)
                .map(|_| ())
                .unwrap_err();
        let message = format!("{error:#}");
        assert!(
            message.contains(
                "object_collection_activities points at block=30, tx_idx=0, which has no tx_index row"
            ),
            "{message}"
        );

        // The rows that are canonical list and count as before.
        domain
            .delete_cf(
                domain.cf_object_collection_activities(),
                &ckbadger_store::keys::encode_object_collection_activity_key(&collection_id, 30, 0),
            )
            .unwrap();
        let listed =
            list_canonical_nft_collection_activities_page(&domain, &collection_id, 3, None, None)
                .unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].0, 20);
        assert_eq!(listed[1].0, 10);
        assert_eq!(listed[0].2.tx_hash, canonical_tx_new);
        assert_eq!(listed[1].2.tx_hash, canonical_tx_old);
    }

    /// A row is keyed by its position, so an abandoned branch's row cannot sit
    /// beside the canonical one: the second write replaces the first, and the
    /// block hash a row shows is the canonical header's.
    #[test]
    fn test_collection_activity_rows_take_the_block_hash_of_the_canonical_header() {
        let root = tempfile::tempdir().unwrap();
        let domain = CkbadgerStore::open_domain(root.path().join("domain")).unwrap();
        let collection_id = [0xAC; 32];
        let tx_hash = vec![0x55; 32];

        let tx_index = TxIndexEntry {
            tx_hash: tx_hash.as_slice().try_into().unwrap(),
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 1,
            cycles: None,
            semantic_tags: 0,
        };
        let mut domain_batch = StoreBatch::new(&domain);
        domain_batch.put_object_collection_activity(
            &collection_id,
            20,
            0,
            &make_collection_activity(&tx_hash, &[0xAA; 32], 1_700_000_020_000, AssetAction::Mint),
        );
        domain_batch.put_object_collection_activity(
            &collection_id,
            20,
            0,
            &make_collection_activity(
                &tx_hash,
                &[0xBB; 32],
                1_700_000_020_001,
                AssetAction::Transfer,
            ),
        );
        domain_batch.put_tx_hash_map(&tx_hash, 20, 0);
        domain_batch.put_tx_index(20, 0, &tx_index);
        domain_batch.put_block_header(20, &make_header(0xBB));
        domain_batch.commit().unwrap();

        let listed =
            list_canonical_nft_collection_activities_page(&domain, &collection_id, 10, None, None)
                .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].2.block_hash, make_header(0xBB).hash);
        assert_eq!(listed[0].2.actions, vec![AssetAction::Transfer]);
        assert_eq!(listed[0].2.timestamp_ms, 1_700_000_000_000, "tx_index time");
    }

    #[test]
    fn test_list_object_collection_holders_ranked_cached_uses_ttl_cache() {
        let root = tempfile::tempdir().unwrap();
        let domain = CkbadgerStore::open_domain(root.path().join("domain")).unwrap();
        let collection_id = [0xBD; 32];

        let aggregate = ckbadger_store::types::MnftCollectionAggregate {
            name: Some("sample".to_string()),
            standard: ckbadger_store::types::ObjectStandard::MnftClass,
            total_count: 2,
            live_count: 2,
            holders_count: 2,
            activities_count: 0,
            ..Default::default()
        };

        let mut batch = StoreBatch::new(&domain);
        batch.put_mnft_collection_aggregate(&collection_id, &aggregate);
        batch.put_mnft_collection_owner_count(&collection_id, &[0xA1; 32], 1);
        batch.put_mnft_collection_owner_count(&collection_id, &[0xA2; 32], 1);
        batch.commit().unwrap();

        let mem_cache = InMemoryCache::new();
        let first =
            list_object_collection_holders_ranked_cached(&domain, &mem_cache, &collection_id)
                .unwrap();
        assert_eq!(first.len(), 2);
        assert_eq!(
            first
                .iter()
                .find(|(lock_hash, _)| lock_hash == &[0xA1; 32])
                .unwrap()
                .1,
            1
        );

        // Add another live object for holder A1; cached ranking should remain stale until TTL refresh.
        let mut overwrite_batch = StoreBatch::new(&domain);
        overwrite_batch.put_mnft_collection_owner_count(&collection_id, &[0xA1; 32], 2);
        overwrite_batch.commit().unwrap();

        let cached_after_write =
            list_object_collection_holders_ranked_cached(&domain, &mem_cache, &collection_id)
                .unwrap();
        assert_eq!(
            cached_after_write
                .iter()
                .find(|(lock_hash, _)| lock_hash == &[0xA1; 32])
                .unwrap()
                .1,
            1
        );

        let uncached_after_write =
            list_object_collection_holders_ranked(&domain, &collection_id).unwrap();
        assert_eq!(
            uncached_after_write
                .iter()
                .find(|(lock_hash, _)| lock_hash == &[0xA1; 32])
                .unwrap()
                .1,
            2
        );
    }

    #[test]
    fn holder_distribution_buckets_each_holder_once_and_rejects_empty_holders() {
        let buckets = collection_holder_distribution([1, 1, 2, 3, 5, 6, 40]).unwrap();
        assert_eq!(
            serde_json::Value::Array(buckets),
            serde_json::json!([
                {"range": "1", "holders": 2, "items": 2},
                {"range": "2", "holders": 1, "items": 2},
                {"range": "3–5", "holders": 2, "items": 8},
                {"range": "6+", "holders": 2, "items": 46},
            ])
        );
        assert!(collection_holder_distribution([2, 0])
            .unwrap_err()
            .to_string()
            .contains("zero live items"));
    }

    /// Block `number` at `at` (UTC), plus one collection transaction in it.
    fn seed_weekly_block(
        store: &CkbadgerStore,
        collection: &[u8],
        number: i64,
        at: &str,
        activity: Option<(u8, AssetAction)>,
    ) {
        let ms = chrono::DateTime::parse_from_rfc3339(at)
            .unwrap()
            .timestamp_millis();
        let mut batch = StoreBatch::new(store);
        if store.get_block_header(number).unwrap().is_none() {
            batch.put_block_header(
                number,
                &CachedBlockHeader {
                    hash: vec![number as u8 + 1; 32],
                    timestamp: ms,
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
                    chain_time_ms: ms,
                },
            );
        }
        if let Some((tx_byte, action)) = activity {
            let tx_hash = [tx_byte; 32];
            let tx_index = i32::from(tx_byte);
            batch.put_tx_hash_map(&tx_hash, number, tx_index);
            batch.put_tx_index(
                number,
                tx_index,
                &TxIndexEntry {
                    tx_hash,
                    is_cellbase: false,
                    timestamp: ms,
                    inputs_count: 1,
                    outputs_count: 1,
                    fee: 0,
                    tx_size: 200,
                    cycles: None,
                    semantic_tags: 0,
                },
            );
            batch.put_object_collection_activity(
                collection,
                number,
                tx_index,
                &ObjectCollectionActivityEntry {
                    tx_hash: tx_hash.to_vec(),
                    block_hash: vec![number as u8 + 1; 32],
                    timestamp_ms: ms,
                    actions: vec![action],
                },
            );
            // The row's day count, as the indexer stages it beside the row.
            let mut daily = ckbadger_store::types::CollectionActivityDailyBlockDeltas::new();
            daily
                .add_row(
                    number,
                    collection,
                    ckbadger_store::keys::stats_day_yyyymmdd(ms).unwrap(),
                    &[action],
                )
                .unwrap();
            store
                .stage_collection_activity_daily(&daily, &mut batch)
                .unwrap();
        }
        batch.commit().unwrap();
    }

    /// Round-2 #12: the weekly scan runs once per complete-day key. A cached
    /// calendar equals a fresh scan, later blocks of the same day reuse it (the
    /// anchor still names the request's tip), and a new day changes the key.
    #[test]
    fn weekly_calendar_is_cached_per_complete_day_and_equals_a_fresh_scan() {
        use crate::utils::stats_bucket::ChainTime;
        let root = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(root.path().join("domain")).unwrap();
        let collection = [0x6e; 32];
        seed_weekly_block(
            &store,
            &collection,
            0,
            "2026-10-05T02:00:00Z",
            Some((1, AssetAction::Mint)),
        );
        seed_weekly_block(
            &store,
            &collection,
            1,
            "2026-10-06T02:00:00Z",
            Some((2, AssetAction::Transfer)),
        );
        seed_weekly_block(&store, &collection, 2, "2026-10-13T02:00:00Z", None);
        seed_weekly_block(&store, &collection, 3, "2026-10-20T02:00:00Z", None);
        let cache = InMemoryCache::new();

        let (weekly, through, anchor) =
            nft_collection_weekly_activity(&store, &cache, &collection).unwrap();
        let chain = ChainTime::load(&store).unwrap();
        let key = collection_weekly_cache_key(&collection, chain).unwrap();
        let fresh = completed_week_calendar(&store, &collection, chain).unwrap();
        let served = CompletedWeekCalendar {
            weekly,
            complete_through: through,
        };
        assert_eq!(served, fresh);
        assert_eq!(
            cache.get::<CompletedWeekCalendar>(&key),
            Some(fresh.clone())
        );
        assert_eq!(fresh.complete_through.as_deref(), Some("2026-10-18"));
        assert_eq!(fresh.weekly.len(), 2);
        assert_eq!(fresh.weekly[0].mint_transactions, 1);
        assert_eq!(fresh.weekly[0].transfer_transactions, 1);
        assert_eq!(anchor["blockNumber"], 3);

        // A row written into a completed week without a new block (only a
        // test can do this) shows that a same-key request is a cache hit.
        seed_weekly_block(
            &store,
            &collection,
            2,
            "2026-10-13T02:00:00Z",
            Some((3, AssetAction::Burn)),
        );
        let rescanned = completed_week_calendar(&store, &collection, chain).unwrap();
        assert_eq!(rescanned.weekly[1].burn_transactions, 1);

        // Another block on the tip's day: same complete days, same key.
        seed_weekly_block(&store, &collection, 4, "2026-10-20T03:00:00Z", None);
        let chain = ChainTime::load(&store).unwrap();
        assert_eq!(
            collection_weekly_cache_key(&collection, chain).unwrap(),
            key
        );
        let (weekly, through, anchor) =
            nft_collection_weekly_activity(&store, &cache, &collection).unwrap();
        assert_eq!(weekly, fresh.weekly);
        assert_eq!(through, fresh.complete_through);
        assert_eq!(anchor["blockNumber"], 4);

        // The next day completes the 20th: a new key and a fresh scan.
        seed_weekly_block(&store, &collection, 5, "2026-10-21T02:00:00Z", None);
        let chain = ChainTime::load(&store).unwrap();
        assert_ne!(
            collection_weekly_cache_key(&collection, chain).unwrap(),
            key
        );
        let (weekly, through, anchor) =
            nft_collection_weekly_activity(&store, &cache, &collection).unwrap();
        let fresh = completed_week_calendar(&store, &collection, chain).unwrap();
        assert_eq!(weekly, fresh.weekly);
        assert_eq!(through, fresh.complete_through);
        assert_eq!(weekly[1].burn_transactions, 1);
        assert_eq!(anchor["blockNumber"], 5);
    }

    /// A live item cell of `id` at `tx:index`, created at `block`, its
    /// transaction at `tx_index` there; `.bit`'s by-id rows are its own.
    fn put_live_identity_cell(
        batch: &mut StoreBatch,
        standard: IdentityStandard,
        id: &[u8],
        tx: [u8; 32],
        index: i16,
        (block, tx_index): (i64, i32),
    ) {
        match ItemById::of_identity(standard) {
            Some(item) => batch.put_item_outpoint(item, &tx, index, id),
            None => batch.put_dotbit_outpoint_by_account_id(id, &tx, index, AssetAction::Mint),
        }
        batch.put_cell(
            &tx,
            index,
            &ckbadger_store::types::LiveCellInfo {
                capacity: 500_00000000,
                lock_code_hash: [0x02; 32],
                lock_hash_type: 1,
                lock_args: vec![],
                type_code_hash: Some([0x04; 32]),
                type_hash_type: Some(1),
                type_args: Some(id.to_vec()),
                data_size: 0,
                udt_amount: None,
                data_hash: None,
            },
            block,
        );
        batch.put_tx_hash_map(&tx, block, tx_index);
    }

    /// Round 2 after the gate, N1: of an identity id's two live cells the
    /// live cell answered is the one created last (block, transaction index,
    /// output index), in either key order of their transactions, for every
    /// standard whose ids can have two live cells; a `.cell` name keeps its
    /// one live cell an id, a second refused with both out points named.
    #[test]
    fn an_identitys_live_cell_is_the_one_created_last_and_a_dotcell_name_has_one() {
        let id = vec![0x5c; 20];
        let other = vec![0x5d; 20];
        for standard in [
            IdentityStandard::DidCkb,
            IdentityStandard::BitCell,
            IdentityStandard::DotBit,
        ] {
            for (earlier_tx, later_tx) in [([0x81u8; 32], [0x82u8; 32]), ([0x82; 32], [0x81; 32])] {
                for (earlier_at, later_at, earlier_index, later_index) in [
                    ((10i64, 1i32), (11i64, 0i32), 1i16, 0i16),
                    ((10, 1), (10, 2), 1, 0),
                ] {
                    let dir = tempfile::tempdir().unwrap();
                    let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
                    let mut batch = StoreBatch::new(&store);
                    put_live_identity_cell(
                        &mut batch,
                        standard,
                        &id,
                        earlier_tx,
                        earlier_index,
                        earlier_at,
                    );
                    put_live_identity_cell(
                        &mut batch,
                        standard,
                        &id,
                        later_tx,
                        later_index,
                        later_at,
                    );
                    put_live_identity_cell(&mut batch, standard, &other, [0x90; 32], 0, (12, 0));
                    batch.commit().unwrap();
                    let answered = get_live_item_outpoints_by_ids(
                        &store,
                        &store,
                        standard,
                        &[id.clone(), other.clone(), vec![0x5e; 20]],
                    )
                    .unwrap();
                    assert_eq!(
                        answered.get(&id),
                        Some(&(later_tx.to_vec(), later_index)),
                        "{standard:?}: earlier {earlier_at:?}, later {later_at:?}"
                    );
                    assert_eq!(answered.get(&other), Some(&(vec![0x90; 32], 0)));
                    assert_eq!(answered.len(), 2, "an id with no live cell is absent");
                }
            }
            // Two outputs of one transaction: the higher output index.
            let dir = tempfile::tempdir().unwrap();
            let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
            let mut batch = StoreBatch::new(&store);
            put_live_identity_cell(&mut batch, standard, &id, [0x83; 32], 1, (12, 1));
            put_live_identity_cell(&mut batch, standard, &id, [0x83; 32], 2, (12, 1));
            batch.commit().unwrap();
            let answered =
                get_live_item_outpoints_by_ids(&store, &store, standard, std::slice::from_ref(&id))
                    .unwrap();
            assert_eq!(
                answered.get(&id),
                Some(&(vec![0x83; 32], 2)),
                "{standard:?}"
            );
        }

        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let mut batch = StoreBatch::new(&store);
        put_live_identity_cell(
            &mut batch,
            IdentityStandard::DotCell,
            &id,
            [0x81; 32],
            0,
            (10, 1),
        );
        put_live_identity_cell(
            &mut batch,
            IdentityStandard::DotCell,
            &id,
            [0x82; 32],
            0,
            (11, 0),
        );
        batch.commit().unwrap();
        let (status, error) = get_live_item_outpoints_by_ids(
            &store,
            &store,
            IdentityStandard::DotCell,
            std::slice::from_ref(&id),
        )
        .unwrap_err();
        assert_eq!(status, axum::http::StatusCode::INTERNAL_SERVER_ERROR);
        let message = &error.0.message;
        assert!(
            message.contains("dotcell item has multiple live outpoints")
                && message.contains(&hex::encode([0x81; 32]))
                && message.contains(&hex::encode([0x82; 32])),
            "{message}"
        );
    }

    /// A live identity cell whose transaction has no location is the store
    /// contradicting itself: refused, naming the out point and the id.
    #[test]
    fn a_live_identity_cell_with_no_transaction_location_is_refused() {
        let id = vec![0x5c; 20];
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        let mut batch = StoreBatch::new(&store);
        put_live_identity_cell(
            &mut batch,
            IdentityStandard::BitCell,
            &id,
            [0x81; 32],
            0,
            (10, 1),
        );
        batch.put_item_outpoint(ItemById::BitCell, &[0x82; 32], 0, &id);
        batch.put_cell(
            &[0x82; 32],
            0,
            &ckbadger_store::types::LiveCellInfo {
                capacity: 500_00000000,
                lock_code_hash: [0x02; 32],
                lock_hash_type: 1,
                lock_args: vec![],
                type_code_hash: Some([0x04; 32]),
                type_hash_type: Some(1),
                type_args: Some(id.clone()),
                data_size: 0,
                udt_amount: None,
                data_hash: None,
            },
            11,
        );
        batch.commit().unwrap();
        let (_, error) = get_live_item_outpoints_by_ids(
            &store,
            &store,
            IdentityStandard::BitCell,
            std::slice::from_ref(&id),
        )
        .unwrap_err();
        assert!(
            error.0.message.contains("has no transaction location")
                && error.0.message.contains(&hex::encode([0x82; 32])),
            "{}",
            error.0.message
        );
    }
}
