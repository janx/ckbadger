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
    /// What the result is called. No number is written into it: a number is a
    /// field of its own (`block_number`, `fact`), which the reader's formats
    /// write (`#21,000,000`, `3,441,770 transactions`). None for a Spore, which
    /// the page names from `spore` by its one writer of a Spore's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// A Spore's names as its content and its collection state them (lane D6's
    /// fix round, READ-D6 D2): the route builds no label for it (it wrote
    /// "Nervape#0x041e...1e37", a "#" before an id).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spore: Option<SearchSporeNames>,
    /// The block the label names last, as `Block #…` and `Transaction in
    /// Block #…` read: a block's own number, a committed transaction's block.
    pub block_number: Option<i64>,
    pub url: String,
    pub match_kind: String,
    /// The one fact the row carries, as a number: for a name match the fact
    /// that tells it from a row of the same name, for an address the
    /// transactions its page counts (or the pool's pending ones), for a cell
    /// its capacity. The order of name matches: tokens, clusters and
    /// collections by this fact (holders); script families by name, the
    /// families of one name by this fact (live cells); spores, which carry
    /// none, by their block, the newest first. Read from what the route
    /// already holds (a cache, the row it looked up), never by a scan of its
    /// own; a kind with nothing at hand has none.
    pub fact: Option<SearchFact>,
}

/// What names a Spore result: its collection's name (its cluster's, none for a
/// cluster with none or a Spore in no cluster) and the number its content
/// states, read by the object route's own function (`asset_genetics::spore_number`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchSporeNames {
    pub collection_name: Option<String>,
    pub number: Option<String>,
}

impl SearchResult {
    /// A Spore found by its id: its names, no label.
    fn spore(id: String, names: SearchSporeNames, match_kind: &str) -> Self {
        Self {
            result_type: "spore".to_string(),
            url: format!("/objects/{id}"),
            id,
            label: None,
            spore: Some(names),
            block_number: None,
            match_kind: match_kind.to_string(),
            fact: None,
        }
    }

    fn new(
        result_type: &str,
        id: impl Into<String>,
        label: impl Into<String>,
        url: impl Into<String>,
        match_kind: &str,
    ) -> Self {
        Self {
            result_type: result_type.to_string(),
            id: id.into(),
            label: Some(label.into()),
            spore: None,
            block_number: None,
            url: url.into(),
            match_kind: match_kind.to_string(),
            fact: None,
        }
    }

    fn in_block(mut self, block_number: i64) -> Self {
        self.block_number = Some(block_number);
        self
    }

    fn with_fact(mut self, fact: SearchFact) -> Self {
        self.fact = Some(fact);
        self
    }
}

/// A row's one fact (`SearchResult::fact`): a count and what it counts, or a
/// cell's capacity in shannons (a decimal string, as every amount the API
/// writes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SearchFact {
    /// A token's holders, or a collection's (the cached asset lists' `holdersCount`).
    Holders { count: i64 },
    /// A script family's live cells (the scripts list's `liveCellsCount`).
    LiveCells { count: i64 },
    /// An address's transactions on chain (the figure its page shows).
    Transactions { count: i64 },
    /// The node's pool's transactions of an address the chain has not seen.
    PendingTransactions { count: usize },
    /// A cell's capacity.
    Capacity { shannons: String },
}

/// An address's row, from its one presence rule: what the chain has (its
/// transactions, the page's figure) or else what the node's pool has. Never a
/// count of the cells it ever owned, which no page states (the label once
/// read `Address (3441770 cells)` for an address whose page counts 1,827 live
/// cells and 3,441,770 transactions). An address neither knows has no number
/// to state: its label says so, and it carries no fact (`0 transactions`
/// read like a count that failed).
fn address_result(
    presence: AddressPresence,
    id: String,
    url: String,
    match_kind: &str,
) -> SearchResult {
    let fact = match presence {
        AddressPresence::OnChain { txs } => SearchFact::Transactions { count: txs },
        AddressPresence::PoolOnly { pending } => SearchFact::PendingTransactions { count: pending },
        AddressPresence::None => {
            return SearchResult::new(
                "address",
                id,
                "Address (no on-chain activity)",
                url,
                match_kind,
            );
        }
    };
    SearchResult::new("address", id, "Address", url, match_kind).with_fact(fact)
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

/// A cluster whose name holds `pattern`: its id, its name and its holders (the
/// row's fact, which orders the matches).
fn cached_cluster_match(entry: &CachedAssetEntry, pattern: &str) -> Option<(String, String, i64)> {
    if entry.standard != "spore" {
        return None;
    }
    let name = entry.name.clone()?;
    if !name.to_ascii_lowercase().contains(pattern) {
        return None;
    }
    let cluster_id = entry.cluster_id.clone().unwrap_or_else(|| entry.id.clone());
    Some((cluster_id, name, entry.holders_count))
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

/// The `.bit` name a query is, if it is one: the account's name as the
/// protocol hashes it, `.bit` included, its bytes as typed (the parser folds
/// no case, so `Alice.bit` is another name than `alice.bit`). A query without
/// the suffix is not a `.bit` name (`21523` is a block number); a sub-account
/// (`sub.alice.bit`) is a name of its own, which no AccountCell the index reads
/// holds.
fn dotbit_name_from_query(query: &str) -> Option<&str> {
    let name = query.trim();
    let account = name.strip_suffix(".bit")?;
    (!account.is_empty()).then_some(name)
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
                results.push(SearchResult::new(
                    "identity",
                    id_hex.clone(),
                    format!("{label}.cell"),
                    format!("/identities/dotcell/{id_hex}"),
                    "exact",
                ));
            }
        }
    }

    // 0b) `.bit` name — the name hashes to its account id by the parser's own
    //     function, and the account's identity row is keyed by that id: one
    //     point lookup, the read the identity page answers by (an account that
    //     is no longer live, as `21523.bit` on mainnet, has its page too).
    if scope_allows(scope, &[SearchScope::Asset]) {
        if let Some(name) = dotbit_name_from_query(scoped_query) {
            let account_id = ckbadger_indexer::parser::dotbit::dotbit_account_id(name);
            let store = state.store.clone();
            let entry = tokio::task::spawn_blocking(move || {
                store.get_identity(ckbadger_store::types::IdentityStandard::DotBit, &account_id)
            })
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(e.to_string()))?;
            if entry.is_some() {
                let id_hex = format!("0x{}", hex::encode(account_id));
                results.push(SearchResult::new(
                    "identity",
                    id_hex.clone(),
                    name,
                    format!("/identities/dotbit/{id_hex}"),
                    "exact",
                ));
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
                results.push(
                    SearchResult::new(
                        "block",
                        block_num.to_string(),
                        "Block",
                        format!("/blocks/{}", block_num),
                        "exact_number",
                    )
                    .in_block(block_num),
                );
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
            let spore_state = state.clone();
            #[allow(clippy::type_complexity)]
            let hash_results: (
                Option<(i64, i32)>,
                Option<i64>,
                Option<AddressPresence>,
                Option<ckbadger_store::TokenInfo>,
                Option<ckbadger_store::ObjectEntry>,
                Option<String>,
                Option<String>,
            ) = tokio::task::spawn_blocking(move || -> anyhow::Result<(
                Option<(i64, i32)>,
                Option<i64>,
                Option<AddressPresence>,
                Option<ckbadger_store::TokenInfo>,
                Option<ckbadger_store::ObjectEntry>,
                Option<String>,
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
                // A spore cell has no name of its own (every writer stores none): what
                // names it is its cluster's name and the number its content states, the
                // object page's own reads (one content read, for a DOB only)
                let (spore_cluster_name, spore_number) = match spore.as_ref() {
                    Some(entry) if !entry.standard.is_cluster() => (
                        match entry.collection_id.as_deref() {
                            Some(cluster_id) => {
                                store.get_spore(cluster_id)?.and_then(|cluster| cluster.name)
                            }
                            None => None,
                        },
                        super::asset_genetics::spore_number(&spore_state, &hash_c, entry)?,
                    ),
                    _ => (None, None),
                };
                Ok((
                    tx_loc,
                    block_num,
                    presence,
                    token,
                    spore,
                    spore_cluster_name,
                    spore_number,
                ))
            })
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(e.to_string()))?;

            let (
                tx_loc,
                block_num_result,
                presence,
                token_info,
                spore_entry,
                spore_cluster_name,
                spore_number,
            ) = hash_results;

            if scope_allows(scope, &[SearchScope::Transaction]) {
                if let Some((block_num, _)) = tx_loc {
                    results.push(
                        SearchResult::new(
                            "transaction",
                            hash_query.clone(),
                            "Transaction in Block",
                            format!("/tx/{}", hash_query),
                            "exact_hash",
                        )
                        .in_block(block_num),
                    );
                } else if let Ok(Some(tx_lookup)) =
                    fetch_transaction_lookup(&state.ckb_rpc_url, &hash_query).await
                {
                    if tx_lookup.is_pending_like() {
                        results.push(SearchResult::new(
                            "transaction",
                            hash_query.clone(),
                            tx_lookup.pending_label(),
                            format!("/tx/{}", hash_query),
                            "exact_hash",
                        ));
                    }
                }
            }

            if scope_allows(scope, &[SearchScope::Block]) {
                if let Some(block_num) = block_num_result {
                    results.push(
                        SearchResult::new(
                            "block",
                            block_num.to_string(),
                            "Block",
                            format!("/blocks/{}", hash_query),
                            "exact_hash",
                        )
                        .in_block(block_num),
                    );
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
                    results.push(address_result(
                        presence,
                        hash_query.clone(),
                        format!("/address/{}", hash_query),
                        "exact_hash",
                    ));
                }
            }

            if scope_allows(scope, &[SearchScope::Script]) {
                match resolve_script_by_hash(&state.store, &hash_bytes)
                    .map_err(|e| ApiError::internal(e.to_string()))?
                {
                    CurrentScriptVersionResolution::Resolved(resolved) => {
                        // The version's words are its family's (lane I6B,
                        // `utils::version_words`): one family row read.
                        let words = match resolved.version_info.as_ref() {
                            Some(version) => {
                                let family = match version.family_id.as_deref() {
                                    Some(family_id) => state
                                        .store
                                        .get_script_family(family_id)
                                        .map_err(|e| ApiError::internal(format!("{e:#}")))?,
                                    None => None,
                                };
                                crate::utils::version_words(
                                    &resolved.version_hash,
                                    version,
                                    family.as_ref(),
                                )
                                .map_err(|e| ApiError::internal(format!("{e:#}")))?
                            }
                            None => None,
                        };
                        let name = words
                            .as_ref()
                            .map(|words| words.name.as_str())
                            .filter(|name| is_known_script_name(Some(name)));
                        let label = name
                            .map(|name| format!("Script {}", name))
                            .unwrap_or_else(|| "Script".to_string());
                        results.push(SearchResult::new(
                            "script",
                            hash_query.clone(),
                            label,
                            format!("/script/{}", hash_query),
                            "exact_hash",
                        ));
                    }
                    CurrentScriptVersionResolution::Ambiguous(_) => {
                        results.push(SearchResult::new(
                            "script",
                            hash_query.clone(),
                            "Script (ambiguous reference)",
                            format!("/script/{}", hash_query),
                            "exact_hash",
                        ));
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
                            results.push(SearchResult::new(
                                "script",
                                hash_query.clone(),
                                format!("Script {}", named.name),
                                // the name is the pair's by `type`: its page, which goes to
                                // the family's (P1)
                                format!("/script/{}?hashType=type", hash_query),
                                "exact_hash",
                            ));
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
                    results.push(SearchResult::new(
                        "token",
                        hash_query.clone(),
                        format!("Token {}", label_name),
                        format!("/tokens/{}", hash_query),
                        "exact_hash",
                    ));
                }
            }

            if scope_allows(
                scope,
                &[SearchScope::Spore, SearchScope::Cluster, SearchScope::Asset],
            ) {
                if let Some(entry) = spore_entry {
                    if entry.standard.is_cluster() {
                        results.push(SearchResult::new(
                            "cluster",
                            hash_query.clone(),
                            format!(
                                "Cluster {}",
                                entry.name.as_deref().unwrap_or("Unnamed cluster")
                            ),
                            format!("/clusters/{}", hash_query),
                            "exact_hash",
                        ));
                    } else {
                        results.push(SearchResult::spore(
                            hash_query.clone(),
                            SearchSporeNames {
                                collection_name: spore_cluster_name,
                                number: spore_number,
                            },
                            "exact_hash",
                        ));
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

        results.push(address_result(
            presence,
            canonical.clone(),
            format!("/address/{}", canonical),
            "exact_address",
        ));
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

            let found = match (live, consumed) {
                (Some(cell), _) => Some(("Live cell", cell.capacity)),
                (None, Some(cell)) => Some(("Dead cell", cell.capacity)),
                _ => None,
            };
            if let Some((label, capacity)) = found {
                results.push(
                    SearchResult::new(
                        "cell",
                        outpoint.normalized.clone(),
                        label,
                        format!("/cell/{}", outpoint.normalized),
                        "outpoint",
                    )
                    .with_fact(capacity_fact(capacity, &outpoint.normalized)?),
                );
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
            let mut script_matches: Vec<&CachedScriptEntry> = cached
                .iter()
                .filter(|entry| {
                    is_known_script_name(Some(&entry.name))
                        && entry.name.to_ascii_lowercase().contains(&pattern)
                })
                .collect();

            // by name, as before; the families of one name (two `RGB++` rows) the most used
            // first, told apart by their live cells
            script_matches.sort_by(|a, b| {
                a.name
                    .cmp(&b.name)
                    .then_with(|| b.live_cells_count.cmp(&a.live_cells_count))
                    .then_with(|| a.family_id.cmp(&b.family_id))
            });
            // one row a family, its id the family id (last round, Q1)
            for entry in script_matches.into_iter().take(NAME_MATCH_LIMIT) {
                results.push(
                    SearchResult::new(
                        "script",
                        entry.family_id.clone(),
                        format!("Script {}", entry.name),
                        format!("/scripts/{}", entry.name.replace(' ', "%20")),
                        "name_contains",
                    )
                    .with_fact(SearchFact::LiveCells {
                        count: entry.live_cells_count,
                    }),
                );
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
            for (type_hash_hex, name, symbol, name_match, symbol_match, holders) in
                token_matches.into_iter().take(NAME_MATCH_LIMIT)
            {
                let display = symbol
                    .as_deref()
                    .or(name.as_deref())
                    .unwrap_or("Unknown token");
                let match_kind = if name_match {
                    "name_contains"
                } else if symbol_match {
                    "symbol_contains"
                } else {
                    "name_contains"
                };
                results.push(
                    SearchResult::new(
                        "token",
                        type_hash_hex.clone(),
                        format!("Token {}", display),
                        format!("/tokens/{}", type_hash_hex),
                        match_kind,
                    )
                    .with_fact(SearchFact::Holders { count: holders }),
                );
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
            for (cluster_hex, name, holders) in cluster_matches.into_iter().take(NAME_MATCH_LIMIT) {
                results.push(
                    SearchResult::new(
                        "cluster",
                        cluster_hex.clone(),
                        format!("Cluster {}", name),
                        format!("/clusters/{}", cluster_hex),
                        "name_contains",
                    )
                    .with_fact(SearchFact::Holders { count: holders }),
                );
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
            for (collection_hex, name, href, holders) in
                object_collection_matches.into_iter().take(NAME_MATCH_LIMIT)
            {
                results.push(
                    SearchResult::new(
                        "object",
                        collection_hex,
                        format!("Object Collection {}", name),
                        href,
                        "name_contains",
                    )
                    .with_fact(SearchFact::Holders { count: holders }),
                );
            }
        }

        let mut spore_matches: Vec<(Vec<u8>, ckbadger_store::ObjectEntry)> = Vec::new();
        if scope_allows(scope, &[SearchScope::Spore]) {
            let cached_spores = spore_guard.as_ref().as_ref().ok_or_else(|| {
                ApiError::warmup_pending("spore cache unavailable; warmup in progress")
            })?;
            // A Spore row whose stored name holds the pattern (no writer stores one
            // today: every Spore row's name is None, so this finds nothing). Each
            // match is named as the exact-hash hit is, by what its content and its
            // collection state, never by a label built here (lane D6's fix round,
            // READ-D6 D2): at most NAME_MATCH_LIMIT matches, one cluster read and,
            // for a DOB, one content read each.
            spore_matches = cached_spores
                .name_index
                .iter()
                .take(SPORE_NAME_SCAN_LIMIT)
                .filter_map(|(idx, lowercase_name)| {
                    if !lowercase_name.contains(&pattern) {
                        return None;
                    }
                    let (spore_id, entry) = &cached_spores.all[*idx];
                    Some((spore_id.clone(), entry.clone()))
                })
                .collect();
            spore_matches.sort_by_key(|(_, entry)| std::cmp::Reverse(entry.created_at_block));
            spore_matches.truncate(NAME_MATCH_LIMIT);
        }
        // the cache's guard is not held across the reads below
        drop(spore_guard);
        if !spore_matches.is_empty() {
            let spore_state = state.clone();
            let named = tokio::task::spawn_blocking(
                move || -> anyhow::Result<Vec<(String, SearchSporeNames)>> {
                    spore_matches
                        .into_iter()
                        .map(|(spore_id, entry)| {
                            let collection_name = match entry.collection_id.as_deref() {
                                Some(cluster_id) => spore_state
                                    .store
                                    .get_spore(cluster_id)?
                                    .and_then(|cluster| cluster.name),
                                None => None,
                            };
                            let number = super::asset_genetics::spore_number(
                                &spore_state,
                                &spore_id,
                                &entry,
                            )?;
                            Ok((
                                format!("0x{}", hex::encode(&spore_id)),
                                SearchSporeNames {
                                    collection_name,
                                    number,
                                },
                            ))
                        })
                        .collect()
                },
            )
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(format!("{e:#}")))?;
            for (spore_hex, names) in named {
                results.push(SearchResult::spore(spore_hex, names, "name_contains"));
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

/// A cell's capacity as its row's fact, in shannons: the reader's amount form
/// writes it. A negative capacity is a broken row, named by its out point.
fn capacity_fact(capacity: i64, outpoint: &str) -> Result<SearchFact, ApiRouteError> {
    if capacity < 0 {
        return Err(ApiError::internal(format!(
            "negative cell capacity {capacity} at {outpoint}"
        )));
    }
    Ok(SearchFact::Capacity {
        shannons: capacity.to_string(),
    })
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

    /// A cell's capacity is its row's fact in shannons, whole; the reader's amount form
    /// writes it. A negative one fails, naming the out point.
    #[test]
    fn test_capacity_fact_is_the_shannons_and_refuses_a_negative_capacity() {
        assert_eq!(
            capacity_fact(10_000_000_000, "0xab-1").unwrap(),
            SearchFact::Capacity {
                shannons: "10000000000".to_string()
            }
        );
        assert_eq!(
            capacity_fact(i64::MAX, "0xab-1").unwrap(),
            SearchFact::Capacity {
                shannons: i64::MAX.to_string()
            }
        );
        let error = capacity_fact(-1, "0xab-1").unwrap_err();
        assert!(format!("{error:?}").contains("0xab-1"), "{error:?}");
    }

    /// An address's row says what its page counts, from its one presence rule: the
    /// transactions the chain has, else the pool's pending ones; never the cells it ever
    /// owned.
    #[test]
    fn test_address_result_states_transactions_or_pending_ones() {
        let row = |presence| {
            address_result(
                presence,
                "ckb1x".to_string(),
                "/address/ckb1x".to_string(),
                "exact_address",
            )
        };
        let on_chain = row(AddressPresence::OnChain { txs: 5 });
        assert_eq!(on_chain.label.as_deref(), Some("Address"));
        assert_eq!(on_chain.fact, Some(SearchFact::Transactions { count: 5 }));
        let pool_only = row(AddressPresence::PoolOnly { pending: 1 });
        assert_eq!(pool_only.label.as_deref(), Some("Address"));
        assert_eq!(
            pool_only.fact,
            Some(SearchFact::PendingTransactions { count: 1 })
        );
        // nothing knows it: no number to state, and the label says why
        let unseen = row(AddressPresence::None);
        assert_eq!(
            unseen.label.as_deref(),
            Some("Address (no on-chain activity)")
        );
        assert_eq!(unseen.fact, None);
    }

    #[test]
    fn test_dotbit_name_from_query_takes_a_name_with_its_suffix_as_typed() {
        assert_eq!(dotbit_name_from_query(" 21523.bit "), Some("21523.bit"));
        assert_eq!(dotbit_name_from_query("Alice.bit"), Some("Alice.bit"));
        assert_eq!(
            dotbit_name_from_query("sub.alice.bit"),
            Some("sub.alice.bit")
        );
        assert_eq!(dotbit_name_from_query("21523"), None);
        assert_eq!(dotbit_name_from_query(".bit"), None);
        assert_eq!(dotbit_name_from_query("alice.BIT"), None);
    }

    #[test]
    fn test_search_response_serialization() {
        let resp = SearchResponse {
            results: vec![
                SearchResult::new("block", "100", "Block", "/blocks/100", "exact_number")
                    .in_block(100),
                SearchResult::new(
                    "token",
                    "0x01",
                    "Token RGB++",
                    "/tokens/0x01",
                    "name_contains",
                )
                .with_fact(SearchFact::Holders { count: 7 }),
                SearchResult::new(
                    "script",
                    "rgbpp",
                    "Script RGB++",
                    "/scripts/RGB++",
                    "name_contains",
                )
                .with_fact(SearchFact::LiveCells { count: 3 }),
                SearchResult::new(
                    "address",
                    "ckb1x",
                    "Address",
                    "/address/ckb1x",
                    "exact_address",
                )
                .with_fact(SearchFact::PendingTransactions { count: 1 }),
                SearchResult::new("cell", "0xab-1", "Live cell", "/cell/0xab-1", "outpoint")
                    .with_fact(SearchFact::Capacity {
                        shannons: "10000000000".to_string(),
                    }),
            ],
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
        assert_eq!(json["results"][0]["label"], "Block");
        assert_eq!(json["results"][0]["blockNumber"], 100);
        assert!(json["results"][0]["fact"].is_null());
        assert!(json["results"][1]["blockNumber"].is_null());
        let facts: Vec<_> = json["results"]
            .as_array()
            .unwrap()
            .iter()
            .skip(1)
            .map(|row| row["fact"].clone())
            .collect();
        assert_eq!(
            facts,
            vec![
                serde_json::json!({ "kind": "holders", "count": 7 }),
                serde_json::json!({ "kind": "liveCells", "count": 3 }),
                serde_json::json!({ "kind": "pendingTransactions", "count": 1 }),
                serde_json::json!({ "kind": "capacity", "shannons": "10000000000" }),
            ]
        );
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
        // its holders, the row's fact, not its items (transfers_count 9)
        assert_eq!(cluster.2, 3);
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
