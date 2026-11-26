use axum::{
    extract::{Query, State},
    routing::get,
    Router,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;

use crate::response::{ok, ApiError, ApiResult, ApiRouteError};
use crate::routes::address_presence::{address_presence, AddressPresence};
use crate::routes::tx_lookup::fetch_transaction_lookup;
use crate::utils::address::{parse_address_to_script, script_to_address};
use crate::utils::{
    address_to_lock_script_hash, is_ckb_address, is_known_script_name, is_valid_block_number,
    resolve_script_by_hash, CurrentScriptVersionResolution,
};
use crate::warmup::{CachedAssetEntry, CachedScriptEntry, CACHE_KEY_SCRIPTS_NAMED};
use crate::AppState;
use tracing::instrument;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/search", get(search))
}

#[derive(Debug, Deserialize)]
pub struct SearchParams {
    q: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub result_type: String,
    pub id: String,
    pub label: String,
    pub url: String,
    pub match_kind: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub results: Vec<SearchResult>,
    pub query: String,
    pub normalized_query: String,
    pub ambiguous: bool,
}

const MAX_RESULTS: usize = 20;
const NAME_MATCH_LIMIT: usize = 6;
const SPORE_NAME_SCAN_LIMIT: usize = 5_000;
type CachedTokenMatch = (String, Option<String>, Option<String>, bool, bool, i64);

fn cached_token_name_symbol_match(entry: &CachedAssetEntry, pattern: &str) -> Option<(bool, bool)> {
    let name_match = entry
        .name
        .as_ref()
        .map(|name| name.to_ascii_lowercase().contains(pattern))
        .unwrap_or(false);
    let symbol_match = entry
        .symbol
        .as_ref()
        .map(|symbol| symbol.to_ascii_lowercase().contains(pattern))
        .unwrap_or(false);
    if !name_match && !symbol_match {
        return None;
    }
    Some((name_match, symbol_match))
}

fn cached_cluster_match(entry: &CachedAssetEntry, pattern: &str) -> Option<(String, String, i64)> {
    if entry.standard != "spore" {
        return None;
    }
    let name = entry.name.clone()?;
    if !name.to_ascii_lowercase().contains(pattern) {
        return None;
    }
    let cluster_id = entry.cluster_id.clone().unwrap_or_else(|| entry.id.clone());
    Some((cluster_id, name, entry.transfers_count))
}

fn cached_object_collection_match(
    entry: &CachedAssetEntry,
    pattern: &str,
) -> Option<(String, String, String, i64)> {
    if entry.standard == "spore" {
        return None;
    }
    let name = entry.name.clone()?;
    if !name.to_ascii_lowercase().contains(pattern) {
        return None;
    }
    Some((
        entry.id.clone(),
        name,
        object_collection_href(&entry.standard, &entry.id),
        entry.holders_count,
    ))
}

/// The page that owns an object-collection hit.
///
/// A search result's `url` must be the canonical page for the resource, not a
/// URL that happens to redirect. `/objects/{id}` serves 32-byte Spore object
/// IDs; an mNFT class ID is 24 bytes and belongs to `/classes/{id}`, and the
/// identity standards have their own pages. Emitting `/objects/{id}` for all of
/// them sent an mNFT class hit to an endpoint that cannot address it.
///
/// Mirrors `getIdentityCollectionHref` / `getMnftClassDetailHref` in
/// `frontend/lib/detail-routes.ts`.
fn object_collection_href(standard: &str, collection_hex: &str) -> String {
    if let Some(identity) = ckbadger_store::types::identity_alias(standard) {
        return format!(
            "/identities/{}",
            ckbadger_store::types::identity_route_slug(identity)
        );
    }
    match standard {
        "m-nft" => format!("/classes/{}", collection_hex),
        _ => format!("/objects/{}", collection_hex),
    }
}

/// The `.cell` label a query names, if it could be one.
///
/// Free text: a query that is not a label is simply not a `.cell` hit, so the
/// grammar's rejection means "no", not an error. The grammar itself is the one
/// the item endpoints use (spec §1.2).
fn dotcell_label_from_query(query: &str) -> Option<String> {
    super::identities::parse_dotcell_label(query.trim()).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchScope {
    All,
    Block,
    Transaction,
    Address,
    Cell,
    Script,
    Token,
    Spore,
    Cluster,
    Asset,
}

#[derive(Default)]
struct SearchAccumulator {
    results: Vec<SearchResult>,
    dedupe: HashSet<(String, String)>,
}

impl SearchAccumulator {
    fn push(&mut self, result: SearchResult) {
        if self.results.len() >= MAX_RESULTS {
            return;
        }

        let key = (result.result_type.clone(), result.id.clone());
        if self.dedupe.insert(key) {
            self.results.push(result);
        }
    }
}

#[derive(Debug, Clone)]
struct ParsedOutpoint {
    tx_hash_bytes: Vec<u8>,
    output_index: i16,
    normalized: String,
}

fn parse_scope(query: &str) -> (SearchScope, &str) {
    let Some((raw_prefix, raw_body)) = query.split_once(':') else {
        return (SearchScope::All, query);
    };

    let scope = match raw_prefix.trim().to_ascii_lowercase().as_str() {
        "block" => SearchScope::Block,
        "tx" => SearchScope::Transaction,
        "addr" | "address" => SearchScope::Address,
        "cell" => SearchScope::Cell,
        "script" => SearchScope::Script,
        "token" => SearchScope::Token,
        "spore" => SearchScope::Spore,
        "cluster" => SearchScope::Cluster,
        "asset" => SearchScope::Asset,
        _ => SearchScope::All,
    };

    if scope == SearchScope::All {
        (SearchScope::All, query)
    } else {
        (scope, raw_body)
    }
}

fn scope_allows(scope: SearchScope, allowed: &[SearchScope]) -> bool {
    scope == SearchScope::All || allowed.contains(&scope)
}

fn normalize_hash32(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let no_prefix = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if no_prefix.len() != 64 || !no_prefix.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("0x{}", no_prefix.to_ascii_lowercase()))
}

/// Truncate a `0x`-prefixed hash to `0xAAAA...BBBB`, matching the frontend
/// `truncateHash(hash, 6, 4)` shape used by the spore detail page title.
fn short_hash(hash: &str) -> String {
    if hash.len() <= 10 {
        return hash.to_string();
    }
    format!("{}...{}", &hash[..6], &hash[hash.len() - 4..])
}

fn parse_output_index(raw: &str) -> Option<i16> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let parsed_u32 = if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        trimmed.parse::<u32>().ok()?
    };

    i16::try_from(parsed_u32).ok()
}

fn parse_outpoint(value: &str) -> Option<ParsedOutpoint> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }

    let delimiter_index = [trimmed.rfind('-'), trimmed.rfind(':'), trimmed.rfind('#')]
        .into_iter()
        .flatten()
        .max()?;

    if delimiter_index < 1 || delimiter_index >= trimmed.len() - 1 {
        return None;
    }

    let tx_hash = normalize_hash32(&trimmed[..delimiter_index])?;
    let tx_hash_bytes = hex::decode(&tx_hash[2..]).ok()?;
    let output_index = parse_output_index(&trimmed[delimiter_index + 1..])?;
    let normalized = format!("{}-{}", tx_hash, output_index);

    Some(ParsedOutpoint {
        tx_hash_bytes,
        output_index,
        normalized,
    })
}

fn normalized_query_for_response(query: &str) -> String {
    let trimmed = query.trim();
    if let Some(outpoint) = parse_outpoint(trimmed) {
        return outpoint.normalized;
    }
    if let Some(hash) = normalize_hash32(trimmed) {
        return hash;
    }
    trimmed.to_string()
}

#[instrument(skip(state), level = "debug")]
async fn search(
    State(state): State<Arc<AppState>>,
    Query(params): Query<SearchParams>,
) -> ApiResult<SearchResponse> {
    let query = params.q.trim();
    let (scope, scoped_query_raw) = parse_scope(query);
    let scoped_query = scoped_query_raw.trim();
    let normalized_query = normalized_query_for_response(scoped_query);
    let mut results = SearchAccumulator::default();

    if scoped_query.is_empty() {
        return ok(SearchResponse {
            results: vec![],
            query: query.to_string(),
            normalized_query,
            ambiguous: false,
        });
    }

    // The named-scripts cache, read once: the name matches below, and the hash
    // branch's test of a declared retired Type ID reference (last round, C1).
    let cached_scripts = (scoped_query.len() >= 2)
        .then(|| {
            state
                .mem_cache
                .get::<Vec<CachedScriptEntry>>(CACHE_KEY_SCRIPTS_NAMED)
        })
        .flatten();

    // Batch all blocking store reads into spawn_blocking calls

    // 0) `.cell` name — a name hashes straight to its id, so this is one point
    //    lookup, never a scan or a cache read.
    if scope_allows(scope, &[SearchScope::Asset]) {
        if let Some(label) = dotcell_label_from_query(scoped_query) {
            let identity_id = ckbadger_store::types::derive_dotcell_id(&label);
            let store = state.store.clone();
            let entry = tokio::task::spawn_blocking(move || {
                store.get_identity(
                    ckbadger_store::types::IdentityStandard::DotCell,
                    &identity_id,
                )
            })
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(e.to_string()))?;
            if entry.is_some() {
                let id_hex = format!("0x{}", hex::encode(identity_id));
                results.push(SearchResult {
                    result_type: "identity".to_string(),
                    id: id_hex.clone(),
                    label: format!("{label}.cell"),
                    url: format!("/identities/dotcell/{id_hex}"),
                    match_kind: "exact".to_string(),
                });
            }
        }
    }

    // 1) Block number lookup
    if scope_allows(scope, &[SearchScope::Block]) {
        // Free text, so a value that is not a block number simply is not a
        // block hit — but it must be filtered here rather than handed to the
        // store, whose key encoder asserts non-negative and aborts the process.
        if let Some(block_num) = scoped_query
            .parse::<i64>()
            .ok()
            .filter(|n| is_valid_block_number(*n))
        {
            let store = state.store.clone();
            let block = tokio::task::spawn_blocking(move || store.get_block_header(block_num))
                .await
                .map_err(|e| ApiError::internal(e.to_string()))?
                .map_err(|e| ApiError::internal(e.to_string()))?;

            if block.is_some() {
                results.push(SearchResult {
                    result_type: "block".to_string(),
                    id: block_num.to_string(),
                    label: format!("Block #{}", block_num),
                    url: format!("/blocks/{}", block_num),
                    match_kind: "exact_number".to_string(),
                });
            }
        }
    }

    // 2) Hash-based lookups (batch all store reads for a 32-byte hash)
    if scope_allows(
        scope,
        &[
            SearchScope::Block,
            SearchScope::Transaction,
            SearchScope::Address,
            SearchScope::Script,
            SearchScope::Token,
            SearchScope::Spore,
            SearchScope::Cluster,
            SearchScope::Asset,
        ],
    ) {
        if let Some(hash_query) = normalize_hash32(scoped_query) {
            let hash_bytes =
                hex::decode(&hash_query[2..]).map_err(|e| ApiError::bad_request(e.to_string()))?;

            // Batch all hash-based store reads in one spawn_blocking
            let store = state.store.clone();
            let hash_c = hash_bytes.clone();
            let check_tx = scope_allows(scope, &[SearchScope::Transaction]);
            let check_block = scope_allows(scope, &[SearchScope::Block]);
            let check_addr = scope_allows(scope, &[SearchScope::Address]);
            let check_token = scope_allows(scope, &[SearchScope::Token, SearchScope::Asset]);
            let check_spore = scope_allows(
                scope,
                &[SearchScope::Spore, SearchScope::Cluster, SearchScope::Asset],
            );
            let mirror = state.pool_mirror.clone();
            #[allow(clippy::type_complexity)]
            let hash_results: (
                Option<(i64, i32)>,
                Option<i64>,
                Option<AddressPresence>,
                Option<ckbadger_store::TokenInfo>,
                Option<ckbadger_store::ObjectEntry>,
                Option<String>,
            ) = tokio::task::spawn_blocking(move || -> anyhow::Result<(
                Option<(i64, i32)>,
                Option<i64>,
                Option<AddressPresence>,
                Option<ckbadger_store::TokenInfo>,
                Option<ckbadger_store::ObjectEntry>,
                Option<String>,
            )> {
                let tx_loc = if check_tx {
                    store.get_tx_location(&hash_c)?
                } else {
                    None
                };
                let block_num = if check_block {
                    store.get_block_number_by_hash(&hash_c)?
                } else {
                    None
                };
                // The one presence rule, shared with the typed-address branch.
                let presence = if check_addr {
                    Some(address_presence(store.as_ref(), mirror.as_ref(), &hash_c)?)
                } else {
                    None
                };
                let token = if check_token {
                    crate::token_identity::get_token(&store, &hash_c)?
                } else {
                    None
                };
                let spore = if check_spore {
                    store.get_spore(&hash_c)?
                } else {
                    None
                };
                // A spore cell has no name of its own; the display name falls back to
                // the owning cluster's name (the single naming path the detail page uses).
                let spore_cluster_name = match spore.as_ref() {
                    Some(entry) if !entry.standard.is_cluster() && entry.name.is_none() => {
                        match entry.collection_id.as_deref() {
                            Some(cluster_id) => {
                                store.get_spore(cluster_id)?.and_then(|cluster| cluster.name)
                            }
                            None => None,
                        }
                    }
                    _ => None,
                };
                Ok((tx_loc, block_num, presence, token, spore, spore_cluster_name))
            })
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(e.to_string()))?;

            let (tx_loc, block_num_result, presence, token_info, spore_entry, spore_cluster_name) =
                hash_results;

            if scope_allows(scope, &[SearchScope::Transaction]) {
                if let Some((block_num, _)) = tx_loc {
                    results.push(SearchResult {
                        result_type: "transaction".to_string(),
                        id: hash_query.clone(),
                        label: format!("Transaction in Block #{}", block_num),
                        url: format!("/tx/{}", hash_query),
                        match_kind: "exact_hash".to_string(),
                    });
                } else if let Ok(Some(tx_lookup)) =
                    fetch_transaction_lookup(&state.ckb_rpc_url, &hash_query).await
                {
                    if tx_lookup.is_pending_like() {
                        results.push(SearchResult {
                            result_type: "transaction".to_string(),
                            id: hash_query.clone(),
                            label: tx_lookup.pending_label().to_string(),
                            url: format!("/tx/{}", hash_query),
                            match_kind: "exact_hash".to_string(),
                        });
                    }
                }
            }

            if scope_allows(scope, &[SearchScope::Block]) {
                if let Some(block_num) = block_num_result {
                    results.push(SearchResult {
                        result_type: "block".to_string(),
                        id: block_num.to_string(),
                        label: format!("Block #{}", block_num),
                        url: format!("/blocks/{}", hash_query),
                        match_kind: "exact_hash".to_string(),
                    });
                }
            }

            if scope_allows(scope, &[SearchScope::Address]) {
                // A bare 32-byte hash is ambiguous (block, tx, script, lock
                // hash), so unlike a typed address it only becomes a result
                // when some source actually knows it — and "knows it" is
                // `address_presence`, the predicate the address branch uses.
                let presence = presence.ok_or_else(|| {
                    ApiError::internal(
                        "address presence was not resolved for an address-scoped hash search",
                    )
                })?;
                if presence.is_known() {
                    results.push(SearchResult {
                        result_type: "address".to_string(),
                        id: hash_query.clone(),
                        label: presence.label(),
                        url: format!("/address/{}", hash_query),
                        match_kind: "exact_hash".to_string(),
                    });
                }
            }

            if scope_allows(scope, &[SearchScope::Script]) {
                match resolve_script_by_hash(&state.store, &hash_bytes)
                    .map_err(|e| ApiError::internal(e.to_string()))?
                {
                    CurrentScriptVersionResolution::Resolved(resolved) => {
                        let name = resolved
                            .version_info
                            .as_ref()
                            .and_then(|version| version.name.as_deref())
                            .filter(|name| is_known_script_name(Some(name)));
                        let label = name
                            .map(|name| format!("Script {}", name))
                            .unwrap_or_else(|| "Script".to_string());
                        results.push(SearchResult {
                            result_type: "script".to_string(),
                            id: hash_query.clone(),
                            label,
                            url: format!("/script/{}", hash_query),
                            match_kind: "exact_hash".to_string(),
                        });
                    }
                    CurrentScriptVersionResolution::Ambiguous(_) => {
                        results.push(SearchResult {
                            result_type: "script".to_string(),
                            id: hash_query.clone(),
                            label: "Script (ambiguous reference)".to_string(),
                            url: format!("/script/{}", hash_query),
                            match_kind: "exact_hash".to_string(),
                        });
                    }
                    CurrentScriptVersionResolution::NotFound => {
                        // No binary resolves it. It is a script result only as a retired Type
                        // ID reference the registry declares (registry 14, fix round P3),
                        // which the cached name entries mark: any other hash (a transaction's,
                        // a block's, a lock's) reads nothing more (last round, C1). For a
                        // declared one the one naming rule names it, from its declared block
                        // on, by its family, whose page the reference page opens (P1).
                        let cached = cached_scripts.as_ref().ok_or_else(|| {
                            ApiError::warmup_pending(
                                "named script cache unavailable; warmup in progress",
                            )
                        })?;
                        let declared = cached
                            .iter()
                            .any(|entry| entry.declared_reference.as_ref() == Some(&hash_query));
                        let named = if declared {
                            crate::utils::ScriptRegistry::load(&state.store)
                                .and_then(|registry| registry.name(&state.store, &hash_bytes, 1))
                                .map_err(|e| ApiError::internal(format!("{e:#}")))?
                                .filter(|named| named.family_id.is_some())
                        } else {
                            None
                        };
                        if let Some(named) = named {
                            results.push(SearchResult {
                                result_type: "script".to_string(),
                                id: hash_query.clone(),
                                label: format!("Script {}", named.name),
                                // the name is the pair's by `type`: its page, which goes to
                                // the family's (P1)
                                url: format!("/script/{}?hashType=type", hash_query),
                                match_kind: "exact_hash".to_string(),
                            });
                        }
                    }
                }
            }

            if scope_allows(scope, &[SearchScope::Token, SearchScope::Asset]) {
                if let Some(ti) = token_info {
                    let label_name = ti
                        .symbol
                        .as_deref()
                        .or(ti.name.as_deref())
                        .unwrap_or("Unknown token");
                    results.push(SearchResult {
                        result_type: "token".to_string(),
                        id: hash_query.clone(),
                        label: format!("Token {}", label_name),
                        url: format!("/tokens/{}", hash_query),
                        match_kind: "exact_hash".to_string(),
                    });
                }
            }

            if scope_allows(
                scope,
                &[SearchScope::Spore, SearchScope::Cluster, SearchScope::Asset],
            ) {
                if let Some(entry) = spore_entry {
                    if entry.standard.is_cluster() {
                        results.push(SearchResult {
                            result_type: "cluster".to_string(),
                            id: hash_query.clone(),
                            label: format!(
                                "Cluster {}",
                                entry.name.as_deref().unwrap_or("Unnamed cluster")
                            ),
                            url: format!("/clusters/{}", hash_query),
                            match_kind: "exact_hash".to_string(),
                        });
                    } else {
                        let label = match entry.name.as_deref() {
                            Some(name) => format!("Spore {}", name),
                            None => match spore_cluster_name.as_deref() {
                                Some(cluster_name) => {
                                    format!("{}#{}", cluster_name, short_hash(&hash_query))
                                }
                                None => format!("Spore {}", short_hash(&hash_query)),
                            },
                        };
                        results.push(SearchResult {
                            result_type: "spore".to_string(),
                            id: hash_query.clone(),
                            label,
                            url: format!("/objects/{}", hash_query),
                            match_kind: "exact_hash".to_string(),
                        });
                    }
                }
            }
        }
    }

    // 3) CKB address lookup.
    //
    // Every decodable address yields exactly one result. An address page
    // renders deterministically for any valid lock script, so "no matches
    // found" for a typed address was never true — it only meant the indexer
    // had not seen it yet, which is exactly the case a user searching a
    // brand-new address is in. The label says which of the three states it is.
    if scope_allows(scope, &[SearchScope::Address]) && is_ckb_address(scoped_query) {
        let script = parse_address_to_script(scoped_query)
            .map_err(|e| ApiError::bad_request(format!("invalid CKB address: {}", e)))?;
        // The canonical encoding for the serving network — the same
        // `script_to_address` path `GET /addresses/{addr}` answers with, so the
        // hit and the page agree on the address's identity (an uppercase input
        // canonicalizes to lowercase, a foreign HRP to this network's).
        let canonical = script_to_address(
            &script.code_hash,
            script.hash_type as i16,
            &script.args,
            &state.ckb_network,
        )
        .map_err(|e| ApiError::bad_request(format!("invalid CKB address: {}", e)))?;
        let lock_hash = address_to_lock_script_hash(scoped_query)
            .map_err(|e| ApiError::bad_request(format!("invalid CKB address: {}", e)))?;

        let store = state.store.clone();
        let mirror = state.pool_mirror.clone();
        let presence = tokio::task::spawn_blocking(move || {
            address_presence(store.as_ref(), mirror.as_ref(), &lock_hash)
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;

        results.push(SearchResult {
            result_type: "address".to_string(),
            id: canonical.clone(),
            label: presence.label(),
            url: format!("/address/{}", canonical),
            match_kind: "exact_address".to_string(),
        });
    }

    // 4) Cell outpoint lookup
    if scope_allows(scope, &[SearchScope::Cell]) {
        if let Some(outpoint) = parse_outpoint(scoped_query) {
            let store = state.store.clone();
            let ao_store = state.append_only_store.clone();
            let tx_hash = outpoint.tx_hash_bytes.clone();
            let out_idx = outpoint.output_index;
            let (live, consumed) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
                let live = store.get_cell(&tx_hash, out_idx, &ao_store)?;
                let consumed = if live.is_none() {
                    store.get_consumed_cell(&tx_hash, out_idx, &ao_store)?
                } else {
                    None
                };
                Ok((live, consumed))
            })
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(e.to_string()))?;

            match (live, consumed) {
                (Some(cell), _) => {
                    results.push(SearchResult {
                        result_type: "cell".to_string(),
                        id: outpoint.normalized.clone(),
                        label: format!("Cell (Live, {} CKB)", format_capacity(cell.capacity)?),
                        url: format!("/cell/{}", outpoint.normalized),
                        match_kind: "outpoint".to_string(),
                    });
                }
                (None, Some(cell)) => {
                    results.push(SearchResult {
                        result_type: "cell".to_string(),
                        id: outpoint.normalized.clone(),
                        label: format!("Cell (Dead, {} CKB)", format_capacity(cell.capacity)?),
                        url: format!("/cell/{}", outpoint.normalized),
                        match_kind: "outpoint".to_string(),
                    });
                }
                _ => {}
            }
        }
    }

    if scoped_query.len() >= 2 {
        let pattern = scoped_query.to_ascii_lowercase();
        let cached_tokens = state.load_token_cache();
        let cached_objects = state.load_object_cache();
        let spore_guard = state.spore_cache.load();

        if scope_allows(scope, &[SearchScope::Script]) {
            let cached = cached_scripts.as_ref().ok_or_else(|| {
                ApiError::warmup_pending("named script cache unavailable; warmup in progress")
            })?;
            let mut script_matches: Vec<(String, String)> = cached
                .iter()
                .filter_map(|entry| {
                    if !is_known_script_name(Some(&entry.name)) {
                        return None;
                    }
                    if !entry.name.to_ascii_lowercase().contains(&pattern) {
                        return None;
                    }
                    Some((entry.family_id.clone(), entry.name.clone()))
                })
                .collect();

            script_matches.sort_by(|a, b| a.1.cmp(&b.1));
            // one row a family, its id the family id (last round, Q1)
            for (family_id, name) in script_matches.into_iter().take(NAME_MATCH_LIMIT) {
                results.push(SearchResult {
                    result_type: "script".to_string(),
                    id: family_id,
                    label: format!("Script {}", name),
                    url: format!("/scripts/{}", name.replace(' ', "%20")),
                    match_kind: "name_contains".to_string(),
                });
            }
        }

        if scope_allows(scope, &[SearchScope::Token, SearchScope::Asset]) {
            let cached = cached_tokens.as_ref().ok_or_else(|| {
                state.asset_cache_unavailable("token asset cache unavailable; warmup in progress")
            })?;
            let mut token_matches: Vec<CachedTokenMatch> = cached
                .iter()
                .filter_map(|entry| {
                    let (name_match, symbol_match) =
                        cached_token_name_symbol_match(entry, &pattern)?;
                    Some((
                        entry.id.clone(),
                        entry.name.clone(),
                        entry.symbol.clone(),
                        name_match,
                        symbol_match,
                        entry.holders_count,
                    ))
                })
                .collect();

            token_matches.sort_by_key(|item| std::cmp::Reverse(item.5));
            for (type_hash_hex, name, symbol, name_match, symbol_match, _) in
                token_matches.into_iter().take(NAME_MATCH_LIMIT)
            {
                let display = symbol
                    .as_deref()
                    .or(name.as_deref())
                    .unwrap_or("Unknown token");
                results.push(SearchResult {
                    result_type: "token".to_string(),
                    id: type_hash_hex.clone(),
                    label: format!("Token {}", display),
                    url: format!("/tokens/{}", type_hash_hex),
                    match_kind: if name_match {
                        "name_contains".to_string()
                    } else if symbol_match {
                        "symbol_contains".to_string()
                    } else {
                        "name_contains".to_string()
                    },
                });
            }
        }

        if scope_allows(scope, &[SearchScope::Cluster, SearchScope::Asset]) {
            let cached = cached_objects.as_ref().ok_or_else(|| {
                state.asset_cache_unavailable("object cache unavailable; warmup in progress")
            })?;
            let mut cluster_matches: Vec<(String, String, i64)> = cached
                .iter()
                .filter_map(|entry| cached_cluster_match(entry, &pattern))
                .collect();

            cluster_matches.sort_by_key(|item| std::cmp::Reverse(item.2));
            for (cluster_hex, name, _) in cluster_matches.into_iter().take(NAME_MATCH_LIMIT) {
                results.push(SearchResult {
                    result_type: "cluster".to_string(),
                    id: cluster_hex.clone(),
                    label: format!("Cluster {}", name),
                    url: format!("/clusters/{}", cluster_hex),
                    match_kind: "name_contains".to_string(),
                });
            }
        }

        if scope_allows(scope, &[SearchScope::Asset]) {
            let cached = cached_objects.as_ref().ok_or_else(|| {
                state.asset_cache_unavailable("object cache unavailable; warmup in progress")
            })?;
            let mut object_collection_matches: Vec<(String, String, String, i64)> = cached
                .iter()
                .filter_map(|entry| cached_object_collection_match(entry, &pattern))
                .collect();

            object_collection_matches.sort_by_key(|item| std::cmp::Reverse(item.3));
            for (collection_hex, name, href, _) in
                object_collection_matches.into_iter().take(NAME_MATCH_LIMIT)
            {
                results.push(SearchResult {
                    result_type: "object".to_string(),
                    id: collection_hex,
                    label: format!("Object Collection {}", name),
                    url: href,
                    match_kind: "name_contains".to_string(),
                });
            }
        }

        if scope_allows(scope, &[SearchScope::Spore]) {
            let cached_spores = spore_guard.as_ref().as_ref().ok_or_else(|| {
                ApiError::warmup_pending("spore cache unavailable; warmup in progress")
            })?;
            let mut spore_matches: Vec<_> = cached_spores
                .name_index
                .iter()
                .take(SPORE_NAME_SCAN_LIMIT)
                .filter_map(|(idx, lowercase_name)| {
                    if !lowercase_name.contains(&pattern) {
                        return None;
                    }
                    let (spore_id, entry) = &cached_spores.all[*idx];
                    let name = entry.name.clone()?;
                    Some((spore_id.clone(), name, entry.created_at_block))
                })
                .collect();

            spore_matches.sort_by_key(|item| std::cmp::Reverse(item.2));
            for (spore_id, name, _) in spore_matches.into_iter().take(NAME_MATCH_LIMIT) {
                let spore_hex = format!("0x{}", hex::encode(spore_id));
                results.push(SearchResult {
                    result_type: "spore".to_string(),
                    id: spore_hex.clone(),
                    label: format!("Spore {}", name),
                    url: format!("/objects/{}", spore_hex),
                    match_kind: "name_contains".to_string(),
                });
            }
        }
    }

    let ambiguous = results.results.len() > 1;
    ok(SearchResponse {
        results: results.results,
        query: query.to_string(),
        normalized_query,
        ambiguous,
    })
}

fn format_capacity(capacity: i64) -> Result<String, ApiRouteError> {
    if capacity < 0 {
        return Err(ApiError::internal(format!(
            "negative cell capacity {capacity}"
        )));
    }
    let (unit, divisor) = if capacity >= 100_000_000_000_000 {
        ("M", 100_000_000_000_000_i128)
    } else if capacity >= 100_000_000_000 {
        ("K", 100_000_000_000_i128)
    } else {
        ("", 100_000_000_i128)
    };
    let hundredths = (i128::from(capacity) * 100 + divisor / 2) / divisor;
    Ok(format!(
        "{}.{:02}{unit}",
        hundredths / 100,
        hundredths % 100
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_scope_prefixed() {
        let (scope, query) = parse_scope("tx:0xabc");
        assert_eq!(scope, SearchScope::Transaction);
        assert_eq!(query, "0xabc");
    }

    #[test]
    fn test_normalize_hash32_without_prefix() {
        let hash = "A".repeat(64);
        assert_eq!(
            normalize_hash32(&hash),
            Some(format!("0x{}", "a".repeat(64)))
        );
    }

    #[test]
    fn test_parse_outpoint_colon_hex_index() {
        let hash = format!("0x{}", "b".repeat(64));
        let parsed = parse_outpoint(&format!("{}:0x2", hash)).expect("valid outpoint");
        assert_eq!(parsed.output_index, 2);
        assert_eq!(parsed.normalized, format!("{}-2", hash));
    }

    #[test]
    fn test_normalized_query_prefers_outpoint_shape() {
        let hash = format!("0x{}", "c".repeat(64));
        assert_eq!(
            normalized_query_for_response(&format!("{}#3", hash)),
            format!("{}-3", hash)
        );
    }

    #[test]
    fn test_format_capacity_small() {
        assert_eq!(format_capacity(10_000_000_000).unwrap(), "100.00");
        assert_eq!(format_capacity(100_000_000_000).unwrap(), "1.00K");
        assert_eq!(format_capacity(i64::MAX).unwrap(), "92233.72M");
        assert!(format_capacity(-1).is_err());
    }

    #[test]
    fn test_search_response_serialization() {
        let resp = SearchResponse {
            results: vec![SearchResult {
                result_type: "block".to_string(),
                id: "100".to_string(),
                label: "Block #100".to_string(),
                url: "/blocks/100".to_string(),
                match_kind: "exact_number".to_string(),
            }],
            query: "100".to_string(),
            normalized_query: "100".to_string(),
            ambiguous: false,
        };

        let json = serde_json::to_value(&resp).expect("serialize search response");
        assert_eq!(json["query"], "100");
        assert_eq!(json["normalizedQuery"], "100");
        assert_eq!(json["ambiguous"], false);
        assert_eq!(json["results"][0]["resultType"], "block");
        assert_eq!(json["results"][0]["matchKind"], "exact_number");
    }

    #[test]
    fn test_cached_token_name_symbol_match() {
        let entry = CachedAssetEntry {
            id: "0x01".to_string(),
            asset_type: "token".to_string(),
            standard: "xudt".to_string(),
            name: Some("Nervos Token".to_string()),
            symbol: Some("NERV".to_string()),
            icon_url: None,
            holders_count: 1,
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
        };
        let matched = cached_token_name_symbol_match(&entry, "nerv").unwrap();
        assert_eq!(matched, (true, true));
        assert!(cached_token_name_symbol_match(&entry, "zzz").is_none());
    }

    #[test]
    fn test_cached_cluster_and_object_collection_match() {
        let cluster_entry = CachedAssetEntry {
            id: "0xcluster".to_string(),
            asset_type: "object".to_string(),
            standard: "spore".to_string(),
            name: Some("Genesis Cluster".to_string()),
            symbol: None,
            icon_url: None,
            holders_count: 3,
            transfers_count: 9,
            live_count: None,
            activities_count: None,
            transfers_24h: 0,
            decimals: None,
            total_supply: None,
            maximum_supply: None,
            content_type: None,
            content_size: None,
            cluster_id: Some("0xcluster".to_string()),
            cluster_name: Some("Genesis Cluster".to_string()),
            owned_capacity: None,
            owned_knowledge: None,
            composition_tier: None,
            onchain_ratio: None,
            onchain_count: None,
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            description: None,
        };
        let object_entry = CachedAssetEntry {
            id: "0xnft".to_string(),
            asset_type: "identity".to_string(),
            standard: "dotbit".to_string(),
            name: Some("Dotbit Collection".to_string()),
            symbol: None,
            icon_url: None,
            holders_count: 11,
            transfers_count: 12,
            live_count: None,
            activities_count: None,
            transfers_24h: 0,
            decimals: None,
            total_supply: None,
            maximum_supply: None,
            content_type: None,
            content_size: None,
            cluster_id: Some("0xnft".to_string()),
            cluster_name: Some("Dotbit Collection".to_string()),
            owned_capacity: None,
            owned_knowledge: None,
            composition_tier: None,
            onchain_ratio: None,
            onchain_count: None,
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            description: None,
        };

        let cluster = cached_cluster_match(&cluster_entry, "genesis").unwrap();
        assert_eq!(cluster.0, "0xcluster");
        assert_eq!(cluster.2, 9);
        assert!(cached_cluster_match(&object_entry, "dotbit").is_none());

        let object_result = cached_object_collection_match(&object_entry, "dotbit").unwrap();
        assert_eq!(object_result.0, "0xnft");
        assert_eq!(object_result.3, 11);
        assert!(cached_object_collection_match(&cluster_entry, "genesis").is_none());
    }

    /// A search hit's URL must be the page that can actually address the
    /// resource. mNFT class IDs are 24 bytes and `/objects/{id}` serves 32-byte
    /// Spore object IDs, so emitting `/objects/{class_id}` pointed the user at
    /// an endpoint that rejects the identifier outright.
    #[test]
    fn test_object_collection_href_targets_the_page_that_owns_the_id() {
        let class_id = format!("0x{}", "ab".repeat(24));
        assert_eq!(
            object_collection_href("m-nft", &class_id),
            format!("/classes/{class_id}")
        );
        assert_eq!(
            object_collection_href("dotbit", "0xanything"),
            "/identities/dotbit"
        );
        assert_eq!(
            object_collection_href("did_ckb", "0xanything"),
            "/identities/did:ckb"
        );
        assert_eq!(
            object_collection_href("bit_cell", "0xfeed"),
            "/identities/bit-cell"
        );
        assert_eq!(
            object_collection_href("dotcell", "0xfeed"),
            "/identities/dotcell"
        );
        // Anything else keeps the object route (32-byte collections).
        let spore_collection = format!("0x{}", "cd".repeat(32));
        assert_eq!(
            object_collection_href("unknown", &spore_collection),
            format!("/objects/{spore_collection}")
        );
    }

    #[test]
    fn test_mnft_class_search_hit_links_to_the_class_page() {
        let class_id = format!("0x{}", "11".repeat(24));
        let entry = CachedAssetEntry {
            id: class_id.clone(),
            asset_type: "object".to_string(),
            standard: "m-nft".to_string(),
            name: Some("Some Class".to_string()),
            symbol: None,
            icon_url: None,
            holders_count: 5,
            transfers_count: 6,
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
        };
        let (id, _name, href, _) = cached_object_collection_match(&entry, "some").unwrap();
        assert_eq!(id, class_id);
        assert_eq!(
            href,
            format!("/classes/{class_id}"),
            "a 24-byte mNFT class ID must not be linked into the 32-byte /objects namespace"
        );
    }
}
