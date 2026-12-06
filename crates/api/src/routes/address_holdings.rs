//! Current physical lock ownership. Protocol-named `.cell` rights are served
//! separately by dotcell-names and never contribute capacity here.
use anyhow::{anyhow, ensure, Context, Result};
use axum::{
    extract::{Path, Query, State},
    routing::get,
    Router,
};
use ckbadger_indexer::parser::{
    registry::{ProtocolScript, PROTOCOL_REGISTRY},
    udt::UdtParser,
};
use ckbadger_store::{
    keys,
    types::{
        derive_dotcell_id, CompositionTier, DaoDepositCacheEntry, IdentityEntry, IdentityExtra,
        IdentityStandard, ObjectEntry, ObjectExtra, ObjectStandard,
    },
    CkbadgerStore, PositionedCellInfo,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use super::asset_history::several_live_cells_an_id;
use super::assets::NftLifecycleStandard;
use super::{dao, transaction_cells, transaction_structure};
use crate::{
    response::{
        default_limit, ok, ApiError, ApiResult, ApiRouteError, CursorPaginatedResponse,
        ScriptResponse,
    },
    utils::{address_to_lock_script_hash, is_ckb_address, parse_hash32},
    AppState,
};
use ckbadger_indexer::parser::protocol_cell::ProtocolCellRead;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/addresses/{addr}/holdings", get(holdings))
        .route("/addresses/{addr}/cells", get(cells))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Class {
    Dao,
    Token,
    Object,
    Identity,
    Script,
    Plain,
}
impl Class {
    const ALL: [Self; 6] = [
        Self::Dao,
        Self::Token,
        Self::Object,
        Self::Identity,
        Self::Script,
        Self::Plain,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Dao => "dao",
            Self::Token => "token",
            Self::Object => "object",
            Self::Identity => "identity",
            Self::Script => "script",
            Self::Plain => "plain",
        }
    }
}
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Totals {
    cell_count: i64,
    #[serde(serialize_with = "decimal")]
    capacity: i128,
    #[serde(serialize_with = "decimal")]
    occupied_capacity: i128,
}
fn decimal<S: serde::Serializer>(value: &i128, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&value.to_string())
}
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Composition {
    pure_ckb: i64,
    btc_ckb: i64,
    decentralized_mixture: i64,
    centralized_mixture: i64,
    unknown: i64,
    decode_pending: i64,
}
impl Composition {
    fn add(&mut self, tier: CompositionTier) -> Result<()> {
        let value = match tier {
            CompositionTier::PureCkb => &mut self.pure_ckb,
            CompositionTier::BtcCkb => &mut self.btc_ckb,
            CompositionTier::DecentralizedMixture => &mut self.decentralized_mixture,
            CompositionTier::CentralizedMixture => &mut self.centralized_mixture,
            CompositionTier::Unknown => &mut self.unknown,
            CompositionTier::DecodePending => &mut self.decode_pending,
        };
        *value = value.checked_add(1).context("composition count overflow")?;
        Ok(())
    }
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Collection {
    id: Option<String>,
    standard: String,
    name: Option<String>,
    item_count: i64,
    composition_counts: Composition,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    lock_script_hash: String,
    balance: String,
    occupied_capacity: String,
    /// The balance in three parts, each true by its name, that make it exactly: the whole
    /// capacity of the address's Nervos DAO cells (deposits and withdrawal requests), what pays
    /// for the bytes of its other cells, and the rest of its other cells (the CKB they hold
    /// beyond what their bytes occupy). None is "spendable": a lock, a since or a cellbase's
    /// maturity decides that, and the route reads none of them.
    dao_cells_capacity: String,
    other_cells_occupied_capacity: String,
    other_cells_free_capacity: String,
    live_cells_count: i64,
    holdings: BTreeMap<Class, i64>,
    classes: BTreeMap<Class, Totals>,
    object_composition: Composition,
    object_collections: Vec<Collection>,
    deposit_cells_count: i64,
    withdrawal_request_cells_count: i64,
    dao_unclaimed_compensation: String,
    estimated_apc: Option<String>,
}
#[derive(Debug, Deserialize)]
struct Params {
    class: Option<Class>,
    #[serde(default = "default_limit")]
    limit: i64,
    cursor: Option<String>,
    /// `capacity`: largest cell first (ties by owner-index key), for the DAO
    /// class only (BA-34). Default: owner-index order (creation height).
    order: Option<String>,
    /// Consistency round C14 (A6): with `class=object`, only the objects of one
    /// collection — `0x<id>` as the holdings summary's `objectCollections[].id`,
    /// or `none` for the objects it groups under no collection.
    collection: Option<String>,
}

/// The object collection a cells page is restricted to (`collection=` with `class=object`).
#[derive(Debug, Clone, PartialEq, Eq)]
enum CollectionFilter {
    Id(Vec<u8>),
    None,
}
impl CollectionFilter {
    fn parse(raw: &str, class: Option<Class>) -> Result<Self, ApiRouteError> {
        if class != Some(Class::Object) {
            return Err(ApiError::bad_request(
                "collection filters an address's objects; it needs class=object",
            ));
        }
        if raw == "none" {
            return Ok(Self::None);
        }
        let hex_id = raw
            .strip_prefix("0x")
            .ok_or_else(|| ApiError::bad_request("collection must be 0x<hex id> or none"))?;
        let id =
            hex::decode(hex_id).map_err(|_| ApiError::bad_request("collection id is not hex"))?;
        if id.is_empty() {
            return Err(ApiError::bad_request("collection id is empty"));
        }
        Ok(Self::Id(id))
    }
    /// The same grouping the holdings summary uses: an object cell's visible collection id.
    fn matches(&self, evidence: &Evidence) -> Result<bool> {
        let Some((_, Item::Object(entry))) = &evidence.item else {
            ensure!(
                evidence.class != Class::Object,
                "object cell has no indexed object entry"
            );
            return Ok(false);
        };
        Ok(match self {
            Self::Id(id) => visible_collection_id(entry) == Some(id.as_slice()),
            Self::None => visible_collection_id(entry).is_none(),
        })
    }
    fn label(&self) -> String {
        match self {
            Self::Id(id) => format!("0x{}", hex::encode(id)),
            Self::None => "none".to_string(),
        }
    }
}
/// A cells page's cursor scope: the class, and the collection when one is filtered.
fn page_scope(class: Option<Class>, collection: Option<&CollectionFilter>) -> String {
    let class = class.map_or("all", Class::label);
    match collection {
        Some(c) => format!("{class}@{}", c.label()),
        None => class.to_string(),
    }
}

/// `/addresses/{addr}/cells?class=dao&order=capacity`'s cursor: the last
/// served cell's capacity and owner-index key.
const CAPACITY_CURSOR_PREFIX: &str = "v1:dao:capacity:";

fn capacity_cursor(raw: &str, owner: &[u8]) -> Result<(i64, Vec<u8>), ApiRouteError> {
    let rest = raw.strip_prefix(CAPACITY_CURSOR_PREFIX).ok_or_else(|| {
        ApiError::bad_request("cell cursor does not belong to the capacity order")
    })?;
    let (capacity, key) = rest
        .split_once(':')
        .ok_or_else(|| ApiError::bad_request("capacity cursor needs capacity:key"))?;
    let capacity: i64 = capacity
        .parse()
        .map_err(|_| ApiError::bad_request("invalid capacity in cell cursor"))?;
    let key = hex::decode(key).map_err(|_| ApiError::bad_request("invalid cell cursor hex"))?;
    if key.len() != 74 || !key.starts_with(owner) {
        return Err(ApiError::bad_request(
            "cell cursor belongs to a different address or has invalid length",
        ));
    }
    Ok((capacity, key))
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Cell {
    tx_hash: String,
    output_index: i32,
    capacity: String,
    occupied_capacity: String,
    lock_script_hash: String,
    type_script_hash: Option<String>,
    type_code_hash: Option<String>,
    type_hash_type: Option<String>,
    data_size: i32,
    created_at_block: i64,
    /// The holdings page's own grouping, from [`classify`]: its filters and
    /// totals. Not the class vocabulary of `type_cell_type`.
    class: Class,
    /// The cell's protocol identity by its type script, from
    /// [`transaction_structure::cell_type`]: `plain`, `sudt`, `xudt`,
    /// `xudt_compatible`, a registry slug (`nervos-dao`, `spore`,
    /// `bit-account`, …) or `typed` —
    /// the `typeCellType` the cell detail and the `cellType` the transaction
    /// detail serve for this cell. Always present.
    type_cell_type: String,
    display: Option<transaction_cells::CellDisplay>,
    /// Set when the cell is under an item protocol's type script and the
    /// protocol's read refused it (an ordinary cell: no `display`): the
    /// protocol and why, by code and in words (`utils::unread`), the cell
    /// detail's answer. Such a cell can be the successor of an item frozen at
    /// its last readable state. `null` otherwise.
    unreadable: Option<crate::utils::unread::UnreadableCellResponse>,
    expires_at: Option<u64>,
    held_since_block: Option<i64>,
    dao: Option<dao::DaoDepositResponse>,
}
struct Evidence {
    class: Class,
    item: Option<(Vec<u8>, Item)>,
    dao: Option<(Vec<u8>, DaoDepositCacheEntry)>,
    /// The cell's lock script hash, derived once by `owner_cell` (and checked
    /// against the owner index there); every later use takes it from here.
    lock_hash: [u8; 32],
    /// The cell's type script hash, derived once by `classify`.
    type_hash: Option<[u8; 32]>,
}
enum Item {
    Object(ObjectEntry),
    Identity(IdentityEntry),
}

impl Item {
    /// Whether this item's id can have several live cells: the one list,
    /// `asset_history::several_live_cells_an_id` (the m-NFT token, did:ckb,
    /// the `.bit Cell`, the `.bit` account; round 3 after the gate, A3).
    fn several_cells_an_id(&self) -> bool {
        let standard = match self {
            Item::Object(entry) if entry.standard == ObjectStandard::MnftToken => {
                NftLifecycleStandard::MnftToken
            }
            Item::Object(_) => NftLifecycleStandard::Spore,
            Item::Identity(entry) => NftLifecycleStandard::of_identity(entry.standard),
        };
        several_live_cells_an_id(standard)
    }
}

fn lock_hash(addr: &str) -> Result<Vec<u8>, ApiRouteError> {
    if is_ckb_address(addr) {
        address_to_lock_script_hash(addr).map_err(|e| ApiError::bad_request(e.to_string()))
    } else {
        parse_hash32(addr, "address lock hash")
    }
}
fn route_error(error: anyhow::Error) -> ApiRouteError {
    ApiError::internal(format!("{error:#}"))
}

/// Stream the existing owner index. The generic store listing omits missing
/// targets; an exact whole-owner projection instead rejects every orphan row.
///
/// `after` seeks past a cursor key (exclusive). `visit` returns `true` to keep
/// scanning or `false` to stop early once a page is full.
fn scan<F>(state: &AppState, owner: &[u8], after: Option<&[u8]>, mut visit: F) -> Result<()>
where
    F: FnMut(&[u8], &[u8], i16, &PositionedCellInfo, Evidence) -> Result<bool>,
{
    let start = after.unwrap_or(owner);
    let rows = state.store.iterator_cf(
        state.store.cf_cell_by_lock(),
        rocksdb::IteratorMode::From(start, rocksdb::Direction::Forward),
    );
    for row in rows {
        let (key, value) = row.context("reading owner live-cell index")?;
        if !key.starts_with(owner) {
            break;
        }
        if after.is_some_and(|after| key.as_ref() <= after) {
            continue;
        }
        ensure!(
            value.is_empty(),
            "invalid owner live-cell index value owner=0x{} key=0x{}",
            hex::encode(owner),
            hex::encode(&key)
        );
        let (hash, index, info, evidence) = owner_cell(state, owner, &key)?;
        if !visit(&key, &hash, index, &info, evidence)? {
            break;
        }
    }
    Ok(())
}

/// The live cell an owner-index key names, validated against the index and
/// classified — the one per-row check every owner walk and every memoized
/// page applies.
fn owner_cell(
    state: &AppState,
    owner: &[u8],
    key: &[u8],
) -> Result<(Vec<u8>, i16, PositionedCellInfo, Evidence)> {
    let network = state.network();
    ensure!(
        key.len() == 74 && key.starts_with(owner),
        "invalid owner live-cell index key owner=0x{} key=0x{}",
        hex::encode(owner),
        hex::encode(key)
    );
    let (hash, index) = keys::decode_outpoint(&key[40..]);
    let context = format!(
        "address 0x{} cell 0x{}:{index}",
        hex::encode(owner),
        hex::encode(&hash)
    );
    (|| -> Result<_> {
        ensure!(index >= 0, "negative output index");
        let info = state
            .store
            .get_cell(&hash, index, &state.append_only_store)?
            .context("owner index points to missing live marker")?;
        ensure!(info.created_at_block >= 0, "negative cell creation height");
        // The one lock hash a row derives: the owner-index consistency check,
        // then carried in the evidence to every later use.
        let lock_hash = info.lock_script_hash();
        ensure!(
            lock_hash == owner,
            "owner index disagrees with immutable lock hash"
        );
        ensure!(
            keys::encode_cell_index_key(owner, info.created_at_block, &hash, index).as_slice()
                == key,
            "owner index height disagrees with live marker"
        );
        // The occupied capacity is derived from the payload's fields (and a
        // decoded payload's data size is never negative); only the stored
        // capacity can disagree with it. Each cell is checked here, by the one
        // free part (`free_part`), the cell named by the context: the check the
        // route makes of the balance's parts (lane exactness, part B, the third
        // read's N1).
        crate::utils::assets::free_part(
            i128::from(info.capacity),
            i128::from(info.occupied_capacity()),
        )
        .map_err(anyhow::Error::msg)?;
        let evidence = classify(network, &state.store, &hash, index, &info, lock_hash)?;
        Ok((hash.to_vec(), index, info, evidence))
    })()
    .with_context(|| context)
}

/// Registry classification plus the indexer's own outpoint identity. No raw
/// node bytes are needed to count current holdings or distinguish ring roots.
fn classify(
    network: ckbadger_indexer::parser::registry::Network,
    store: &CkbadgerStore,
    hash: &[u8],
    index: i16,
    info: &PositionedCellInfo,
    lock_hash: [u8; 32],
) -> Result<Evidence> {
    let mut result = Evidence {
        class: Class::Plain,
        item: None,
        dao: None,
        lock_hash,
        type_hash: None,
    };
    let Some(code) = info.type_code_hash.as_ref().map(|hash| hash.as_slice()) else {
        ensure!(
            info.type_hash_type.is_none() && info.type_args.is_none(),
            "incomplete untyped cell metadata"
        );
        return Ok(result);
    };
    let type_hash = info
        .type_script_hash()
        .context("typed cell missing type hash")?;
    result.type_hash = Some(type_hash);
    let type_hash = type_hash.as_slice();
    let hash_type = info
        .type_hash_type
        .context("typed cell missing hash type")?;
    ensure!(
        u8::try_from(hash_type)
            .ok()
            .and_then(ckbadger_common::hash_type_label)
            .is_some(),
        "invalid type hash type {hash_type}"
    );
    let args = info
        .type_args
        .as_deref()
        .context("typed cell missing type args")?;
    result.class = Class::Script;
    if UdtParser::is_udt_code_hash_bytes(network, code, hash_type).is_some() {
        // A cell under a token's type script is a token cell of the address,
        // whatever it holds. Its amount is read from its payload by the one
        // rule (`UdtParser::recorded_amount`): the amount recorded when it
        // was created; none for a cell whose data is too short to hold one
        // (an owner-mode cell, for one: the chain admits it), which is still
        // a live cell of the address, with its capacity; an error for an
        // amount the indexer lost, which `owner_cell` places (the address and
        // the cell).
        let amount = UdtParser::recorded_amount(info.udt_amount, info.data_size)
            .map_err(|lost| anyhow!("token cell: {lost}: data_size={}", info.data_size))?;
        // A token has its row from its first cell that carries an amount,
        // zero included, on both sync paths: a cell with an amount must find
        // one, while a cell that holds none may be of a type under which no
        // cell with an amount was ever created (the cell display's own rule,
        // `transaction_cells::display`).
        ensure!(
            amount.is_none() || crate::token_identity::token_exists(store, type_hash)?,
            "missing indexed token metadata 0x{}",
            hex::encode(type_hash)
        );
        result.class = Class::Token;
        return Ok(result);
    }
    let protocol = PROTOCOL_REGISTRY.protocol_on(network, code, hash_type);
    // The DAO by its consensus pair, the one function (resync fix round,
    // logic NOTE N2).
    if ckbadger_indexer::parser::dao::DaoParser::is_dao_code_hash(network, code, hash_type) {
        // The data's length by the length half of the one rule
        // (`DaoParser::is_lifecycle_len`; the payload keeps the length, not
        // the data). A cell of another length is in no DAO lifecycle
        // (`DaoPhase::Unspendable`, lane X7): no deposit and no withdrawal,
        // so no DAO holding; it is a `script` cell, a cell under a type script
        // like any other, its capacity counted there.
        let data_len = usize::try_from(info.data_size)
            .map_err(|_| anyhow!("negative DAO cell data size {}", info.data_size))?;
        if !ckbadger_indexer::parser::dao::DaoParser::is_lifecycle_len(data_len) {
            return Ok(result);
        }
        // the one reading of which DAO record a cell is (`resolve_dao_cell_record`: a deposit by
        // its out point, a request through its withdrawal index, back-checked against the
        // deposit's recorded request tx and index; lane J6, READ-J6 L3)
        let (key, entry) = match store
            .resolve_dao_cell_record(hash, index)?
            .context("live DAO cell lacks deposit/withdrawal index")?
        {
            ckbadger_store::DaoCellRecord::Deposit { key, entry } => {
                ensure!(
                    entry.status == 0,
                    "live DAO deposit has status {}",
                    entry.status
                );
                ensure!(
                    entry.lock_script_hash == lock_hash
                        && entry.capacity == info.capacity
                        && entry.occupied_capacity == info.occupied_capacity()
                        && entry.deposit_block_number == info.created_at_block,
                    "DAO deposit metadata disagrees with current cell"
                );
                (key, entry)
            }
            ckbadger_store::DaoCellRecord::Request { deposit_key, entry } => {
                ensure!(
                    entry.status == 1
                        && entry.withdraw_request_block == Some(info.created_at_block),
                    "DAO withdrawal metadata disagrees with current outpoint"
                );
                ensure!(
                    entry.capacity == info.capacity
                        && entry.withdraw_request_occupied_capacity
                            == Some(info.occupied_capacity()),
                    "DAO withdrawal capacity disagrees with current cell"
                );
                (deposit_key, entry)
            }
        };
        result.class = Class::Dao;
        result.dao = Some((key, entry));
        return Ok(result);
    }
    let (id, item) = match protocol {
        // Whether the cell is an item is the index's record of its creation's
        // one read: the item's out-point row, or the unindexed-protocol marker
        // (an ordinary cell, a cell under a script like any other; re-sync
        // round C). Neither, or both, is an error naming the out point.
        Some(ProtocolScript::SporeNft) => {
            let Some(id) = transaction_cells::recorded_protocol_item(
                store,
                "Spore",
                hash,
                index,
                store.get_spore_id_by_outpoint(hash, index)?,
            )?
            else {
                return Ok(result);
            };
            ensure!(
                id == args,
                "Spore outpoint identity disagrees with type args"
            );
            let entry = store
                .get_spore(&id)?
                .context("missing indexed object metadata")?;
            ensure!(
                entry.standard == ObjectStandard::Spore
                    && matches!(entry.extra, ObjectExtra::Spore { .. }),
                "Spore standard/payload mismatch"
            );
            (id, Item::Object(entry))
        }
        Some(ProtocolScript::MnftToken) => {
            let Some(id) = transaction_cells::recorded_protocol_item(
                store,
                "m-NFT token",
                hash,
                index,
                store.get_cf(
                    store.cf_object_outpoints(),
                    &keys::encode_mnft_token_outpoint_key(hash, index),
                )?,
            )?
            else {
                return Ok(result);
            };
            ensure!(
                id == args,
                "mNFT outpoint identity disagrees with type args"
            );
            let entry = store
                .get_mnft(&id)?
                .context("missing indexed object metadata")?;
            ensure!(
                entry.standard == ObjectStandard::MnftToken
                    && matches!(entry.extra, ObjectExtra::MnftToken { .. }),
                "mNFT standard/payload mismatch"
            );
            (id, Item::Object(entry))
        }
        Some(
            p @ (ProtocolScript::DidCkb
            | ProtocolScript::BitCell
            | ProtocolScript::DotbitAccount
            | ProtocolScript::DotCellAccount),
        ) => {
            // A cell under the did:ckb type script whose type args are no id
            // is no did:ckb item (the indexer's one decision,
            // `DidCkbParser::is_item_id`): the index holds no identity and
            // no outpoint row of it. A cell under a script, like any other.
            if p == ProtocolScript::DidCkb
                && !ckbadger_indexer::parser::did_ckb::DidCkbParser::is_item_id(args)
            {
                return Ok(result);
            }
            let id = if p == ProtocolScript::DotbitAccount {
                // The indexer's record of whether the AccountCell is an
                // account (`transaction_cells::recorded_dotbit_account`, the
                // one decision the cell's display reads too): one that names
                // none (the DAS root AccountCell) is no item, a cell under a
                // script like the `.cell` ring root below.
                match transaction_cells::recorded_dotbit_account(store, hash, index)? {
                    Some(id) => id,
                    None => return Ok(result),
                }
            } else if p == ProtocolScript::DidCkb {
                // A did:ckb item's verdict is in its type args (read above):
                // no marker, its out-point row always written.
                store
                    .get_spore_id_by_outpoint(hash, index)?
                    .context("missing indexed identity outpoint")?
            } else {
                match transaction_cells::recorded_protocol_item(
                    store,
                    if p == ProtocolScript::BitCell {
                        ".bit Cell"
                    } else {
                        ".cell name"
                    },
                    hash,
                    index,
                    store.get_spore_id_by_outpoint(hash, index)?,
                )? {
                    Some(id) => id,
                    None => return Ok(result),
                }
            };
            if p == ProtocolScript::DotCellAccount && id == derive_dotcell_id("") {
                let ring = store
                    .get_dotcell_ring(args.try_into().context("invalid .cell namespace args")?)?
                    .context("missing indexed .cell ring root")?;
                ensure!(
                    ring.root_tx_hash == hash && ring.root_output_index == index,
                    ".cell root metadata disagrees with current outpoint"
                );
                return Ok(result);
            }
            // The row of the standard the cell's type script names: another
            // standard's item of the same id bytes is another row.
            let standard = match p {
                ProtocolScript::DidCkb => IdentityStandard::DidCkb,
                ProtocolScript::BitCell => IdentityStandard::BitCell,
                ProtocolScript::DotbitAccount => IdentityStandard::DotBit,
                _ => IdentityStandard::DotCell,
            };
            let entry = store
                .get_identity(standard, &id)?
                .context("missing indexed identity metadata")?;
            ensure!(
                matches!(
                    (p, entry.standard, &entry.extra),
                    (
                        ProtocolScript::DidCkb,
                        IdentityStandard::DidCkb,
                        IdentityExtra::DidCkb
                    ) | (
                        ProtocolScript::BitCell,
                        IdentityStandard::BitCell,
                        IdentityExtra::BitCell { .. }
                    ) | (
                        ProtocolScript::DotbitAccount,
                        IdentityStandard::DotBit,
                        IdentityExtra::DotBit { .. }
                    ) | (
                        ProtocolScript::DotCellAccount,
                        IdentityStandard::DotCell,
                        IdentityExtra::DotCell { .. }
                    )
                ),
                "identity standard/payload mismatch"
            );
            (id, Item::Identity(entry))
        }
        _ => return Ok(result),
    };
    match &item {
        // An address's routes describe the CELL (it is live, its lock is its
        // owner) and take from the id's row only what is the id's (re-sync
        // round E, round 2, G1). Where one id has one live cell, the row is
        // that cell's: a row not live, or another owner, is the store
        // contradicting itself. A Spore's id is its creation's Type ID, one
        // cell a side (`ObjectOwner::consume_spore` quotes the contracts);
        // did:ckb's and the `.bit Cell`'s are Type IDs, a `.bit` account's and
        // a `.cell` name's places in their rings (re-sync round E, rule 3).
        // An m-NFT token id can have two live cells (re-sync round C, round
        // 2, R1: the token binary beside the `type` pair, two class cells of
        // one id) and keeps ONE row, its last event's: what must hold there
        // is that the row exists (read above). So for did:ckb, the `.bit
        // Cell` and the `.bit` account, whose "one live cell an id" is a rule
        // of a contract a Type ID references and its holder can replace
        // (`asset_history::several_live_cells_an_id`, the one list; round 2
        // after the gate, N1): a cell of the id whose holder the row does
        // not name, or beside a row a consume left not live, is the chain's.
        Item::Object(entry) => {
            if !item.several_cells_an_id() {
                ensure!(
                    entry.is_live && entry.owner_lock_hash.as_deref() == Some(lock_hash.as_slice()),
                    "indexed object liveness/owner contradicts current cell"
                );
            }
            result.class = Class::Object;
        }
        Item::Identity(entry) => {
            if !item.several_cells_an_id() {
                ensure!(entry.is_live, "indexed identity is not live");
                if entry.standard != IdentityStandard::DotCell {
                    ensure!(
                        entry.owner_lock_hash.as_deref() == Some(lock_hash.as_slice()),
                        "indexed identity owner contradicts current cell"
                    );
                }
            }
            result.class = Class::Identity;
        }
    }
    result.item = Some((id, item));
    Ok(result)
}

/// Sole Spores is an index grouping, not an on-chain cluster identity.
fn visible_collection_id(entry: &ObjectEntry) -> Option<&[u8]> {
    entry.collection_id.as_deref().filter(|id| {
        !(entry.standard == ObjectStandard::Spore
            && *id == ckbadger_store::types::SOLE_SPORES_SENTINEL_COLLECTION)
    })
}
fn object_collection(
    store: &CkbadgerStore,
    entry: &ObjectEntry,
) -> Result<(Option<String>, CompositionTier)> {
    match &entry.extra {
        ObjectExtra::Spore { media_profile, .. } => {
            // A readable Spore may name a cluster the index holds no row of
            // (a cluster cell its read could not read is an ordinary cell;
            // re-sync round C, P3c): no name, no error.
            let name = visible_collection_id(entry)
                .map(|id| -> Result<_> {
                    let Some(c) = store.get_spore(id)? else {
                        return Ok(None);
                    };
                    ensure!(
                        c.standard == ObjectStandard::SporeCluster
                            && matches!(c.extra, ObjectExtra::SporeCluster),
                        "invalid Spore collection metadata"
                    );
                    Ok(c.name)
                })
                .transpose()?
                .flatten();
            Ok((name, media_profile.tier))
        }
        ObjectExtra::MnftToken { .. } => {
            let id = entry
                .collection_id
                .as_deref()
                .context("mNFT token lacks collection id")?;
            // A readable token may name a class the index holds no row of
            // (a class cell its read could not read is an ordinary cell;
            // re-sync round C): no name and an unknown tier, no error.
            let Some(c) = store.get_mnft(id)? else {
                return Ok((None, CompositionTier::Unknown));
            };
            ensure!(
                c.standard == ObjectStandard::MnftClass,
                "invalid mNFT collection standard"
            );
            let ObjectExtra::MnftClass {
                composition_tier, ..
            } = c.extra
            else {
                anyhow::bail!("invalid mNFT collection payload")
            };
            Ok((c.name, composition_tier))
        }
        _ => anyhow::bail!("object item has non-item payload"),
    }
}

async fn holdings(
    State(state): State<Arc<AppState>>,
    Path(addr): Path<String>,
) -> ApiResult<Summary> {
    let owner = lock_hash(&addr)?;
    let response = tokio::task::spawn_blocking(move || summary(&state, &owner))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(route_error)?;
    ok(response)
}
fn summary(state: &AppState, owner: &[u8]) -> Result<Summary> {
    let mut classes: BTreeMap<_, _> = Class::ALL
        .into_iter()
        .map(|c| (c, Totals::default()))
        .collect();
    let mut tokens = HashSet::new();
    let mut items = HashSet::new();
    let mut groups = BTreeMap::new();
    let mut composition = Composition::default();
    let mut deposit_cells_count = 0;
    let mut withdrawal_request_cells_count = 0;
    let mut unclaimed = 0i128;
    let mut dao_tip = None;
    scan(state, owner, None, |_, _, _, info, evidence| {
        let totals = classes
            .get_mut(&evidence.class)
            .expect("all classes initialized");
        totals.cell_count = totals
            .cell_count
            .checked_add(1)
            .context("cell count overflow")?;
        totals.capacity = totals
            .capacity
            .checked_add(i128::from(info.capacity))
            .context("capacity overflow")?;
        totals.occupied_capacity = totals
            .occupied_capacity
            .checked_add(i128::from(info.occupied_capacity()))
            .context("occupied capacity overflow")?;
        // The existing token balance list contains only positive balances.
        // Zero-amount cells still belong to the token capacity/class partition.
        if evidence.class == Class::Token && info.udt_amount.is_some_and(|amount| amount > 0) {
            tokens.insert(evidence.type_hash.context("token lacks type hash")?);
        }
        if let Some((id, item)) = evidence.item {
            // Rule M (re-sync round E, round 4, J1): an id that can have
            // several cells (the m-NFT token, round C, round 2, R1; did:ckb,
            // the `.bit Cell`, the `.bit` account since the protocol drift
            // round: `Item::several_cells_an_id`), so an address can hold
            // one item in two cells: the cell counts count every cell, the
            // collection's item count the id once. Every other item has one
            // cell an id: a second is the store contradicting itself.
            let several = item.several_cells_an_id();
            let first_cell = items.insert((evidence.class, id.clone()));
            ensure!(
                first_cell || several,
                "item has multiple current cells: 0x{}",
                hex::encode(id)
            );
            if let Item::Object(entry) = item {
                let (name, tier) = object_collection(&state.store, &entry)?;
                // `objectComposition` counts items, each id once, as
                // `holdings.object` (re-sync round E, round 6, L1).
                if first_cell {
                    composition.add(tier)?;
                }
                let standard = entry.standard.asset_standard().to_string();
                let key = (
                    standard.clone(),
                    visible_collection_id(&entry).map(Vec::from),
                );
                let group = groups.entry(key).or_insert_with(|| Collection {
                    id: visible_collection_id(&entry).map(|id| format!("0x{}", hex::encode(id))),
                    standard,
                    name,
                    item_count: 0,
                    composition_counts: Composition::default(),
                });
                if first_cell {
                    group.item_count += 1;
                    group.composition_counts.add(tier)?;
                }
            }
        }
        if let Some((_, entry)) = evidence.dao {
            if entry.status == 0 {
                deposit_cells_count += 1;
            } else {
                withdrawal_request_cells_count += 1;
            }
            let (height, ar) = match dao_tip {
                Some(tip) => tip,
                None => {
                    let (height, ar, _, _) =
                        dao::resolve_latest_block_and_ar(state, "address current holdings")
                            .map_err(|(_, e)| anyhow!(e.0.message))?;
                    dao_tip = Some((height, ar));
                    (height, ar)
                }
            };
            unclaimed = unclaimed
                .checked_add(
                    ckbadger_store::dao_compensation_for_entry_at(&entry, height, ar)?.unclaimed,
                )
                .context("DAO compensation overflow")?;
        }
        Ok(true)
    })?;
    let mut count = 0i64;
    let mut balance = 0i128;
    let mut occupied = 0i128;
    for totals in classes.values() {
        count = count
            .checked_add(totals.cell_count)
            .context("total count overflow")?;
        balance = balance
            .checked_add(totals.capacity)
            .context("balance overflow")?;
        occupied = occupied
            .checked_add(totals.occupied_capacity)
            .context("occupied overflow")?;
    }
    match state.store.get_addr_balance(owner)? {
        Some(stored)=>ensure!(stored.balance==balance && stored.used_capacity==occupied && i64::from(stored.live_cells_count)==count,"address 0x{} aggregate disagrees with live cells: stored balance={} occupied={} count={}; scanned balance={balance} occupied={occupied} count={count}",hex::encode(owner),stored.balance,stored.used_capacity,stored.live_cells_count),
        None=>ensure!(count==0,"address 0x{} has live cells but no balance aggregate",hex::encode(owner)),
    }
    let dao_cells = classes[&Class::Dao].capacity;
    let mut other_occupied = 0i128;
    let mut other_free = 0i128;
    for (class, totals) in &classes {
        if *class == Class::Dao {
            continue;
        }
        other_occupied = other_occupied
            .checked_add(totals.occupied_capacity)
            .context("other cells' occupied overflow")?;
        // the class's free part, by the one helper; each of its cells was checked in the scan
        let free = crate::utils::assets::free_part(totals.capacity, totals.occupied_capacity)
            .map_err(|error| {
                anyhow!(
                    "address 0x{}: its {class:?} cells: {error}",
                    hex::encode(owner)
                )
            })?;
        other_free = other_free
            .checked_add(free)
            .context("other cells' free overflow")?;
    }
    // the three parts make the balance by their definition (the balance is the classes' capacity,
    // summed): no check of it here (the third read's N1: it could not fail); each cell's capacity
    // is checked against its occupied bytes in the scan
    // `object` and `identity` count current items, each id once (rule M:
    // an address can hold one m-NFT token in two cells); `classes` count
    // cells.
    let items_of = |class: Class| -> Result<i64> {
        Ok(i64::try_from(
            items.iter().filter(|(c, _)| *c == class).count(),
        )?)
    };
    let holdings = BTreeMap::from([
        (Class::Dao, classes[&Class::Dao].cell_count),
        (Class::Token, i64::try_from(tokens.len())?),
        (Class::Object, items_of(Class::Object)?),
        (Class::Identity, items_of(Class::Identity)?),
    ]);
    let estimated_apc = dao_tip
        .map(|_| dao::estimated_apc_from_state(state).map_err(|(_, e)| anyhow!(e.0.message)))
        .transpose()?;
    ensure!(
        estimated_apc.as_ref().is_none_or(|value| !value.is_empty()),
        "DAO holdings APC unavailable at canonical tip {dao_tip:?}"
    );
    Ok(Summary {
        lock_script_hash: format!("0x{}", hex::encode(owner)),
        balance: balance.to_string(),
        occupied_capacity: occupied.to_string(),
        dao_cells_capacity: dao_cells.to_string(),
        other_cells_occupied_capacity: other_occupied.to_string(),
        other_cells_free_capacity: other_free.to_string(),
        live_cells_count: count,
        holdings,
        classes,
        object_composition: composition,
        object_collections: groups.into_values().collect(),
        deposit_cells_count,
        withdrawal_request_cells_count,
        dao_unclaimed_compensation: unclaimed.to_string(),
        estimated_apc,
    })
}

fn cursor(raw: &str, owner: &[u8], scope: &str) -> Result<Vec<u8>, ApiRouteError> {
    let expected = format!("v1:{scope}:");
    let suffix = raw.strip_prefix(&expected).ok_or_else(|| {
        ApiError::bad_request("cell cursor belongs to a different class or collection")
    })?;
    let key = hex::decode(suffix).map_err(|_| ApiError::bad_request("invalid cell cursor hex"))?;
    if key.len() != 74 || !key.starts_with(owner) {
        return Err(ApiError::bad_request(
            "cell cursor belongs to a different address or has invalid length",
        ));
    }
    Ok(key)
}
async fn cells(
    State(state): State<Arc<AppState>>,
    Path(addr): Path<String>,
    Query(params): Query<Params>,
) -> ApiResult<CursorPaginatedResponse<Cell>> {
    let owner = lock_hash(&addr)?;
    if !(1..=100).contains(&params.limit) {
        return Err(ApiError::bad_request("limit must be between 1 and 100"));
    }
    let by_capacity = match (params.order.as_deref(), params.class) {
        (None, _) => false,
        (Some("capacity"), Some(Class::Dao)) => true,
        (Some("capacity"), _) => {
            return Err(ApiError::bad_request(
                "order=capacity pages an address's DAO cells; it needs class=dao",
            ))
        }
        (Some(other), _) => {
            return Err(ApiError::bad_request(format!(
                "invalid cell order '{other}'; expected capacity"
            )))
        }
    };
    if by_capacity {
        if params.collection.is_some() {
            return Err(ApiError::bad_request(
                "order=capacity pages DAO cells; it takes no collection",
            ));
        }
        return ok(dao_cells_by_capacity(state, owner, params).await?);
    }
    let collection = params
        .collection
        .as_deref()
        .map(|raw| CollectionFilter::parse(raw, params.class))
        .transpose()?;
    let scope = page_scope(params.class, collection.as_ref());
    let after = params
        .cursor
        .as_deref()
        .map(|s| cursor(s, &owner, &scope))
        .transpose()?;
    let page = tokio::task::spawn_blocking(move || -> Result<_> {
        let need = params.limit as usize + 1;
        let mut rows = Vec::new();
        // Seek from the cursor (or owner prefix) and stop once the page is full —
        // do not scan the whole owner set just to compute a filtered total.
        scan(
            &state,
            &owner,
            after.as_deref(),
            |key, hash, index, info, evidence| {
                if params.class.is_none_or(|c| c == evidence.class)
                    && match &collection {
                        Some(c) => c.matches(&evidence)?,
                        None => true,
                    }
                {
                    rows.push((key.to_vec(), hash.to_vec(), index, info.clone(), evidence));
                    return Ok(rows.len() < need);
                }
                Ok(true)
            },
        )?;
        let has_more = rows.len() > params.limit as usize;
        rows.truncate(params.limit as usize);
        let next = has_more.then(|| {
            format!(
                "v1:{scope}:{}",
                hex::encode(&rows.last().expect("nonempty next page").0)
            )
        });
        let held_since = identities_held_since(
            &state,
            &rows
                .iter()
                .map(|(_, hash, index, info, evidence)| (hash.as_slice(), *index, info, evidence))
                .collect::<Vec<_>>(),
        )
        .with_context(|| format!("address 0x{} identity holdings", hex::encode(&owner)))?;
        let rows = rows
            .into_iter()
            .zip(held_since)
            .map(|((_, hash, index, info, evidence), held_since)| {
                cell_response(&state, &hash, index, &info, evidence, held_since).with_context(
                    || {
                        format!(
                            "address 0x{} cell 0x{}:{index}",
                            hex::encode(&owner),
                            hex::encode(hash)
                        )
                    },
                )
            })
            .collect::<Result<Vec<_>>>()?;
        if params.class.is_some() {
            return Ok(CursorPaginatedResponse::without_total(
                rows,
                params.limit,
                next,
            ));
        }
        let total = match state.store.get_addr_balance(&owner)? {
            Some(balance) => i64::from(balance.live_cells_count),
            None => {
                ensure!(
                    rows.is_empty(),
                    "address 0x{} has live cells but no balance aggregate",
                    hex::encode(&owner)
                );
                0
            }
        };
        Ok(CursorPaginatedResponse::new(
            rows,
            total,
            params.limit,
            next,
        ))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(route_error)?;
    ok(page)
}

/// One owner's live DAO cells at one canonical tip, largest capacity first:
/// `(capacity, owner-index key)`.
pub(crate) type DaoCapacityOrder = Arc<Vec<(i64, Vec<u8>)>>;

/// Owners whose DAO capacity order is kept at once. Entries are keyed by the
/// canonical tip as well, so an entry is never stale — a moved tip is a miss —
/// and old tips' entries simply age out first-in-first-out.
const DAO_CAPACITY_MEMO_OWNERS: std::num::NonZeroUsize = match std::num::NonZeroUsize::new(64) {
    Some(capacity) => capacity,
    None => unreachable!(),
};

/// `/addresses/{addr}/cells?class=dao&order=capacity`'s memo (BA-34): the
/// ordered DAO subset of an owner at a tip `(owner, tip number, tip hash)`,
/// computed once inside one pinned read view and paged from API memory.
/// Nothing is written to any store.
pub struct DaoCapacityMemo(crate::cache::BoundedCache<(Vec<u8>, i64, Vec<u8>), DaoCapacityOrder>);

impl DaoCapacityMemo {
    pub fn new() -> Self {
        Self(crate::cache::BoundedCache::new(DAO_CAPACITY_MEMO_OWNERS))
    }
}

impl Default for DaoCapacityMemo {
    fn default() -> Self {
        Self::new()
    }
}

/// An address's live DAO cells, largest capacity first (BA-34). The order
/// needs the whole DAO subset, so the first page at a canonical tip walks the
/// owner's index once (the walk the holdings summary makes), keeps the DAO
/// cells sorted by capacity descending and owner-index key ascending, and
/// memoizes that key list for `(owner, tip)`; every page — the first included
/// — then reads only its own rows. The cursor resumes strictly after the last
/// served `(capacity, key)`.
async fn dao_cells_by_capacity(
    state: Arc<AppState>,
    owner: Vec<u8>,
    params: Params,
) -> Result<CursorPaginatedResponse<Cell>, ApiRouteError> {
    let after = params
        .cursor
        .as_deref()
        .map(|raw| capacity_cursor(raw, &owner))
        .transpose()?;
    let limit = params.limit as usize;
    tokio::task::spawn_blocking(move || -> Result<_> {
        let (tip_number, tip) = state
            .store
            .get_sync_tip_block()?
            .context("no canonical tip to order DAO cells at")?;
        let memo_key = (owner.clone(), tip_number, tip.hash.clone());
        let order = match state.dao_capacity_memo.0.get(&memo_key) {
            Some(order) => order,
            None => {
                let mut order = Vec::new();
                scan(&state, &owner, None, |key, _, _, info, evidence| {
                    if evidence.class == Class::Dao {
                        order.push((info.capacity, key.to_vec()));
                    }
                    Ok(true)
                })?;
                order.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
                let order: DaoCapacityOrder = Arc::new(order);
                state.dao_capacity_memo.0.insert(memo_key, order.clone());
                order
            }
        };
        let start = match &after {
            None => 0,
            Some((capacity, key)) => order.partition_point(|(row_capacity, row_key)| {
                (*row_capacity, std::cmp::Reverse(row_key)) >= (*capacity, std::cmp::Reverse(key))
            }),
        };
        let page = &order[start.min(order.len())..];
        let has_more = page.len() > limit;
        let page = &page[..page.len().min(limit)];
        let next = has_more.then(|| {
            let (capacity, key) = page.last().expect("nonempty next page");
            format!("{CAPACITY_CURSOR_PREFIX}{capacity}:{}", hex::encode(key))
        });
        let rows = page
            .iter()
            .map(|(capacity, key)| {
                let (hash, index, info, evidence) = owner_cell(&state, &owner, key)?;
                ensure!(
                    evidence.class == Class::Dao && info.capacity == *capacity,
                    "memoized DAO cell 0x{}:{index} at tip {tip_number} is no longer the \
                     DAO cell of {capacity} shannons it was ordered as",
                    hex::encode(&hash)
                );
                // A DAO cell is no identity: it has no held-since history.
                cell_response(&state, &hash, index, &info, evidence, None).with_context(|| {
                    format!(
                        "address 0x{} DAO cell 0x{}:{index}",
                        hex::encode(&owner),
                        hex::encode(&hash)
                    )
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(CursorPaginatedResponse::without_total(
            rows,
            params.limit,
            next,
        ))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(route_error)
}

fn script(code: &[u8], hash_type: i16, args: &[u8]) -> Result<ScriptResponse> {
    let label = u8::try_from(hash_type)
        .ok()
        .and_then(ckbadger_common::hash_type_label)
        .context("invalid immutable script hash type")?;
    Ok(ScriptResponse {
        code_hash: format!("0x{}", hex::encode(code)),
        hash_type: label.into(),
        args: format!("0x{}", hex::encode(args)),
    })
}
/// One cell row. `held_since` is the row's identity history
/// ([`identities_held_since`], read for the whole page): `Some` exactly for
/// an identity cell.
fn cell_response(
    state: &AppState,
    hash: &[u8],
    index: i16,
    info: &PositionedCellInfo,
    evidence: Evidence,
    held_since: Option<i64>,
) -> Result<Cell> {
    let network = state.network();
    // Derived once per row by `owner_cell` / `classify`; never re-hashed here.
    let (lock_hash, type_hash) = (evidence.lock_hash, evidence.type_hash);
    let typed = info
        .type_code_hash
        .as_ref()
        .map(|hash| hash.as_slice())
        .map(|code| {
            script(
                code,
                info.type_hash_type.context("missing type hash type")?,
                info.type_args.as_deref().context("missing type args")?,
            )
        })
        .transpose()?;
    // The cell's class by the transaction detail's own function, as the cell
    // detail serves it; the caller's context names the outpoint.
    let type_cell_type = transaction_structure::cell_type(network, typed.as_ref())
        .map_err(|(_, error)| anyhow!("type cell type: {}", error.0.message))?;
    let mut unreadable = None;
    let mut display = if transaction_cells::has_display(network, typed.as_ref())? {
        // The cell's data, and the witness at its own output index in its
        // creating transaction (a `.cell` name's records), for the one read.
        let (data, own_witness) = if info.data_size == 0 {
            (Vec::new(), None)
        } else {
            let reader = state
                .ckb_store
                .as_ref()
                .context("cell display requires CKB RocksDB reader")?;
            let tx = reader
                .get_transaction(&hash.try_into()?)?
                .context("cell display transaction missing from CKB RocksDB")?;
            let data = tx
                .outputs_data()
                .get(index as usize)
                .context("cell display output missing from CKB RocksDB")?
                .raw_data();
            ensure!(
                data.len() == info.data_size as usize,
                "cell data size disagrees with node"
            );
            if let Some(expected) = &info.data_hash {
                ensure!(
                    expected.as_slice() == ckb_hash::blake2b_256(&data),
                    "cell data hash disagrees with immutable payload"
                );
            }
            let own_witness = tx
                .witnesses()
                .get(index as usize)
                .map(|witness| witness.raw_data().to_vec());
            (data.to_vec(), own_witness)
        };
        // The protocol's one read, made once for the display and the
        // cell's verdict (the cell detail's two answers).
        let read = transaction_cells::read_cell(
            typed
                .as_ref()
                .context("a cell with a display has a type script")?,
            &data,
            state.network(),
            own_witness.as_deref(),
        )?;
        if let ProtocolCellRead::Unreadable(cell) = &read {
            unreadable = Some(crate::utils::unread::unreadable_cell(
                &state.store,
                hash,
                index,
                cell,
            )?);
        }
        transaction_cells::from_parts(
            &state.store,
            state.network(),
            typed.as_ref(),
            &data,
            transaction_cells::ProtocolRead::Item(match &read {
                ProtocolCellRead::Item(facts) => Some(facts),
                ProtocolCellRead::NoItemProtocol | ProtocolCellRead::Unreadable(_) => None,
            }),
            true,
        )?
    } else {
        None
    };
    // What the cell is, read twice on this row, is one decision: the index's
    // record (`classify`) and the cell's data (the display) agree. A cell the
    // index holds no item for (the DAS root AccountCell, the `.cell` ring
    // root) is shown as no item.
    if evidence.item.is_none() {
        ensure!(
            display
                .as_ref()
                .is_none_or(|d| d.kind != "identity" && d.kind != "object"),
            "decoded display names {} {} that the index holds no item for",
            display.as_ref().map_or("", |d| d.kind),
            display.as_ref().map_or("", |d| d.id.as_str())
        );
    }
    let mut expires_at = None;
    let mut held_since_block = None;
    if let Some((id, item)) = &evidence.item {
        let d = display
            .as_mut()
            .context("indexed holding lacks decoded display")?;
        ensure!(
            d.id == format!("0x{}", hex::encode(id)) && d.kind == evidence.class.label(),
            "decoded display contradicts indexed holding identity"
        );
        match item {
            Item::Object(entry) => {
                ensure!(
                    d.collection_id
                        == visible_collection_id(entry).map(|id| format!("0x{}", hex::encode(id))),
                    "decoded object collection contradicts indexed metadata"
                );
                let (name, tier) = object_collection(&state.store, entry)?;
                d.collection_name = name;
                d.composition_tier = Some(tier.as_str().into());
            }
            Item::Identity(entry) => {
                expires_at = match entry.extra {
                    IdentityExtra::DotBit { expired_at, .. } => expired_at,
                    IdentityExtra::BitCell { expired_at, .. }
                    | IdentityExtra::DotCell { expired_at, .. } => Some(expired_at),
                    IdentityExtra::DidCkb => None,
                };
                held_since_block =
                    Some(held_since.context("identity holding lacks its held-since history")?);
            }
        }
    }
    ensure!(
        held_since.is_none() || held_since_block.is_some(),
        "held-since history for a cell that is no identity holding"
    );
    if evidence.class == Class::Token {
        ensure!(
            display.as_ref().and_then(|d| d.amount.as_deref())
                == info.udt_amount.map(|n| n.to_string()).as_deref(),
            "decoded token amount contradicts indexed payload"
        );
    }
    let dao = evidence
        .dao
        .map(|(key, entry)| {
            dao::deposit_to_response(&key, &entry, state).map_err(|(_, e)| anyhow!(e.0.message))
        })
        .transpose()?;
    Ok(Cell {
        tx_hash: format!("0x{}", hex::encode(hash)),
        output_index: i32::from(index),
        capacity: info.capacity.to_string(),
        occupied_capacity: info.occupied_capacity().to_string(),
        lock_script_hash: format!("0x{}", hex::encode(lock_hash)),
        type_script_hash: type_hash.as_ref().map(|h| format!("0x{}", hex::encode(h))),
        type_code_hash: info
            .type_code_hash
            .as_ref()
            .map(|h| format!("0x{}", hex::encode(h))),
        type_hash_type: typed.map(|script| script.hash_type),
        data_size: info.data_size,
        created_at_block: info.created_at_block,
        class: evidence.class,
        type_cell_type,
        display,
        unreadable,
        expires_at,
        held_since_block,
        dao,
    })
}

/// The `held_since_block` of every identity row of a page (`None` for the
/// other rows), in order: each identity's consumed predecessors
/// ([`identity_predecessors`]), then every predecessor's consumer resolved
/// with one `consumer_tx_hashes` read for the page, then each history
/// followed ([`identity_held_since`]). Read only for returned identities.
fn identities_held_since(
    state: &AppState,
    rows: &[(&[u8], i16, &PositionedCellInfo, &Evidence)],
) -> Result<Vec<Option<i64>>> {
    let mut histories = Vec::with_capacity(rows.len());
    for (hash, index, _, evidence) in rows {
        histories.push(match &evidence.item {
            Some((id, Item::Identity(entry))) => Some(
                identity_predecessors(state, id, entry.standard, hash, *index).with_context(
                    || {
                        format!(
                            "identity 0x{} at 0x{}:{index}",
                            hex::encode(id),
                            hex::encode(hash)
                        )
                    },
                )?,
            ),
            _ => None,
        });
    }
    let positions: Vec<(i64, i32)> = histories
        .iter()
        .flatten()
        .flatten()
        .map(|(_, _, previous)| previous.consumer_position())
        .collect();
    let mut consumers = state.store.consumer_tx_hashes(&positions)?.into_iter();
    rows.iter()
        .zip(histories)
        .map(|((hash, index, info, evidence), history)| {
            let Some(consumed) = history else {
                return Ok(None);
            };
            let consumers: Vec<[u8; 32]> = consumers.by_ref().take(consumed.len()).collect();
            let several = evidence
                .item
                .as_ref()
                .is_some_and(|(_, item)| item.several_cells_an_id());
            identity_held_since(
                hash,
                info,
                &evidence.lock_hash,
                consumed,
                consumers,
                several,
            )
            .with_context(|| format!("identity cell 0x{}:{index}", hex::encode(hash)))
            .map(Some)
        })
        .collect()
}

/// The consumed earlier outpoints of identity `id`, whose current outpoint is
/// `hash:index`: its canonical reverse history, each step's consumed cell.
fn identity_predecessors(
    state: &AppState,
    id: &[u8],
    standard: IdentityStandard,
    hash: &[u8],
    index: i16,
) -> Result<Vec<(Vec<u8>, i16, ckbadger_store::ConsumedCellInfo)>> {
    // Each standard's reverse index by id is its own (re-sync round D, round
    // 2, R5): another standard's item of this id is never in the history.
    let lifecycle = NftLifecycleStandard::of_identity(standard);
    let outpoints = super::asset_history::item_outpoints(&state.store, id, lifecycle)?;
    let several = several_live_cells_an_id(lifecycle);
    ensure!(
        outpoints.iter().any(|(h, i)| h == hash && *i == index),
        "identity reverse history lacks current outpoint"
    );
    let mut consumed = Vec::new();
    for (h, i) in outpoints {
        if h == hash && i == index {
            continue;
        }
        if let Some(previous) =
            state
                .store
                .get_consumed_cell_info(&h, i, &state.append_only_store)?
        {
            let indexed_id = if standard == IdentityStandard::DotBit {
                state.store.get_dotbit_account_id_by_outpoint(&h, i)?
            } else {
                state.store.get_spore_id_by_outpoint(&h, i)?
            };
            ensure!(
                indexed_id.as_deref() == Some(id),
                "identity reverse history contradicts canonical outpoint index: 0x{}:{i}",
                hex::encode(&h)
            );
            consumed.push((h, i, previous));
        } else if !several {
            ensure!(
                state
                    .store
                    .get_cell(&h, i, &state.append_only_store)?
                    .is_none(),
                "identity history has another current live outpoint"
            );
            // Reverted immutable payloads may remain; without a canonical marker
            // they prove no step in the current ownership history.
        }
        // An id that can have two live cells (`several`): another live
        // out point of it is its other cell, no step of this cell's history.
    }
    Ok(consumed)
}

/// A consumed cell of an identity's history: its out point and what was
/// consumed.
type Predecessor = (Vec<u8>, i16, ckbadger_store::ConsumedCellInfo);

/// Follow exact canonical consume→recreate links from the identity's current
/// outpoint `hash` (`consumed`: its predecessors, `consumers`: the hash of
/// the transaction that consumed each), stopping on ownership change or a
/// disconnected mint. An earlier same-owner incarnation after a burn is not
/// continuous ownership.
///
/// An id that can have several cells (`several`: the one list,
/// `asset_history::several_live_cells_an_id`; round 3 after the gate, A3)
/// can have several consumed by the transaction that made a cell: the cell
/// is held since the EARLIEST start among the consumed cells of its own
/// holder, each of theirs by this same rule, so a chain of such transactions
/// reaches back to the first (the owner's ruling, 2026-12-06: "2 按你的建议",
/// the recommendation "我建议算较早的，因为持有人一直没变"). Consumed cells of
/// other holders do not enter; with none of the holder's the cell is held
/// since its creation. Any other id (a `.cell` name) has one cell a
/// transaction: a second predecessor in one transaction is the store
/// contradicting itself.
fn identity_held_since(
    hash: &[u8],
    info: &PositionedCellInfo,
    lock_hash: &[u8; 32],
    consumed: Vec<Predecessor>,
    consumers: Vec<[u8; 32]>,
    several: bool,
) -> Result<i64> {
    ensure!(
        consumers.len() == consumed.len(),
        "{} identity predecessors but {} resolved consumers",
        consumed.len(),
        consumers.len()
    );
    let mut predecessors: HashMap<Vec<u8>, Vec<Predecessor>> = HashMap::new();
    for (consumer, predecessor) in consumers.into_iter().zip(consumed) {
        let in_one = predecessors.entry(consumer.to_vec()).or_default();
        in_one.push(predecessor);
        ensure!(
            several || in_one.len() == 1,
            "identity history has multiple predecessors in one transaction"
        );
    }
    // Depth first over the creating transactions, without recursion (a
    // history can be long): each transaction's held-since once its holder's
    // consumed cells' are known. `on_path` holds the transactions being
    // expanded: meeting one again is a cycle.
    let mut since_of: HashMap<Vec<u8>, i64> = HashMap::new();
    let mut on_path: HashSet<Vec<u8>> = HashSet::new();
    let mut stack: Vec<(Vec<u8>, i64, bool)> = vec![(hash.to_vec(), info.created_at_block, false)];
    while let Some((tx, created_at, expanded)) = stack.pop() {
        if since_of.contains_key(&tx) {
            continue;
        }
        let in_one = predecessors.get(&tx).map(Vec::as_slice).unwrap_or_default();
        let owned = in_one
            .iter()
            .filter(|(_, _, previous)| previous.cell.lock_script_hash() == *lock_hash);
        if expanded {
            on_path.remove(&tx);
            let since = owned
                .map(|(h, _, _)| {
                    since_of.get(h).copied().ok_or_else(|| {
                        anyhow!(
                            "identity history: the held-since of 0x{} was not read before \
                             the cell it made",
                            hex::encode(h)
                        )
                    })
                })
                .try_fold(created_at, |earliest, since| since.map(|s| earliest.min(s)))?;
            since_of.insert(tx, since);
            continue;
        }
        ensure!(
            on_path.insert(tx.clone()),
            "identity ownership history contains a cycle"
        );
        for (_, _, previous) in in_one {
            ensure!(
                previous.consumed_at_block == created_at && previous.created_at_block <= created_at,
                "identity predecessor heights contradict consume→recreate link"
            );
        }
        stack.push((tx, created_at, true));
        for (h, _, previous) in owned {
            if !since_of.contains_key(h) {
                stack.push((h.clone(), previous.created_at_block, false));
            }
        }
    }
    since_of
        .get(hash)
        .copied()
        .ok_or_else(|| anyhow!("identity history: the held-since of the current cell was not read"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lane X7 (after lane B7's fix round, READ-B7 B8): the holdings route
    /// reads a Nervos DAO cell's data length by the length half of the one
    /// rule (`DaoParser::is_lifecycle_len`), not by a second statement of the
    /// "8". A cell of 0, 7, 9 or 16 data bytes is in no DAO lifecycle: a
    /// `script` cell, no DAO holding, no record read (lane B7 refused it as a
    /// broken store). A cell of 8 bytes is a DAO holding, and must have its
    /// record (this store has none: refused).
    #[test]
    fn a_dao_cell_of_another_data_length_is_a_script_cell_not_a_dao_holding() {
        let store = CkbadgerStore::open_test_unified_temp().unwrap();
        let dao_code: [u8; 32] =
            hex::decode(ckbadger_indexer::parser::dao::DAO_CODE_HASH.trim_start_matches("0x"))
                .unwrap()
                .try_into()
                .unwrap();
        let classify_len = |len: i32| {
            let info = PositionedCellInfo::new(
                ckbadger_store::LiveCellInfo {
                    capacity: 200_00000000,
                    lock_code_hash: [0x9b; 32],
                    lock_hash_type: 1,
                    lock_args: vec![0x01; 20],
                    type_code_hash: Some(dao_code),
                    type_hash_type: Some(1),
                    type_args: Some(vec![]),
                    data_size: len,
                    udt_amount: None,
                    data_hash: None,
                },
                100,
            );
            classify(
                ckbadger_indexer::parser::registry::Network::Mainnet,
                &store,
                &[0xd7; 32],
                0,
                &info,
                [0x11; 32],
            )
        };
        for len in [0i32, 7, 9, 16] {
            let evidence = classify_len(len).unwrap();
            assert_eq!(evidence.class, Class::Script, "{len} bytes");
            assert!(evidence.dao.is_none(), "{len} bytes");
            assert!(evidence.item.is_none(), "{len} bytes");
        }
        let error = classify_len(8)
            .err()
            .expect("a Nervos DAO cell of 8 bytes needs its record")
            .to_string();
        assert!(
            error.contains("live DAO cell lacks deposit/withdrawal index"),
            "{error}"
        );
    }

    /// A cell of an identity held by `holder` (its lock's args).
    fn held_by(holder: u8) -> ckbadger_store::LiveCellInfo {
        ckbadger_store::LiveCellInfo {
            capacity: 500_00000000,
            lock_code_hash: [0x9b; 32],
            lock_hash_type: 1,
            lock_args: vec![holder; 20],
            type_code_hash: Some([0x04; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![0x5c; 20]),
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        }
    }

    /// `out` (a transaction, an output) consumed at `consumed_at` by the
    /// transaction `by`, created at `created_at`, held by `holder`.
    fn consumed(
        out: u8,
        holder: u8,
        created_at: i64,
        consumed_at: i64,
        by: u8,
    ) -> (Predecessor, [u8; 32]) {
        (
            (
                vec![out; 32],
                0,
                ckbadger_store::ConsumedCellInfo {
                    cell: held_by(holder),
                    consumed_at_block: consumed_at,
                    consumed_tx_idx: 1,
                    created_at_block: created_at,
                },
            ),
            [by; 32],
        )
    }

    /// The held-since of the cell of `holder` that transaction `tx` made at
    /// `created_at`, from `history`.
    fn held_since(
        tx: u8,
        created_at: i64,
        holder: u8,
        history: Vec<(Predecessor, [u8; 32])>,
        several: bool,
    ) -> Result<i64> {
        let (consumed, consumers): (Vec<_>, Vec<_>) = history.into_iter().unzip();
        let lock_hash = held_by(holder).lock_script_hash();
        identity_held_since(
            &[tx; 32],
            &PositionedCellInfo::new(held_by(holder), created_at),
            &lock_hash,
            consumed,
            consumers,
            several,
        )
    }

    /// The owner's ruling, 2026-12-06 ("2 按你的建议": the earlier): a cell
    /// made by a transaction that consumed several cells of its id held by
    /// its own holder is held since the earliest of their starts, each by the
    /// same rule (a chain reaches back to the first); another holder's
    /// consumed cell does not enter. An id that keeps one cell a transaction
    /// (a `.cell` name) refuses a second predecessor, as before.
    #[test]
    fn a_cell_from_its_holders_cells_is_held_since_the_earliest() {
        // Holder 0x01's A (block 2) and B (block 5) into C (block 9).
        let two = || vec![consumed(0xa1, 1, 2, 9, 0xc1), consumed(0xa2, 1, 5, 9, 0xc1)];
        assert_eq!(held_since(0xc1, 9, 1, two(), true).unwrap(), 2);
        let mut reversed = two();
        reversed.reverse();
        assert_eq!(held_since(0xc1, 9, 1, reversed, true).unwrap(), 2);
        // Another holder's cell from block 1 does not enter.
        let mut mixed = two();
        mixed.push(consumed(0xa3, 2, 1, 9, 0xc1));
        assert_eq!(held_since(0xc1, 9, 1, mixed, true).unwrap(), 2);
        // None of the holder's: held since its creation.
        assert_eq!(
            held_since(0xc1, 9, 1, vec![consumed(0xa3, 2, 1, 9, 0xc1)], true).unwrap(),
            9
        );
        // A chain: A (2) and B (5) into C (9); C and D (7) into E (12).
        let chain = vec![
            consumed(0xa1, 1, 2, 9, 0xc1),
            consumed(0xa2, 1, 5, 9, 0xc1),
            consumed(0xc1, 1, 9, 12, 0xe1),
            consumed(0xd1, 1, 7, 12, 0xe1),
        ];
        assert_eq!(held_since(0xe1, 12, 1, chain, true).unwrap(), 2);
        // A `.cell` name keeps one cell a transaction.
        let error = held_since(0xc1, 9, 1, two(), false)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("multiple predecessors in one transaction"),
            "{error}"
        );
    }
}
