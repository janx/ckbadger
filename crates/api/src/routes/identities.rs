use axum::{
    extract::{Path, Query, State},
    routing::get,
    Json, Router,
};
use ckbadger_store::types::ParticipantId;
use ckbadger_store::types::{
    identity_alias, identity_sentinel_for, identity_sentinel_standard, LockScriptEntry,
    DOTCELL_SENTINEL_COLLECTION,
};
use ckbadger_store::CkbadgerStore;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

use super::assets::{
    build_nft_item_activities_response, decode_activity_cursor, decode_item_id,
    decode_object_item_cursor, get_live_item_outpoints_by_ids, list_identity_items_inner,
    normalize_identity_activity_action_filter, normalize_nft_items_search,
    normalize_nft_items_status, CollectionActivitiesParams, CollectionActivityResponse,
    CollectionHolderResponse, CollectionItemResponse, CollectionItemRow, MnftItemActivitiesParams,
    MnftItemActivityResponse, NftLifecycleStandard, ObjectItemsParams,
};
use crate::cache::InMemoryCache;
use crate::response::{
    default_limit, ok, ApiError, ApiResult, ApiRouteError, CursorPaginatedResponse,
};
use crate::utils::address::{encode_lock_address, resolve_lock_address};
use crate::utils::hash::parse_fixed_hex;
use crate::utils::{accumulate_owned_capacity, parse_asset_id_max32};
use crate::AppState;
use ckbadger_indexer::parser::dotcell::DOTCELL_GRACE_SECONDS;

/// Decode an identity collection ID from a URL path segment.
///
/// Accepts every standard's aliases from the store's identity table and the
/// hex-encoded sentinel IDs. Rejects any collection ID that does not resolve to
/// an identity sentinel.
pub(super) fn decode_identity_collection_id(
    raw: &str,
) -> Result<Vec<u8>, (axum::http::StatusCode, Json<ApiError>)> {
    if let Some(standard) = identity_alias(raw) {
        return Ok(identity_sentinel_for(standard).to_vec());
    }
    let bytes = parse_asset_id_max32(raw, "identity collection ID")?;
    if identity_sentinel_standard(&bytes).is_none() {
        return Err(ApiError::bad_request(
            "Collection ID is not an identity collection",
        ));
    }
    Ok(bytes)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityCollectionDetailResponse {
    pub collection_id: String,
    pub standard: String,
    pub name: Option<String>,
    pub total_count: i64,
    pub live_count: i64,
    pub holders_count: i64,
    pub activities_count: i64,
    pub owned_capacity: String,
    pub owned_knowledge: String,
    /// The collection's items at their last readable state (its aggregate's
    /// `unread_count`, store layout 15): counted in `live_count` as the read
    /// left them.
    pub unread_count: i64,
}

async fn get_identity_collection(
    State(state): State<Arc<AppState>>,
    Path(collection_id): Path<String>,
) -> ApiResult<IdentityCollectionDetailResponse> {
    let collection_id_bytes = decode_identity_collection_id(&collection_id)?;

    let store = state.store.clone();
    let collection_id_bytes_c = collection_id_bytes.clone();
    let agg = tokio::task::spawn_blocking(move || {
        store.get_identity_collection_aggregate(&collection_id_bytes_c)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?
    .ok_or_else(|| ApiError::not_found("Identity collection not found"))?;

    if agg.holders_count < 0 {
        return Err(ApiError::internal(format!(
            "invalid identity collection aggregate holders_count: collection_id=0x{}, holders_count={}",
            hex::encode(&collection_id_bytes),
            agg.holders_count
        )));
    }

    let standard = agg.standard.asset_standard().to_string();
    let name = agg.name;
    let activities_count = agg.activities_count;

    let store2 = state.store.clone();
    let collection_id_bytes_c2 = collection_id_bytes.clone();
    let (owned_capacity, owned_knowledge) = tokio::task::spawn_blocking(move || {
        let daily = store2.list_mnft_daily_deltas(&collection_id_bytes_c2)?;
        accumulate_owned_capacity(
            daily
                .into_iter()
                .map(|(_, delta)| (delta.owned_capacity_delta, delta.owned_knowledge_delta)),
        )
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?;

    ok(IdentityCollectionDetailResponse {
        collection_id: format!("0x{}", hex::encode(&collection_id_bytes)),
        standard,
        name,
        total_count: agg.total_count,
        live_count: agg.live_count,
        holders_count: agg.holders_count,
        activities_count,
        owned_capacity: owned_capacity.to_string(),
        owned_knowledge: owned_knowledge.to_string(),
        unread_count: agg.unread_count,
    })
}

// -- Holders endpoint --

const IDENTITY_HOLDER_LIST_CACHE_TTL: Duration = Duration::from_secs(30);

#[derive(Debug, Deserialize)]
pub struct IdentityCollectionHoldersParams {
    #[serde(default = "default_limit")]
    limit: i64,
    cursor: Option<String>,
}

fn collect_identity_holder_counts(
    store: &CkbadgerStore,
    collection_id_bytes: &[u8],
) -> Result<Vec<(Vec<u8>, i64)>, ApiRouteError> {
    store
        .list_identity_owner_counts(collection_id_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))
}

fn list_identity_holders_ranked(
    store: &CkbadgerStore,
    collection_id_bytes: &[u8],
) -> Result<Vec<(Vec<u8>, i64)>, ApiRouteError> {
    let mut holders = collect_identity_holder_counts(store, collection_id_bytes)?;
    holders.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Ok(holders)
}

fn list_identity_holders_ranked_cached(
    store: &CkbadgerStore,
    mem_cache: &InMemoryCache,
    collection_id_bytes: &[u8],
) -> Result<Vec<(Vec<u8>, i64)>, ApiRouteError> {
    // keyed by the read view's tip, so the ranking and the total beside it are one view (lane exactness, part A, A3)
    let cache_key = format!(
        "assets:identity_collection_holders_ranked:0x{}:{}",
        hex::encode(collection_id_bytes),
        super::assets::view_tip_key(store)?
    );
    if let Some(cached) = mem_cache.get::<Vec<(Vec<u8>, i64)>>(&cache_key) {
        return Ok(cached);
    }

    let holders = list_identity_holders_ranked(store, collection_id_bytes)?;
    mem_cache.set(&cache_key, &holders, IDENTITY_HOLDER_LIST_CACHE_TTL);
    Ok(holders)
}

fn decode_identity_holders_cursor(raw: &str) -> Result<(i64, Vec<u8>), ApiRouteError> {
    let mut parts = raw.split(':');
    let count = parts
        .next()
        .ok_or_else(|| ApiError::bad_request("Invalid identity collection holders cursor"))?
        .parse::<i64>()
        .map_err(|_| ApiError::bad_request("Invalid identity collection holders cursor"))?;
    let lock_hash_hex = parts
        .next()
        .ok_or_else(|| ApiError::bad_request("Invalid identity collection holders cursor"))?;
    if parts.next().is_some() {
        return Err(ApiError::bad_request(
            "Invalid identity collection holders cursor",
        ));
    }
    let lock_hash = hex::decode(lock_hash_hex.strip_prefix("0x").unwrap_or(lock_hash_hex))
        .map_err(|_| ApiError::bad_request("Invalid identity collection holders cursor"))?;
    if lock_hash.len() != 32 {
        return Err(ApiError::bad_request(
            "Invalid identity collection holders cursor",
        ));
    }
    Ok((count, lock_hash))
}

async fn list_identity_collection_holders(
    State(state): State<Arc<AppState>>,
    Path(collection_id): Path<String>,
    Query(params): Query<IdentityCollectionHoldersParams>,
) -> ApiResult<crate::response::CollectionHoldersPage<CollectionHolderResponse>> {
    let limit = params.limit.clamp(1, 100) as usize;
    let collection_id_bytes = decode_identity_collection_id(&collection_id)?;
    let cursor = params
        .cursor
        .as_deref()
        .map(decode_identity_holders_cursor)
        .transpose()?;

    let store = state.store.clone();
    let collection_id_bytes_c = collection_id_bytes.clone();
    let agg = tokio::task::spawn_blocking(move || {
        store.get_identity_collection_aggregate(&collection_id_bytes_c)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?
    .ok_or_else(|| ApiError::not_found("Identity collection not found"))?;
    if agg.holders_count < 0 {
        return Err(ApiError::internal(format!(
            "invalid identity collection aggregate holders_count: collection_id=0x{}, holders_count={}",
            hex::encode(&collection_id_bytes),
            agg.holders_count
        )));
    }

    let holders = list_identity_holders_ranked_cached(
        state.store.as_ref(),
        &state.mem_cache,
        &collection_id_bytes,
    )?;

    let total = agg.holders_count;
    let live_items = crate::response::ranking_live_items(
        &holders,
        &format!(
            "identity collection 0x{}",
            hex::encode(&collection_id_bytes)
        ),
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

    // `.cell` stores its owner as the 20-byte prefix the chain gives, padded
    // into the same fixed-width key. Decoding it by collection is what keeps a
    // padded prefix from being served as a lock hash nobody can look up.
    let is_dotcell = collection_id_bytes == DOTCELL_SENTINEL_COLLECTION;
    let resolver = DotCellPartyResolver::new(&state.store, &state.ckb_network);
    let mut names = crate::utils::ScriptNamer::new(&state.store);
    let mut rows: Vec<CollectionHolderResponse> = Vec::with_capacity(page.len());
    for (owner_segment, count) in page {
        if is_dotcell {
            let owner20 = ckbadger_store::keys::try_decode_identity_owner20(owner_segment)
                .map_err(|e| {
                    ApiError::internal(format!(
                        "malformed .cell holder row: collection_id=0x{}, {e:#}",
                        hex::encode(&collection_id_bytes)
                    ))
                })?;
            let (party, lock) = resolver.resolve_with_lock(&owner20)?;
            let lock_pair = lock
                .as_ref()
                .map(|lock| (&lock.entry.code_hash, lock.entry.hash_type));
            let lock_name = lock_pair
                .map(|(code, hash_type)| super::assets::lock_kind(&mut names, code, hash_type))
                .transpose()?
                .flatten();
            rows.push(CollectionHolderResponse {
                lock_script_hash: party.lock_hash,
                owner_hash_prefix: Some(party.hash_prefix),
                address: party.address,
                lock_code_hash: lock_pair.map(|(code, _)| format!("0x{}", hex::encode(code))),
                lock_hash_type: lock_pair
                    .map(|(code, hash_type)| super::assets::lock_hash_type_label(code, hash_type))
                    .transpose()?,
                lock_kind_by: lock_name.as_ref().and_then(|name| name.by()),
                lock_kind: lock_name.map(|name| name.name),
                item_count: *count,
            });
        } else {
            rows.push(super::assets::holder_row(
                state.store.as_ref(),
                &mut names,
                owner_segment,
                *count,
                &state.ckb_network,
            )?);
        }
    }

    ok(crate::response::CollectionHoldersPage {
        page: CursorPaginatedResponse::new(rows, total, limit as i64, next_cursor),
        // the cursor's position in the ranking read in this request's view, plus one (lane exactness, part A, A3)
        first_rank: start_idx as u64 + 1,
        // the whole a holder's share is of, from the same ranking (polish lane K, 4.3)
        live_items,
    })
}

// -- Activities endpoint --

async fn list_identity_collection_activities(
    State(state): State<Arc<AppState>>,
    Path(collection_id): Path<String>,
    Query(params): Query<CollectionActivitiesParams>,
) -> ApiResult<CursorPaginatedResponse<CollectionActivityResponse>> {
    let limit = params.limit.clamp(1, 100);
    let collection_id_bytes = decode_identity_collection_id(&collection_id)?;
    let cursor = params
        .cursor
        .as_deref()
        .map(decode_activity_cursor)
        .transpose()?;
    let action_filter = normalize_identity_activity_action_filter(params.action.as_deref())?;

    // Validate collection exists
    let store = state.store.clone();
    let collection_id_bytes_c = collection_id_bytes.clone();
    let _agg = tokio::task::spawn_blocking(move || {
        store.get_identity_collection_aggregate(&collection_id_bytes_c)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?
    .ok_or_else(|| ApiError::not_found("Identity collection not found"))?;

    // Rows keyed by position are canonical by construction.
    let (results, headers, _) = super::assets::nft_collection_activity_page(
        state.store.as_ref(),
        &collection_id_bytes,
        (limit as usize) + 1,
        cursor,
        action_filter.as_deref(),
    )
    .map_err(|e| ApiError::internal(e.to_string()))?;

    let has_more = results.len() as i64 > limit;
    let page = super::assets::collection_activity_responses(
        results.into_iter().take(limit as usize).collect(),
        &headers,
    )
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

// -- Items endpoint --

async fn list_identity_collection_items(
    State(state): State<Arc<AppState>>,
    Path(collection_id): Path<String>,
    Query(params): Query<ObjectItemsParams>,
) -> ApiResult<CursorPaginatedResponse<CollectionItemResponse>> {
    let limit = params.limit.clamp(1, 100);
    let collection_id_bytes = decode_identity_collection_id(&collection_id)?;
    let search_lower = normalize_nft_items_search(params.search.as_deref());
    let status_filter = normalize_nft_items_status(params.status.as_deref())?;
    let cursor_bytes = params
        .cursor
        .as_deref()
        .map(decode_object_item_cursor)
        .transpose()?;

    let store = state.store.clone();
    let collection_id_bytes_c = collection_id_bytes.clone();
    let agg = tokio::task::spawn_blocking(move || {
        store.get_identity_collection_aggregate(&collection_id_bytes_c)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?
    .ok_or_else(|| ApiError::not_found("Identity collection not found"))?;

    // Convert to MnftCollectionAggregate for the shared inner function
    let obj_agg = ckbadger_store::types::MnftCollectionAggregate {
        name: agg.name,
        standard: match agg.standard {
            ckbadger_store::types::IdentityStandard::DotBit => {
                ckbadger_store::types::ObjectStandard::Spore
            }
            ckbadger_store::types::IdentityStandard::BitCell => {
                ckbadger_store::types::ObjectStandard::Spore
            }
            ckbadger_store::types::IdentityStandard::DidCkb => {
                ckbadger_store::types::ObjectStandard::Spore
            }
            ckbadger_store::types::IdentityStandard::DotCell => {
                ckbadger_store::types::ObjectStandard::Spore
            }
        },
        total_count: agg.total_count,
        live_count: agg.live_count,
        holders_count: agg.holders_count,
        activities_count: agg.activities_count,
        ..Default::default()
    };

    list_identity_items_inner(
        state.store.as_ref(),
        state.append_only_store.as_ref(),
        &state.ckb_network,
        &collection_id_bytes,
        limit,
        cursor_bytes,
        search_lower.as_deref(),
        status_filter,
        &obj_agg.into(),
    )
}

// -- Identity item detail endpoints (moved from assets.rs) --

/// One live `.bit Cell` that names a `.bit` account (J3).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BitCellRef {
    /// The `.bit Cell` identity id (`/assets/identities/bit-cell/items/{id}`).
    pub id: String,
    pub name: Option<String>,
    pub owner_lock_hash: Option<String>,
    /// The owner lock's address (every lock has one); `None` only when there
    /// is no `owner_lock_hash` or the owner lock's script is not indexed.
    pub owner_address: Option<String>,
    pub expired_at: u64,
}

/// `.bit` account detail: the item plus the live `.bit Cells` naming it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DotbitItemDetailResponse {
    #[serde(flatten)]
    pub item: CollectionItemResponse,
    /// Every live `.bit Cell` whose account is this one, from the derived
    /// `bit_cell_by_account` index, by `.bit Cell` id; `[]` when none;
    /// `null` (unknown) while the index is being derived.
    pub bit_cells: Option<Vec<BitCellRef>>,
}

/// The live `.bit Cells` naming `account_id`: a prefix scan of the derived
/// `bit_cell_by_account` index, each resolved to its identity entry; `None`
/// (unknown) until the index is derived. Read in the request's pinned view.
fn bit_cells_of_account(
    state: &AppState,
    account_id: &[u8],
) -> Result<Option<Vec<BitCellRef>>, ApiRouteError> {
    use ckbadger_store::derive_ops::BIT_CELL_BY_ACCOUNT;
    if !crate::derived::is_derived(&state.store, &BIT_CELL_BY_ACCOUNT)? {
        return Ok(None);
    }
    let mut ids = Vec::new();
    state
        .store
        .scan_derived_prefix(BIT_CELL_BY_ACCOUNT.cf_name, account_id, |key, value| {
            anyhow::ensure!(
                key.len() == ckbadger_store::derive_ops::bit_cell_by_account::KEY_LEN
                    && value == [1],
                "invalid bit_cell_by_account row 0x{}: {value:?}",
                hex::encode(key)
            );
            ids.push(key[account_id.len()..].to_vec());
            Ok(())
        })
        .map_err(|e| ApiError::internal(format!("{e:#}")))?;
    let mut cells = Vec::with_capacity(ids.len());
    for id in ids {
        let entry = state
            .store
            .get_identity(ckbadger_store::types::IdentityStandard::BitCell, &id)
            .map_err(|e| ApiError::internal(e.to_string()))?
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "bit_cell_by_account names .bit Cell 0x{} with no identity entry",
                    hex::encode(&id)
                ))
            })?;
        let expired_at = match (entry.is_live, &entry.extra) {
            (
                true,
                ckbadger_store::types::IdentityExtra::BitCell {
                    account_id: named,
                    expired_at,
                },
            ) if named.as_slice() == account_id => *expired_at,
            _ => {
                return Err(ApiError::internal(format!(
                    "bit_cell_by_account row for account 0x{} names 0x{}, which is not a live .bit Cell of that account",
                    hex::encode(account_id),
                    hex::encode(&id)
                )))
            }
        };
        let (owner_lock_hash, owner_address) = super::assets::item_owner(
            state.store.as_ref(),
            entry.owner_lock_hash.as_deref(),
            &state.ckb_network,
        )?;
        cells.push(BitCellRef {
            id: format!("0x{}", hex::encode(&id)),
            name: entry.name,
            owner_lock_hash,
            owner_address,
            expired_at,
        });
    }
    Ok(Some(cells))
}

async fn get_dotbit_item_detail(
    State(state): State<Arc<AppState>>,
    Path(identity_id): Path<String>,
) -> ApiResult<DotbitItemDetailResponse> {
    let identity_id_bytes = decode_item_id(&identity_id)?;
    let store = state.store.clone();
    let identity_id_bytes_c = identity_id_bytes.clone();
    // The `.bit` item of the id (`identity_data` is keyed by the standard and
    // the id): an id only another standard holds is not found here.
    let entry = tokio::task::spawn_blocking(move || {
        store.get_identity(
            ckbadger_store::types::IdentityStandard::DotBit,
            &identity_id_bytes_c,
        )
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?
    .ok_or_else(|| ApiError::not_found(".bit item not found"))?;

    let (expired_at, registered_at, status) = match &entry.extra {
        ckbadger_store::types::IdentityExtra::DotBit {
            expired_at,
            registered_at,
            status,
        } => (*expired_at, *registered_at, *status),
        _ => {
            return Err(ApiError::internal(format!(
                "invalid identity entry extra type for .bit account: identity_id=0x{}",
                hex::encode(&identity_id_bytes)
            )))
        }
    };

    let unread =
        crate::utils::unread::detail_mark(&state.store, entry.unread.as_ref()).map_err(|e| {
            ApiError::internal(format!(
                ".bit account 0x{}: {e:#}",
                hex::encode(&identity_id_bytes)
            ))
        })?;
    let (tx_hash, output_index) =
        if crate::utils::unread::reads_live(entry.is_live, entry.unread.as_ref()) {
            let outpoint_map = get_live_item_outpoints_by_ids(
                state.store.as_ref(),
                state.append_only_store.as_ref(),
                ckbadger_store::types::IdentityStandard::DotBit,
                std::slice::from_ref(&identity_id_bytes),
            )?;
            let (tx_hash, output_index) =
                outpoint_map.get(&identity_id_bytes).ok_or_else(|| {
                    ApiError::internal(format!(
                        "live dotbit account missing outpoint index: identity_id=0x{}",
                        hex::encode(&identity_id_bytes)
                    ))
                })?;
            (
                Some(format!("0x{}", hex::encode(tx_hash))),
                Some(*output_index),
            )
        } else {
            (None, None)
        };

    let (owner_lock_hash, owner_address) = super::assets::item_owner(
        state.store.as_ref(),
        entry.owner_lock_hash.as_deref(),
        &state.ckb_network,
    )?;
    let bit_cells_state = state.clone();
    let account_id = identity_id_bytes.clone();
    let bit_cells =
        tokio::task::spawn_blocking(move || bit_cells_of_account(&bit_cells_state, &account_id))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))??;
    let item = super::assets::with_created_block_timestamp(
        state.store.as_ref(),
        CollectionItemRow {
            nft_id: format!("0x{}", hex::encode(&identity_id_bytes)),
            name: entry.name,
            standard: entry.standard.asset_standard().to_string(),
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
            unread,
        },
    )?;
    ok(DotbitItemDetailResponse { item, bit_cells })
}

async fn get_did_ckb_item_detail(
    State(state): State<Arc<AppState>>,
    Path(identity_id): Path<String>,
) -> ApiResult<CollectionItemResponse> {
    let identity_id_bytes = decode_item_id(&identity_id)?;
    let store = state.store.clone();
    let identity_id_bytes_c = identity_id_bytes.clone();
    let entry = tokio::task::spawn_blocking(move || {
        store.get_identity(
            ckbadger_store::types::IdentityStandard::DidCkb,
            &identity_id_bytes_c,
        )
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?
    .ok_or_else(|| ApiError::not_found("did:ckb item not found"))?;

    // The item's canonical versions held to its row, live or not
    // (`checked_versions`): every out point of its history agrees with the
    // forward index, and a live row's owner holds one of its live cells. A
    // store contradicting itself is refused as itself, before anything is
    // answered from it.
    let history_state = state.clone();
    let history_id = identity_id_bytes.clone();
    tokio::task::spawn_blocking(move || {
        super::asset_history::checked_versions(
            &history_state,
            &history_id,
            NftLifecycleStandard::DidCkb,
        )
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;
    // The live cell a live row names: the one created last (round 2 after
    // the gate, N1; a did:ckb id can have two live cells). A row not live
    // states no cell, whatever cell of the id still lives: the row is its
    // last event's.
    let current = if crate::utils::unread::reads_live(entry.is_live, entry.unread.as_ref()) {
        let outpoints = get_live_item_outpoints_by_ids(
            state.store.as_ref(),
            state.append_only_store.as_ref(),
            ckbadger_store::types::IdentityStandard::DidCkb,
            std::slice::from_ref(&identity_id_bytes),
        )?;
        let (tx_hash, output_index) =
            outpoints.get(&identity_id_bytes).cloned().ok_or_else(|| {
                ApiError::internal(format!(
                    "live did:ckb item missing outpoint index: identity_id=0x{}",
                    hex::encode(&identity_id_bytes)
                ))
            })?;
        Some((tx_hash, output_index))
    } else {
        None
    };
    let (owner_lock_hash, owner_address) = super::assets::item_owner(
        state.store.as_ref(),
        entry.owner_lock_hash.as_deref(),
        &state.ckb_network,
    )?;
    ok(super::assets::with_created_block_timestamp(
        state.store.as_ref(),
        CollectionItemRow {
            nft_id: format!("0x{}", hex::encode(&identity_id_bytes)),
            name: entry.name,
            standard: "did_ckb".to_string(),
            owner_lock_hash,
            owner_address,
            owner_hash_prefix: None,
            did: Some(
                super::asset_protocol::did_ckb_string(&identity_id_bytes)
                    .map_err(|e| ApiError::internal(format!("did:ckb item {identity_id}: {e}")))?,
            ),
            is_live: entry.is_live,
            created_at_block: entry.created_at_block,
            expired_at: None,
            registered_at: None,
            status: None,
            tx_hash: current
                .as_ref()
                .map(|(hash, _)| format!("0x{}", hex::encode(hash))),
            output_index: current.map(|(_, index)| index),
            token_index: None,
            unread: crate::utils::unread::detail_mark(&state.store, entry.unread.as_ref())
                .map_err(|e| ApiError::internal(format!("did:ckb item {identity_id}: {e:#}")))?,
        },
    )?)
}

async fn get_bit_cell_item_detail(
    State(state): State<Arc<AppState>>,
    Path(identity_id): Path<String>,
) -> ApiResult<CollectionItemResponse> {
    let identity_id_bytes = decode_item_id(&identity_id)?;
    let store = state.store.clone();
    let identity_id_bytes_c = identity_id_bytes.clone();
    let entry = tokio::task::spawn_blocking(move || {
        store.get_identity(
            ckbadger_store::types::IdentityStandard::BitCell,
            &identity_id_bytes_c,
        )
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?
    .ok_or_else(|| ApiError::not_found(".bit Cell identity not found"))?;
    let expired_at = match &entry.extra {
        ckbadger_store::types::IdentityExtra::BitCell { expired_at, .. } => Some(*expired_at),
        _ => {
            return Err(ApiError::internal(format!(
                ".bit Cell identity has wrong extra variant: identity_id=0x{}",
                hex::encode(&identity_id_bytes)
            )))
        }
    };
    let unread = crate::utils::unread::detail_mark(&state.store, entry.unread.as_ref())
        .map_err(|e| ApiError::internal(format!(".bit Cell {identity_id}: {e:#}")))?;
    let (tx_hash, output_index) =
        if crate::utils::unread::reads_live(entry.is_live, entry.unread.as_ref()) {
            let outpoints = get_live_item_outpoints_by_ids(
                state.store.as_ref(),
                state.append_only_store.as_ref(),
                ckbadger_store::types::IdentityStandard::BitCell,
                std::slice::from_ref(&identity_id_bytes),
            )?;
            let (tx_hash, output_index) = outpoints.get(&identity_id_bytes).ok_or_else(|| {
                ApiError::internal(format!(
                    "live .bit Cell identity missing outpoint index: identity_id=0x{}",
                    hex::encode(&identity_id_bytes)
                ))
            })?;
            (
                Some(format!("0x{}", hex::encode(tx_hash))),
                Some(*output_index),
            )
        } else {
            (None, None)
        };

    let (owner_lock_hash, owner_address) = super::assets::item_owner(
        state.store.as_ref(),
        entry.owner_lock_hash.as_deref(),
        &state.ckb_network,
    )?;
    ok(super::assets::with_created_block_timestamp(
        state.store.as_ref(),
        CollectionItemRow {
            nft_id: format!("0x{}", hex::encode(&identity_id_bytes)),
            name: entry.name,
            standard: entry.standard.asset_standard().to_string(),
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
            unread,
        },
    )?)
}

async fn list_dotbit_item_activities(
    State(state): State<Arc<AppState>>,
    Path(identity_id): Path<String>,
    Query(params): Query<MnftItemActivitiesParams>,
) -> ApiResult<CursorPaginatedResponse<MnftItemActivityResponse>> {
    let limit = params.limit.clamp(1, 100);
    let action_filter = normalize_identity_activity_action_filter(params.action.as_deref())?;
    let identity_id_bytes = decode_item_id(&identity_id)?;
    // Validated before the existence lookup: request shape is a boundary
    // concern, so whether a malformed cursor is reported must not depend on
    // whether the item happens to exist.
    let cursor = params
        .cursor
        .as_deref()
        .map(decode_activity_cursor)
        .transpose()?;
    let store = state.store.clone();
    let identity_id_bytes_c = identity_id_bytes.clone();
    // The `.bit` item's existence: 404 when the `.bit` standard has no item
    // of the id, whatever another standard holds under it.
    tokio::task::spawn_blocking(move || {
        store.get_identity(
            ckbadger_store::types::IdentityStandard::DotBit,
            &identity_id_bytes_c,
        )
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?
    .ok_or_else(|| ApiError::not_found(".bit item not found"))?;

    let response = build_nft_item_activities_response(
        &state,
        &identity_id_bytes,
        NftLifecycleStandard::DotBit,
        limit,
        cursor,
        action_filter.as_deref(),
    )?;
    ok(response)
}

async fn list_did_ckb_item_activities(
    State(state): State<Arc<AppState>>,
    Path(identity_id): Path<String>,
    Query(params): Query<MnftItemActivitiesParams>,
) -> ApiResult<CursorPaginatedResponse<MnftItemActivityResponse>> {
    let limit = params.limit.clamp(1, 100);
    let action_filter = normalize_identity_activity_action_filter(params.action.as_deref())?;
    let identity_id_bytes = decode_item_id(&identity_id)?;
    // Validated before the existence lookup: request shape is a boundary
    // concern, so whether a malformed cursor is reported must not depend on
    // whether the item happens to exist.
    let cursor = params
        .cursor
        .as_deref()
        .map(decode_activity_cursor)
        .transpose()?;
    let store = state.store.clone();
    let identity_id_bytes_c = identity_id_bytes.clone();
    tokio::task::spawn_blocking(move || {
        store.get_identity(
            ckbadger_store::types::IdentityStandard::DidCkb,
            &identity_id_bytes_c,
        )
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?
    .ok_or_else(|| ApiError::not_found("did:ckb item not found"))?;

    let response = build_nft_item_activities_response(
        &state,
        &identity_id_bytes,
        NftLifecycleStandard::DidCkb,
        limit,
        cursor,
        action_filter.as_deref(),
    )?;
    ok(response)
}

async fn list_bit_cell_item_activities(
    State(state): State<Arc<AppState>>,
    Path(identity_id): Path<String>,
    Query(params): Query<MnftItemActivitiesParams>,
) -> ApiResult<CursorPaginatedResponse<MnftItemActivityResponse>> {
    let limit = params.limit.clamp(1, 100);
    let action_filter = normalize_identity_activity_action_filter(params.action.as_deref())?;
    let identity_id_bytes = decode_item_id(&identity_id)?;
    // Validated before the existence lookup: request shape is a boundary
    // concern, so whether a malformed cursor is reported must not depend on
    // whether the item happens to exist.
    let cursor = params
        .cursor
        .as_deref()
        .map(decode_activity_cursor)
        .transpose()?;
    let store = state.store.clone();
    let identity_id_bytes_c = identity_id_bytes.clone();
    tokio::task::spawn_blocking(move || {
        store.get_identity(
            ckbadger_store::types::IdentityStandard::BitCell,
            &identity_id_bytes_c,
        )
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?
    .ok_or_else(|| ApiError::not_found(".bit Cell identity not found"))?;

    let response = build_nft_item_activities_response(
        &state,
        &identity_id_bytes,
        NftLifecycleStandard::BitCell,
        limit,
        cursor,
        action_filter.as_deref(),
    )?;
    ok(response)
}

// ── `.cell` (DotCell) names ────────────────────────────────────────────────
//
// A `.cell` name stores its owner and manager as the first 20 bytes of a lock
// script hash under data layout 3, and as the whole lock hash under layout 4.
// The API reports a prefix verbatim and resolves it through `CF_LOCK_SCRIPTS`
// when exactly one lock is known for it (an unresolved prefix is reported as
// a prefix, never as a fabricated address), and a whole lock hash exactly
// (`DotCellPartyResolver::resolve_party`).

/// One party of a name, as the chain names it plus whatever it resolves to.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartyRef {
    pub hash_prefix: String,
    pub lock_hash: Option<String>,
    /// The party lock's address (every lock has one); `None` only when the
    /// prefix resolves to no known lock, or a full lock hash names a lock
    /// whose script is not indexed.
    pub address: Option<String>,
    /// The name of the code the party's lock pair runs (`utils::ScriptNamer`,
    /// the one rule; lane rd/api-lock-names): `lockScriptName`, the one name
    /// every route gives a lock's name (lane P2's third round, item 12; it was
    /// `scriptName`).
    pub lock_script_name: Option<String>,
    /// The lock's hash type where its named pair is not the registry's
    /// reference for its code, written beside the name; `None` otherwise.
    pub lock_script_name_by: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodedAddressRef {
    pub address: String,
    pub lock_hash: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DotCellRecordResponse {
    pub key: String,
    pub label: String,
    pub value_hex: String,
    pub value_utf8: Option<String>,
    pub ttl: u32,
    pub decoded_address: Option<DecodedAddressRef>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DotCellNameRef {
    pub identity_id: String,
    pub label: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DotCellOutPointResponse {
    pub tx_hash: String,
    pub index: i16,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DotCellSaleResponse {
    pub price_shannons: String,
    pub seller: PartyRef,
    pub offer_out_point: Option<DotCellOutPointResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DotCellItemResponse {
    pub identity_id: String,
    pub label: String,
    pub name: String,
    pub is_live: bool,
    pub created_at_block: i64,
    pub created_at_tx: String,
    /// The data layout (3 or 4): the name cell's first byte with its high
    /// bit cleared (`ckbadger_store::types::dotcell_layout`).
    pub layout_version: u8,
    /// The name cell's first byte as the chain has it, `0x` and two hex
    /// digits (0x03, 0x04, 0x83 or 0x84): its low seven bits are
    /// `layoutVersion`, its high bit is kept as the chain has it, what it
    /// means not known (store layout 15, lane "protocol drift", V).
    pub first_byte: String,
    pub namespace_args: String,
    pub expired_at: u64,
    pub state: &'static str,
    pub grace_ends_at: u64,
    /// The owner at the width the name's data stores it: under layout 3 its
    /// 20-byte prefix (`hashPrefix`) and the one known lock it begins, under
    /// layout 4 its whole lock hash (`lockHash`) and that lock's address.
    pub owner: PartyRef,
    /// The live `.cell` names the owner prefix holds, this one included when
    /// it is live (ID-DC4 "this address holds 1 cell"): the per-owner counter
    /// the holders list ranks by.
    pub owner_name_count: i64,
    pub manager: PartyRef,
    pub sale: Option<DotCellSaleResponse>,
    pub records: Vec<DotCellRecordResponse>,
    pub records_hash: String,
    pub next_id: String,
    pub parent: Option<DotCellNameRef>,
    /// The first page of live sub-names; the rest are paged through
    /// `…/items/{id_or_name}/children` from `children_next_cursor`.
    pub children: Vec<DotCellNameRef>,
    pub children_has_more: bool,
    pub children_next_cursor: Option<String>,
    pub live_out_point: Option<DotCellOutPointResponse>,
    /// The name's unread mark (`utils::unread::mark_response`): a transaction
    /// made its cell one the read refuses, and every field above is the last
    /// state it read (`live_out_point` null: the cell it read is spent).
    /// `null` otherwise.
    pub unread: Option<crate::utils::unread::UnreadMarkResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DotCellRingResponse {
    pub namespace_args: String,
    pub root_out_point: DotCellOutPointResponse,
    pub first_id: String,
    pub live_count: i64,
    /// The ring root's unread mark: a transaction made the root's cell one
    /// the read refuses, and the fields above are the last state it read
    /// (`utils::unread::mark_response`). `null` otherwise.
    pub unread: Option<crate::utils::unread::UnreadMarkResponse>,
}

/// Parse a `.cell` name as a user typed it: case-insensitive, with or without
/// the `.cell` suffix, returning the canonical lowercase label.
///
/// A name id is `blake2b(label)[..20]`, so a label needs no scan — but an
/// arbitrary string must not be hashed into a lookup either, or every typo
/// becomes a 404 on a name that could never exist. The grammar (spec §1.2) is
/// `[a-z0-9-]`, at most one dot, at most 40 characters; the empty label is the
/// ring root, not an identity. The one grammar check for the item endpoints and
/// search alike.
pub(super) fn parse_dotcell_label(raw: &str) -> Result<String, &'static str> {
    let lowered = raw.to_ascii_lowercase();
    let label = lowered.strip_suffix(".cell").unwrap_or(&lowered);
    if label.is_empty() {
        return Err("Empty .cell label: the empty name is the ring root, not an identity");
    }
    if label.chars().count() > 40 {
        return Err("Invalid .cell label: at most 40 characters");
    }
    if label.matches('.').count() > 1 {
        return Err("Invalid .cell label: at most one dot (a sub-name)");
    }
    if !label
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
    {
        return Err("Invalid .cell label: only a-z, 0-9, - and one dot");
    }
    Ok(label.to_string())
}

/// Accept a 20-byte hex id (`0x…`), a bare label, or `label.cell`.
pub(super) fn decode_dotcell_item_ref(raw: &str) -> Result<[u8; 20], ApiRouteError> {
    if raw.starts_with("0x") {
        return parse_fixed_hex::<20>(raw, ".cell name id", "name id");
    }
    let label = parse_dotcell_label(raw).map_err(ApiError::bad_request)?;
    Ok(ckbadger_store::types::derive_dotcell_id(&label))
}

/// When a name's grace period ends: expiry plus the 30-day grace the contract
/// enforces (the parser's one constant). Expiry is a u40 on chain, so an
/// overflow here is a corrupt stored entry, reported rather than clamped.
fn dotcell_grace_ends_at(identity_id: &[u8], expired_at: u64) -> Result<u64, ApiRouteError> {
    expired_at
        .checked_add(DOTCELL_GRACE_SECONDS)
        .ok_or_else(|| {
            ApiError::internal(format!(
            ".cell expiry overflows the grace period: identity_id=0x{}, expired_at={expired_at}",
            hex::encode(identity_id)
        ))
        })
}

fn dotcell_state(
    is_live: bool,
    expired_at: u64,
    grace_ends_at: u64,
    tip_seconds: u64,
) -> &'static str {
    if !is_live {
        return "recycled";
    }
    if tip_seconds < expired_at {
        "active"
    } else if tip_seconds < grace_ends_at {
        "grace"
    } else {
        "free"
    }
}

/// The lock a 20-byte owner prefix resolved to: its hash and its script.
struct ResolvedLock {
    lock_hash: Vec<u8>,
    entry: LockScriptEntry,
}

pub(super) struct DotCellPartyResolver<'a> {
    pub(super) store: &'a CkbadgerStore,
    pub(super) network: &'a str,
    /// The request's script names (`utils::ScriptNamer`, the one rule).
    pub(super) names: std::cell::RefCell<crate::utils::ScriptNamer<'a>>,
}

impl<'a> DotCellPartyResolver<'a> {
    pub(super) fn new(store: &'a CkbadgerStore, network: &'a str) -> Self {
        Self {
            store,
            network,
            names: std::cell::RefCell::new(crate::utils::ScriptNamer::new(store)),
        }
    }
}

impl DotCellPartyResolver<'_> {
    /// Resolve one 20-byte owner/manager prefix (data layout 3, and a holder
    /// row's key), keeping the lock script it resolved to. An ambiguous
    /// prefix (two known locks share it) is an internal error naming both,
    /// never a guess.
    ///
    /// The sale check needs that script, and re-reading it by hash would be a
    /// second read of the row this one just returned — two reads that can only
    /// ever disagree if something is broken, and a disagreement the caller
    /// would then have to invent a meaning for.
    fn resolve_with_lock(
        &self,
        prefix: &[u8; 20],
    ) -> Result<(PartyRef, Option<ResolvedLock>), ApiRouteError> {
        let hash_prefix = format!("0x{}", hex::encode(prefix));
        let resolved = self
            .store
            .resolve_lock_hash_prefix(prefix)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let Some((lock_hash, entry)) = resolved else {
            return Ok((
                PartyRef {
                    hash_prefix,
                    lock_hash: None,
                    address: None,
                    lock_script_name: None,
                    lock_script_name_by: None,
                },
                None,
            ));
        };
        let address = encode_lock_address(
            &lock_hash,
            &entry.code_hash,
            entry.hash_type,
            &entry.args,
            self.network,
        )
        .map_err(|e| ApiError::internal(format!("{e:#}")))?;
        // The name of the code the lock's pair runs, the one rule
        // (`utils::ScriptNamer`).
        let lock_name = self
            .names
            .borrow_mut()
            .name_stored(&entry.code_hash, entry.hash_type)
            .map_err(|e| ApiError::internal(format!("{e:#}")))?;
        Ok((
            PartyRef {
                hash_prefix,
                lock_hash: Some(format!("0x{}", hex::encode(lock_hash))),
                address: Some(address),
                lock_script_name_by: lock_name.as_ref().and_then(|name| name.by()),
                lock_script_name: lock_name.map(|name| name.name),
            },
            Some(ResolvedLock {
                lock_hash: lock_hash.to_vec(),
                entry,
            }),
        ))
    }

    /// Resolve a full 32-byte lock hash (a sale's seller).
    fn resolve_full(&self, lock_hash: &[u8; 32]) -> Result<PartyRef, ApiRouteError> {
        Ok(self.resolve_full_with_lock(lock_hash)?.0)
    }

    /// The same resolution of a whole lock hash, keeping the lock script it
    /// names when the store holds it: exact, no prefix resolve.
    fn resolve_full_with_lock(
        &self,
        lock_hash: &[u8; 32],
    ) -> Result<(PartyRef, Option<ResolvedLock>), ApiRouteError> {
        let resolved = resolve_lock_address(self.store, lock_hash, self.network)
            .map_err(|e| ApiError::internal(format!("{e:#}")))?;
        let (address, lock_name, lock) = match resolved {
            Some(resolved) => (
                Some(resolved.address),
                self.names
                    .borrow_mut()
                    .name_stored(&resolved.entry.code_hash, resolved.entry.hash_type)
                    .map_err(|e| ApiError::internal(format!("{e:#}")))?,
                Some(ResolvedLock {
                    lock_hash: lock_hash.to_vec(),
                    entry: resolved.entry,
                }),
            ),
            None => (None, None, None),
        };
        Ok((
            PartyRef {
                hash_prefix: format!("0x{}", hex::encode(&lock_hash[..20])),
                lock_hash: Some(format!("0x{}", hex::encode(lock_hash))),
                address,
                lock_script_name_by: lock_name.as_ref().and_then(|name| name.by()),
                lock_script_name: lock_name.map(|name| name.name),
            },
            lock,
        ))
    }

    /// One party of a name at the width the name's data stores it (store
    /// layout 15, lane "protocol drift", V): a 20-byte prefix (data layout 3)
    /// resolved through `CF_LOCK_SCRIPTS` as before, a whole lock hash
    /// (layout 4) resolved exactly. THE one resolution of a name's owner,
    /// manager or version editor.
    pub(super) fn resolve_party(&self, party: &ParticipantId) -> Result<PartyRef, ApiRouteError> {
        Ok(self.resolve_party_with_lock(party)?.0)
    }

    fn resolve_party_with_lock(
        &self,
        party: &ParticipantId,
    ) -> Result<(PartyRef, Option<ResolvedLock>), ApiRouteError> {
        match party {
            ParticipantId::LockPrefix(prefix) => self.resolve_with_lock(prefix),
            ParticipantId::Lock(hash) => self.resolve_full_with_lock(hash),
        }
    }
}

/// One record as the API serves it — the identity page and the tx page's
/// witness view both build records through here.
pub(super) fn dotcell_record_response(
    record: &ckbadger_store::types::DotCellRecord,
) -> DotCellRecordResponse {
    let value_utf8 = std::str::from_utf8(&record.value).ok().map(str::to_string);
    // Only `address.309` is a CKB address; the other `address.*` keys are BTC
    // and ETH addresses, which this decoder would reject anyway.
    let decoded_address = if record.key == "address.309" {
        value_utf8.as_deref().and_then(|value| {
            crate::utils::address::parse_address_to_script(value)
                .ok()
                .map(|script| DecodedAddressRef {
                    address: value.to_string(),
                    lock_hash: format!(
                        "0x{}",
                        hex::encode(crate::utils::address::compute_script_hash(
                            &script.code_hash,
                            script.hash_type,
                            &script.args,
                        ))
                    ),
                })
        })
    } else {
        None
    };
    DotCellRecordResponse {
        key: record.key.clone(),
        label: record.label.clone(),
        value_hex: format!("0x{}", hex::encode(&record.value)),
        value_utf8,
        ttl: record.ttl,
        decoded_address,
    }
}

fn dotcell_name_ref(
    identity_id: &[u8],
    entry: &ckbadger_store::types::IdentityEntry,
) -> Result<DotCellNameRef, ApiRouteError> {
    let label = match &entry.extra {
        ckbadger_store::types::IdentityExtra::DotCell { label, .. } => label.clone(),
        _ => {
            return Err(ApiError::internal(format!(
                ".cell identity has wrong extra variant: identity_id=0x{}",
                hex::encode(identity_id)
            )))
        }
    };
    Ok(DotCellNameRef {
        identity_id: format!("0x{}", hex::encode(identity_id)),
        name: format!("{label}.cell"),
        label,
    })
}

async fn get_dotcell_item_detail(
    State(state): State<Arc<AppState>>,
    Path(id_or_name): Path<String>,
) -> ApiResult<DotCellItemResponse> {
    let network = state.network();
    let identity_id = decode_dotcell_item_ref(&id_or_name)?;
    let store = state.store.clone();
    let entry = tokio::task::spawn_blocking(move || {
        store.get_identity(
            ckbadger_store::types::IdentityStandard::DotCell,
            &identity_id,
        )
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?
    .ok_or_else(|| ApiError::not_found(".cell name not found"))?;
    let (
        label,
        namespace_args,
        first_byte,
        expired_at,
        owner_party,
        manager_party,
        next_id,
        records_hash,
        records,
        parent_id,
    ) = match &entry.extra {
        // A name keeps its first byte and its owner and manager at the width
        // its layout stores (store layout 15, lane "protocol drift", V).
        ckbadger_store::types::IdentityExtra::DotCell {
            label,
            namespace_args,
            first_byte,
            expired_at,
            owner,
            manager,
            next_id,
            records_hash,
            records,
            parent_id,
        } => (
            label.clone(),
            *namespace_args,
            *first_byte,
            *expired_at,
            *owner,
            *manager,
            *next_id,
            *records_hash,
            records.clone(),
            *parent_id,
        ),
        _ => {
            return Err(ApiError::internal(format!(
                ".cell identity has wrong extra variant: identity_id=0x{}",
                hex::encode(identity_id)
            )))
        }
    };

    let store = state.store.as_ref();
    let resolver = DotCellPartyResolver::new(store, &state.ckb_network);
    // Each party at its stored width (`resolve_party`): a layout 4 owner is
    // its whole lock hash, resolved exactly; the owner index counts names by
    // the owner's first 20 bytes under either layout.
    let (owner, owner_lock) = resolver.resolve_party_with_lock(&owner_party)?;
    let manager = resolver.resolve_party(&manager_party)?;
    let owner_hash20 = owner_party.prefix20();
    let owner_name_count = store
        .get_dotcell_owner20_count(&DOTCELL_SENTINEL_COLLECTION, &owner_hash20)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    if owner_name_count < i64::from(entry.is_live) {
        return Err(ApiError::internal(format!(
            ".cell owner counter disagrees with the name: {label}.cell (0x{}) is_live={} but its owner 0x{} holds {owner_name_count}",
            hex::encode(identity_id),
            entry.is_live,
            hex::encode(owner_hash20)
        )));
    }

    // A name is for sale when its owner prefix IS a Sale Lock instance's hash
    // prefix — a property of the name, never of an offer cell's existence.
    //
    // A Sale Lock instance is the indexer's (`dotcell_detector`, PROTO-011;
    // one rule for both): a lock with the Sale Lock's code whose args are a
    // sale, `seller32 ‖ price` (`parse_sale_lock_args` reads them). A lock
    // does not run when its cell is created, so a name's owner can point the
    // prefix at a lock with the Sale Lock's code and args that are no sale;
    // that lock is no instance, the name is not listed, and its owner is the
    // lock it is (the `owner` field names it by the code it runs). The prefix
    // resolving to no known lock, or to a lock with other code, is no sale
    // either. Every case is decided by what the owner's lock IS, never by a
    // read failing.
    let sale = match owner_lock {
        Some(ResolvedLock { lock_hash, entry })
            if ckbadger_indexer::parser::DotCellParser::is_sale_lock(
                network,
                &entry.code_hash,
                entry.hash_type,
            ) =>
        {
            match ckbadger_indexer::parser::DotCellParser::parse_sale_lock_args(&entry.args) {
                Ok((seller32, price)) => {
                    let offer_out_point = store
                        .list_cells_by_lock(&lock_hash, 1, None, state.append_only_store.as_ref())
                        .map_err(|e| ApiError::internal(e.to_string()))?
                        .into_iter()
                        .next()
                        .map(|(tx_hash, index, _)| DotCellOutPointResponse {
                            tx_hash: format!("0x{}", hex::encode(tx_hash)),
                            index,
                        });
                    Some(DotCellSaleResponse {
                        price_shannons: price.to_string(),
                        seller: resolver.resolve_full(&seller32)?,
                        offer_out_point,
                    })
                }
                // Args that are no sale: the Sale Lock's code, no instance.
                Err(_) => None,
            }
        }
        // No known lock, or a lock with other code.
        None | Some(_) => None,
    };

    let parent = match parent_id {
        Some(parent_id) => store
            .get_identity(ckbadger_store::types::IdentityStandard::DotCell, &parent_id)
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map(|parent| dotcell_name_ref(&parent_id, &parent))
            .transpose()?,
        None => None,
    };

    let children =
        dotcell_children_page(store, &identity_id, None, DOTCELL_CHILDREN_DEFAULT_LIMIT)?;

    let unread = crate::utils::unread::detail_mark(store, entry.unread.as_ref()).map_err(|e| {
        ApiError::internal(format!(".cell name 0x{}: {e:#}", hex::encode(identity_id)))
    })?;
    let live_out_point = if crate::utils::unread::reads_live(entry.is_live, entry.unread.as_ref()) {
        let outpoints = get_live_item_outpoints_by_ids(
            store,
            state.append_only_store.as_ref(),
            ckbadger_store::types::IdentityStandard::DotCell,
            std::slice::from_ref(&identity_id.to_vec()),
        )?;
        outpoints
            .get(identity_id.as_slice())
            .map(|(tx_hash, index)| DotCellOutPointResponse {
                tx_hash: format!("0x{}", hex::encode(tx_hash)),
                index: *index,
            })
    } else {
        None
    };

    let grace_ends_at = dotcell_grace_ends_at(&identity_id, expired_at)?;

    // Expiry state is measured against the chain's own clock.
    let tip_seconds = store
        .get_sync_tip_block()
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map(|(_, header)| header.timestamp / 1000)
        .ok_or_else(|| {
            ApiError::internal(".cell expiry state needs a chain tip, and none is indexed")
        })?;
    let tip_seconds = u64::try_from(tip_seconds)
        .map_err(|_| ApiError::internal(format!("negative tip block timestamp: {tip_seconds}")))?;

    ok(DotCellItemResponse {
        identity_id: format!("0x{}", hex::encode(identity_id)),
        name: format!("{label}.cell"),
        label,
        is_live: entry.is_live,
        created_at_block: entry.created_at_block,
        created_at_tx: format!("0x{}", hex::encode(&entry.created_at_tx)),
        layout_version: ckbadger_store::types::dotcell_layout(first_byte),
        first_byte: format!("0x{first_byte:02x}"),
        namespace_args: format!("0x{}", hex::encode(namespace_args)),
        expired_at,
        state: dotcell_state(entry.is_live, expired_at, grace_ends_at, tip_seconds),
        grace_ends_at,
        owner,
        owner_name_count,
        manager,
        sale,
        records: records.iter().map(dotcell_record_response).collect(),
        records_hash: format!("0x{}", hex::encode(records_hash)),
        next_id: format!("0x{}", hex::encode(next_id)),
        parent,
        children: children.rows,
        children_has_more: children.next_cursor.is_some(),
        children_next_cursor: children.next_cursor,
        live_out_point,
        unread,
    })
}

/// Sub-names one detail response carries, and the default page of the
/// children endpoint.
const DOTCELL_CHILDREN_DEFAULT_LIMIT: usize = 50;
/// The most sub-names one children page carries.
const DOTCELL_CHILDREN_MAX_LIMIT: usize = 200;

fn default_dotcell_children_limit() -> i64 {
    DOTCELL_CHILDREN_DEFAULT_LIMIT as i64
}

#[derive(Debug, Deserialize)]
pub struct DotCellChildrenParams {
    #[serde(default = "default_dotcell_children_limit")]
    limit: i64,
    cursor: Option<String>,
}

/// One page of a name's live sub-names, and the cursor to the next page.
struct DotCellChildrenPage {
    rows: Vec<DotCellNameRef>,
    next_cursor: Option<String>,
}

/// A page of `parent_id`'s live sub-names, in id order, after `cursor`.
///
/// The parent→child index holds every sub-name ever registered under the
/// parent, a recycled one included (the same semantics as the sentinel index,
/// and what the reorg rebuild reproduces); liveness is decided here, on read.
/// Entries are read a chunk at a time with one `multi_get` each.
fn dotcell_children_page(
    store: &CkbadgerStore,
    parent_id: &[u8; 20],
    cursor: Option<[u8; 20]>,
    limit: usize,
) -> Result<DotCellChildrenPage, ApiRouteError> {
    let parent_key = ckbadger_store::keys::pad_id_32(parent_id);
    let chunk = (limit + 1).max(64);
    let mut rows: Vec<DotCellNameRef> = Vec::with_capacity(limit + 1);
    let mut scan_cursor: Option<Vec<u8>> = cursor.map(|id| id.to_vec());

    'scan: loop {
        let ids = store
            .list_identity_ids_by_collection(&parent_key, scan_cursor.as_deref(), chunk)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let entries = store
            .get_identities(ckbadger_store::types::IdentityStandard::DotCell, &ids)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        for (child_id, entry) in ids.iter().zip(entries) {
            let child = entry.ok_or_else(|| {
                ApiError::internal(format!(
                    ".cell sub-name index points at a missing identity: parent_id=0x{}, identity_id=0x{}",
                    hex::encode(parent_id),
                    hex::encode(child_id)
                ))
            })?;
            if !child.is_live {
                continue;
            }
            rows.push(dotcell_name_ref(child_id, &child)?);
            if rows.len() > limit {
                break 'scan;
            }
        }
        if ids.len() < chunk {
            break;
        }
        scan_cursor = ids.last().cloned();
    }

    let has_more = rows.len() > limit;
    rows.truncate(limit);
    let next_cursor = if has_more {
        rows.last().map(|row| row.identity_id.clone())
    } else {
        None
    };
    Ok(DotCellChildrenPage { rows, next_cursor })
}

async fn list_dotcell_item_children(
    State(state): State<Arc<AppState>>,
    Path(id_or_name): Path<String>,
    Query(params): Query<DotCellChildrenParams>,
) -> ApiResult<CursorPaginatedResponse<DotCellNameRef>> {
    let limit = params.limit.clamp(1, DOTCELL_CHILDREN_MAX_LIMIT as i64) as usize;
    let parent_id = decode_dotcell_item_ref(&id_or_name)?;
    let cursor = params
        .cursor
        .as_deref()
        .map(|raw| parse_fixed_hex::<20>(raw, ".cell children cursor", "name id"))
        .transpose()?;
    let store = state.store.clone();
    let page = tokio::task::spawn_blocking(move || -> Result<_, ApiRouteError> {
        store
            .get_identity(ckbadger_store::types::IdentityStandard::DotCell, &parent_id)
            .map_err(|e| ApiError::internal(e.to_string()))?
            .ok_or_else(|| ApiError::not_found(".cell name not found"))?;
        dotcell_children_page(store.as_ref(), &parent_id, cursor, limit)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;

    ok(CursorPaginatedResponse::without_total(
        page.rows,
        limit as i64,
        page.next_cursor,
    ))
}

async fn list_dotcell_item_activities(
    State(state): State<Arc<AppState>>,
    Path(id_or_name): Path<String>,
    Query(params): Query<MnftItemActivitiesParams>,
) -> ApiResult<CursorPaginatedResponse<MnftItemActivityResponse>> {
    let limit = params.limit.clamp(1, 100);
    let action_filter = normalize_identity_activity_action_filter(params.action.as_deref())?;
    let identity_id = decode_dotcell_item_ref(&id_or_name)?;
    let cursor = params
        .cursor
        .as_deref()
        .map(decode_activity_cursor)
        .transpose()?;
    let store = state.store.clone();
    tokio::task::spawn_blocking(move || {
        store.get_identity(
            ckbadger_store::types::IdentityStandard::DotCell,
            &identity_id,
        )
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?
    .ok_or_else(|| ApiError::not_found(".cell name not found"))?;

    let response = build_nft_item_activities_response(
        &state,
        &identity_id,
        NftLifecycleStandard::DotCell,
        limit,
        cursor,
        action_filter.as_deref(),
    )?;
    ok(response)
}

async fn get_dotcell_ring(State(state): State<Arc<AppState>>) -> ApiResult<DotCellRingResponse> {
    let store = state.store.clone();
    let rings = tokio::task::spawn_blocking(move || store.list_dotcell_rings())
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;
    if rings.len() > 1 {
        return Err(ApiError::internal(format!(
            "a network runs exactly one .cell namespace, found {}",
            rings.len()
        )));
    }
    let (namespace_args, root) = rings
        .into_iter()
        .next()
        .ok_or_else(|| ApiError::not_found(".cell ring root not indexed on this network"))?;
    let aggregate = state
        .store
        .get_identity_collection_aggregate(&DOTCELL_SENTINEL_COLLECTION)
        .map_err(|e| ApiError::internal(format!(".cell ring aggregate read failed: {e}")))?;
    let live_count = match aggregate {
        Some(agg) if agg.live_count >= 0 => agg.live_count,
        Some(agg) => {
            return Err(ApiError::internal(format!(
                ".cell ring aggregate has negative live_count: namespace=0x{} count={}",
                hex::encode(namespace_args),
                agg.live_count
            )))
        }
        None => {
            // A root may be committed before the first name; the writer does
            // not create an aggregate for that root-only state. A membership
            // row proves names exist, so an absent aggregate is then corrupt.
            let members = state
                .store
                .list_identity_ids_by_collection(&DOTCELL_SENTINEL_COLLECTION, None, 1)
                .map_err(|e| {
                    ApiError::internal(format!(".cell ring membership read failed: {e}"))
                })?;
            if !members.is_empty() {
                return Err(ApiError::internal(format!(
                    ".cell ring aggregate missing with indexed member: namespace=0x{} member=0x{}",
                    hex::encode(namespace_args),
                    hex::encode(&members[0])
                )));
            }
            0
        }
    };

    ok(DotCellRingResponse {
        namespace_args: format!("0x{}", hex::encode(namespace_args)),
        root_out_point: DotCellOutPointResponse {
            tx_hash: format!("0x{}", hex::encode(&root.root_tx_hash)),
            index: root.root_output_index,
        },
        first_id: format!("0x{}", hex::encode(root.first_id)),
        live_count,
        unread: crate::utils::unread::detail_mark(&state.store, root.unread.as_ref()).map_err(
            |e| {
                ApiError::internal(format!(
                    ".cell ring root 0x{}: {e:#}",
                    hex::encode(namespace_args)
                ))
            },
        )?,
    })
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        // Registered before the generic `{collection_id}` routes so `ring` and
        // `items/{id_or_name}` are not read as a collection id.
        .route("/assets/identities/dotcell/ring", get(get_dotcell_ring))
        .route(
            "/assets/identities/dotcell/items/{id_or_name}",
            get(get_dotcell_item_detail),
        )
        .route(
            "/assets/identities/dotcell/items/{id_or_name}/activities",
            get(list_dotcell_item_activities),
        )
        .route(
            "/assets/identities/dotcell/items/{id_or_name}/children",
            get(list_dotcell_item_children),
        )
        .route(
            "/assets/identities/dotbit/items/{identity_id}",
            get(get_dotbit_item_detail),
        )
        .route(
            "/assets/identities/dotbit/items/{identity_id}/activities",
            get(list_dotbit_item_activities),
        )
        .route(
            "/assets/identities/did/items/{identity_id}",
            get(get_did_ckb_item_detail),
        )
        .route(
            "/assets/identities/did/items/{identity_id}/activities",
            get(list_did_ckb_item_activities),
        )
        .route(
            "/assets/identities/bit-cell/items/{identity_id}",
            get(get_bit_cell_item_detail),
        )
        .route(
            "/assets/identities/bit-cell/items/{identity_id}/activities",
            get(list_bit_cell_item_activities),
        )
        .route(
            "/assets/identities/{collection_id}",
            get(get_identity_collection),
        )
        .route(
            "/assets/identities/{collection_id}/holders",
            get(list_identity_collection_holders),
        )
        .route(
            "/assets/identities/{collection_id}/activities",
            get(list_identity_collection_activities),
        )
        .route(
            "/assets/identities/{collection_id}/items",
            get(list_identity_collection_items),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ckbadger_store::types::{
        BIT_CELL_SENTINEL_COLLECTION, DID_CKB_SENTINEL_COLLECTION, DOTBIT_SENTINEL_COLLECTION,
    };

    #[test]
    fn test_decode_identity_collection_id_aliases() {
        let dotbit = decode_identity_collection_id("dotbit").unwrap();
        assert_eq!(dotbit, DOTBIT_SENTINEL_COLLECTION.to_vec());

        let dotbit_alt = decode_identity_collection_id(".bit").unwrap();
        assert_eq!(dotbit_alt, DOTBIT_SENTINEL_COLLECTION.to_vec());

        let did_ckb = decode_identity_collection_id("did:ckb").unwrap();
        assert_eq!(did_ckb, DID_CKB_SENTINEL_COLLECTION.to_vec());

        let did_ckb_alt = decode_identity_collection_id("did_ckb").unwrap();
        assert_eq!(did_ckb_alt, DID_CKB_SENTINEL_COLLECTION.to_vec());

        let bit_cell = decode_identity_collection_id("bit_cell").unwrap();
        assert_eq!(bit_cell, BIT_CELL_SENTINEL_COLLECTION.to_vec());

        let bit_cell_alt = decode_identity_collection_id(".bit-cell").unwrap();
        assert_eq!(bit_cell_alt, BIT_CELL_SENTINEL_COLLECTION.to_vec());
    }

    #[test]
    fn parse_dotcell_label_is_case_insensitive_and_keeps_the_grammar() {
        assert_eq!(parse_dotcell_label("ALICE.cell").unwrap(), "alice");
        assert_eq!(
            parse_dotcell_label("Shop.Alice.CELL").unwrap(),
            "shop.alice"
        );
        assert_eq!(parse_dotcell_label("my-name").unwrap(), "my-name");
        assert!(parse_dotcell_label(".cell").is_err(), "the ring root");
        assert!(parse_dotcell_label("a.b.c").is_err(), "two dots");
        assert!(parse_dotcell_label("under_score").is_err());
        assert!(parse_dotcell_label(&"a".repeat(41)).is_err());
    }

    #[test]
    fn dotcell_item_ref_accepts_an_id_or_a_name() {
        let id = format!("0x{}", "ab".repeat(20));
        assert_eq!(decode_dotcell_item_ref(&id).unwrap(), [0xab; 20]);
        assert_eq!(
            decode_dotcell_item_ref("Support.cell").unwrap(),
            ckbadger_store::types::derive_dotcell_id("support")
        );
        assert!(decode_dotcell_item_ref("0x1234").is_err());
        assert!(decode_dotcell_item_ref("0xzz").is_err());
    }

    #[test]
    fn dotcell_grace_uses_the_parser_constant_and_reports_overflow() {
        assert_eq!(
            dotcell_grace_ends_at(&[0x01; 20], 1_000).unwrap(),
            1_000 + DOTCELL_GRACE_SECONDS
        );
        assert!(dotcell_grace_ends_at(&[0x01; 20], u64::MAX).is_err());
    }

    #[test]
    fn test_decode_identity_collection_id_case_insensitive() {
        let result = decode_identity_collection_id("DotBit").unwrap();
        assert_eq!(result, DOTBIT_SENTINEL_COLLECTION.to_vec());

        let result = decode_identity_collection_id("DID:CKB").unwrap();
        assert_eq!(result, DID_CKB_SENTINEL_COLLECTION.to_vec());

        let result = decode_identity_collection_id("BIT-CELL").unwrap();
        assert_eq!(result, BIT_CELL_SENTINEL_COLLECTION.to_vec());
    }

    #[test]
    fn test_decode_identity_collection_id_hex() {
        let hex_id = format!("0x{}", hex::encode(DOTBIT_SENTINEL_COLLECTION));
        let result = decode_identity_collection_id(&hex_id).unwrap();
        assert_eq!(result, DOTBIT_SENTINEL_COLLECTION.to_vec());
    }

    #[test]
    fn test_decode_identity_collection_id_rejects_non_identity() {
        // Random 32-byte hex that isn't an identity sentinel
        let non_identity = "0x".to_string() + &"aa".repeat(32);
        let result = decode_identity_collection_id(&non_identity);
        assert!(result.is_err());
    }

    #[test]
    fn test_decode_identity_collection_id_rejects_invalid_hex() {
        let result = decode_identity_collection_id("not_hex_at_all_zzzz");
        assert!(result.is_err());
    }

    #[test]
    fn test_decode_identity_holders_cursor_valid() {
        let lock_hash_hex = "aa".repeat(32);
        let cursor = format!("42:{}", lock_hash_hex);
        let (count, lock_hash) = decode_identity_holders_cursor(&cursor).unwrap();
        assert_eq!(count, 42);
        assert_eq!(lock_hash.len(), 32);
        assert_eq!(hex::encode(&lock_hash), lock_hash_hex);
    }

    #[test]
    fn test_decode_identity_holders_cursor_with_0x_prefix() {
        let lock_hash_hex = "bb".repeat(32);
        let cursor = format!("10:0x{}", lock_hash_hex);
        let (count, lock_hash) = decode_identity_holders_cursor(&cursor).unwrap();
        assert_eq!(count, 10);
        assert_eq!(hex::encode(&lock_hash), lock_hash_hex);
    }

    #[test]
    fn test_decode_identity_holders_cursor_rejects_extra_parts() {
        let cursor = format!("42:{}:extra", "aa".repeat(32));
        assert!(decode_identity_holders_cursor(&cursor).is_err());
    }

    #[test]
    fn test_decode_identity_holders_cursor_rejects_bad_count() {
        let cursor = format!("notanum:{}", "aa".repeat(32));
        assert!(decode_identity_holders_cursor(&cursor).is_err());
    }

    #[test]
    fn test_decode_identity_holders_cursor_rejects_wrong_length_hash() {
        // Only 16 bytes instead of 32
        let cursor = format!("5:{}", "cc".repeat(16));
        assert!(decode_identity_holders_cursor(&cursor).is_err());
    }

    #[test]
    fn test_decode_identity_holders_cursor_rejects_missing_hash() {
        assert!(decode_identity_holders_cursor("42").is_err());
    }
}
