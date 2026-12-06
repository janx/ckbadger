//! Canonical item cell versions. This reader never treats append-only payloads
//! alone as chain membership and never writes either chain store.
use anyhow::{anyhow, ensure, Context};
use axum::{
    extract::{Path, State},
    routing::get,
    Router,
};
use ckbadger_store::{CkbadgerStore, IdentityStandard, ItemById, LiveCellInfo, ObjectStandard};
use serde::Serialize;
use std::sync::Arc;

use super::assets::NftLifecycleStandard;
use crate::{
    response::{ok, ApiError, ApiResult, ScriptResponse},
    utils::parse_asset_id_max32,
    AppState,
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CellAnatomy {
    capacity_bytes: usize,
    lock_bytes: usize,
    type_bytes: usize,
    data_bytes: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CellVersion {
    pub tx_hash: String,
    pub output_index: i16,
    pub block_number: i64,
    pub tx_index: i32,
    pub timestamp: String,
    pub is_live: bool,
    pub consumed_by_tx: Option<String>,
    pub consumed_at_block: Option<i64>,
    pub owner_lock_hash: String,
    pub owner_address: String,
    pub capacity: String,
    pub occupied_capacity: String,
    /// The free part, `capacity − occupied_capacity`, stated so a page subtracts nothing
    /// (lane exactness, part B5, `utils::assets::free_part`).
    pub free_capacity: String,
    pub lock: ScriptResponse,
    #[serde(rename = "type")]
    pub type_script: Option<ScriptResponse>,
    pub anatomy: CellAnatomy,
    pub data_hash: Option<String>,
    pub lock_name: Option<String>,
    /// The lock's hash type where its named pair is not the registry's
    /// reference for its code, written beside the name; `None` otherwise.
    pub lock_name_by: Option<String>,
    pub type_name: Option<String>,
    /// The type's hash type where its named pair is not the registry's
    /// reference for its code; `None` otherwise.
    pub type_name_by: Option<String>,
}

pub(crate) struct CanonicalCellVersion {
    pub response: CellVersion,
    pub tx_hash: Vec<u8>,
    pub cell: LiveCellInfo,
}

/// A version as its route states it: the cell, and what the transaction
/// that made it was for this item (polish lane M's fix round, READ-M M4: the
/// page worded each version from a comparison of two versions' fields, beside
/// a feed that names the same transaction from what the indexer recorded).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct VersionRow {
    #[serde(flatten)]
    cell: CellVersion,
    /// The item feed's own reading of the transaction that created this
    /// version (`itemContext`'s `itemId`, `action`, `protocolActions`,
    /// `ringRelink`, `actedOn`, `versionDiff`, one join:
    /// [`item_tx_context`]), and `neighbourActions`: for a `.bit`
    /// neighbour's row, that transaction's own `dotbit` actions.
    created_by: serde_json::Value,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CellVersionsResponse {
    data: Vec<VersionRow>,
    total: usize,
}

/// Every out point an item of `standard` ever had (its by-id rows), each
/// standard's from its own index.
pub(crate) fn item_outpoints(
    store: &CkbadgerStore,
    id: &[u8],
    standard: NftLifecycleStandard,
) -> anyhow::Result<Vec<(Vec<u8>, i16)>> {
    match standard {
        NftLifecycleStandard::MnftToken => store.list_mnft_token_outpoints_by_token_id(id),
        NftLifecycleStandard::DotBit => store.list_dotbit_account_outpoints_by_account_id(id),
        NftLifecycleStandard::BitCell => store.list_item_outpoints_by_id(ItemById::BitCell, id),
        NftLifecycleStandard::DidCkb => store.list_item_outpoints_by_id(ItemById::DidCkb, id),
        NftLifecycleStandard::DotCell => store.list_item_outpoints_by_id(ItemById::DotCell, id),
        NftLifecycleStandard::Spore => store.list_item_outpoints_by_id(ItemById::Spore, id),
    }
}

fn script(code: &[u8], hash_type: i16, args: &[u8]) -> anyhow::Result<ScriptResponse> {
    let byte = u8::try_from(hash_type).context("invalid script hash_type")?;
    let label = ckbadger_common::hash_type_label(byte)
        .ok_or_else(|| anyhow!("invalid script hash_type {hash_type}"))?;
    ensure!(code.len() == 32, "script code hash width {}", code.len());
    Ok(ScriptResponse {
        code_hash: format!("0x{}", hex::encode(code)),
        hash_type: label.to_string(),
        args: format!("0x{}", hex::encode(args)),
    })
}

pub(crate) fn canonical_version_at(
    state: &AppState,
    id: &[u8],
    tx_hash: &[u8],
    index: i16,
) -> anyhow::Result<CanonicalCellVersion> {
    let [version] = canonical_versions_at(state, id, &[(tx_hash.to_vec(), index)])?
        .try_into()
        .map_err(|_| anyhow!("one outpoint must give one canonical version"))?;
    Ok(version)
}

/// [`canonical_version_at`] for every outpoint of a response, in order: the
/// consuming transactions of the consumed ones are resolved from their
/// positions with one `tx_index` read for the whole slice.
pub(crate) fn canonical_versions_at(
    state: &AppState,
    id: &[u8],
    outpoints: &[(Vec<u8>, i16)],
) -> anyhow::Result<Vec<CanonicalCellVersion>> {
    let mut markers = Vec::with_capacity(outpoints.len());
    for (tx_hash, index) in outpoints {
        let index = *index;
        let context = format!(
            "item=0x{} outpoint=0x{}:{index}",
            hex::encode(id),
            hex::encode(tx_hash)
        );
        ensure!(tx_hash.len() == 32 && index >= 0, "invalid {context}");
        let live = state
            .store
            .get_cell(tx_hash, index, &state.append_only_store)
            .with_context(|| context.clone())?;
        let consumed = state
            .store
            .get_consumed_cell_info(tx_hash, index, &state.append_only_store)
            .with_context(|| context.clone())?;
        match (live, consumed) {
            (Some(_), Some(_)) => {
                return Err(anyhow!(
                    "both live and consumed canonical markers: {context}"
                ))
            }
            (None, None) => {
                return Err(anyhow!(
                    "item reverse index has no canonical marker: {context}"
                ))
            }
            (Some(live), None) => markers.push((context, Ok(live))),
            (None, Some(consumed)) => markers.push((context, Err(consumed))),
        }
    }
    let consumed: Vec<(&str, (i64, i32))> = markers
        .iter()
        .filter_map(|(context, marker)| {
            marker
                .as_ref()
                .err()
                .map(|c| (context.as_str(), c.consumer_position()))
        })
        .collect();
    let consumer_positions: Vec<(i64, i32)> =
        consumed.iter().map(|(_, position)| *position).collect();
    let mut consumers = state
        .store
        .consumer_tx_hashes_named(&consumer_positions, |i| {
            format!("consumed_cells row of {}", consumed[i].0)
        })?
        .into_iter();
    let mut names = crate::utils::ScriptNamer::new(&state.store);
    let mut versions = Vec::with_capacity(outpoints.len());
    for ((tx_hash, index), (context, marker)) in outpoints.iter().zip(markers) {
        let consumer = match &marker {
            Ok(_) => None,
            Err(_) => Some(
                consumers
                    .next()
                    .ok_or_else(|| anyhow!("consumer resolution came up short: {context}"))?,
            ),
        };
        versions.push(canonical_version_from_marker(
            state, &mut names, tx_hash, *index, &context, marker, consumer,
        )?);
    }
    Ok(versions)
}

#[allow(clippy::too_many_arguments)]
fn canonical_version_from_marker(
    state: &AppState,
    names: &mut crate::utils::ScriptNamer<'_>,
    tx_hash: &[u8],
    index: i16,
    context: &str,
    marker: Result<ckbadger_store::PositionedCellInfo, ckbadger_store::ConsumedCellInfo>,
    consumer: Option<[u8; 32]>,
) -> anyhow::Result<CanonicalCellVersion> {
    let context = context.to_string();
    let (cell, block, consumed_by_tx, consumed_at_block, consumer_location, is_live) =
        match (marker, consumer) {
            (Ok(c), None) => (c.cell, c.created_at_block, None, None, None, true),
            (Err(c), Some(consumer)) => {
                ensure!(
                    c.consumed_at_block >= c.created_at_block,
                    "consumer block before creation block: {context}"
                );
                let position = c.consumer_position();
                (
                    c.cell,
                    c.created_at_block,
                    Some(consumer),
                    Some(c.consumed_at_block),
                    Some(position),
                    false,
                )
            }
            _ => return Err(anyhow!("consumer resolution out of step: {context}")),
        };
    let (tx_block, tx_index, tx) = state
        .store
        .get_tx_by_hash(tx_hash)?
        .ok_or_else(|| anyhow!("creation missing canonical transaction: {context}"))?;
    ensure!(
        tx_block == block && index < tx.outputs_count,
        "creation location/output mismatch: {context}"
    );
    if let Some(consumer) = consumer_location {
        ensure!(
            consumer > (tx_block, tx_index),
            "invalid consumer order: {context}, creation={tx_block}:{tx_index}, consumer={}:{}",
            consumer.0,
            consumer.1
        );
    }
    // The payload stores no script hashes (they are derived from these
    // fields), so there is no stored hash to cross-check here.
    let lock = script(&cell.lock_code_hash, cell.lock_hash_type, &cell.lock_args)
        .with_context(|| format!("owner address script invalid: {context}"))?;
    // A decoded payload holds its whole type script or none.
    let type_script = cell
        .type_script()
        .map(|(code, hash_type, args)| script(code, hash_type, args))
        .transpose()
        .with_context(|| context.clone())?;
    let data_bytes = usize::try_from(cell.data_size)
        .with_context(|| format!("negative data length: {context}"))?;
    let lock_bytes = 33 + cell.lock_args.len();
    let type_bytes = cell.type_args.as_ref().map_or(0, |args| 33 + args.len());
    // Derived from the fields above, never stored: only the stored capacity
    // can disagree with it.
    let occupied = cell.occupied_capacity();
    // the one free part: an occupied part above the whole is the cell's fault, named
    let free = crate::utils::assets::free_part(i128::from(cell.capacity), i128::from(occupied))
        .map_err(|error| anyhow!("cell version: {error}: {context}"))?;
    // Every lock has an address; a lock that is no CKB script is an error
    // naming its lock hash (`encode_lock_address`).
    let owner_address = crate::utils::address::encode_lock_address(
        &cell.lock_script_hash(),
        &cell.lock_code_hash,
        cell.lock_hash_type,
        &cell.lock_args,
        &state.ckb_network,
    )?;
    let lock_name = names.name_stored(&cell.lock_code_hash, cell.lock_hash_type)?;
    let type_name = match (&cell.type_code_hash, cell.type_hash_type) {
        (Some(code), Some(hash_type)) => names.name_stored(code, hash_type)?,
        (None, None) => None,
        (code, hash_type) => anyhow::bail!(
            "cell 0x{}: partial type script code_hash={:?} hash_type={:?}",
            hex::encode(tx_hash),
            code.as_ref().map(hex::encode),
            hash_type
        ),
    };
    Ok(CanonicalCellVersion {
        response: CellVersion {
            tx_hash: format!("0x{}", hex::encode(tx_hash)),
            output_index: index,
            block_number: block,
            tx_index,
            timestamp: tx.timestamp.to_string(),
            is_live,
            consumed_by_tx: consumed_by_tx
                .as_ref()
                .map(|h| format!("0x{}", hex::encode(h))),
            consumed_at_block,
            owner_lock_hash: format!("0x{}", hex::encode(cell.lock_script_hash())),
            owner_address,
            capacity: cell.capacity.to_string(),
            occupied_capacity: occupied.to_string(),
            free_capacity: free.to_string(),
            lock,
            type_script,
            anatomy: CellAnatomy {
                capacity_bytes: 8,
                lock_bytes,
                type_bytes,
                data_bytes,
            },
            data_hash: cell
                .script_data_hash()
                .map(|h| format!("0x{}", hex::encode(h))),
            // Each script named by the code its pair runs, the one rule
            // (`utils::ScriptNamer`).
            lock_name_by: lock_name.as_ref().and_then(|name| name.by()),
            lock_name: lock_name.map(|name| name.name),
            type_name_by: type_name.as_ref().and_then(|name| name.by()),
            type_name: type_name.map(|name| name.name),
        },
        tx_hash: tx_hash.to_vec(),
        cell,
    })
}

pub(crate) fn canonical_versions(
    state: &AppState,
    id: &[u8],
    standard: NftLifecycleStandard,
) -> anyhow::Result<Vec<CanonicalCellVersion>> {
    let mut outpoints = Vec::new();
    for (tx_hash, index) in item_outpoints(&state.store, id, standard)? {
        let context = format!(
            "item=0x{} outpoint=0x{}:{index}",
            hex::encode(id),
            hex::encode(&tx_hash)
        );
        ensure!(tx_hash.len() == 32 && index >= 0, "invalid {context}");
        let forward = match standard {
            NftLifecycleStandard::MnftToken => {
                state.store.get_mnft_token_id_by_outpoint(&tx_hash, index)?
            }
            NftLifecycleStandard::DotBit => state
                .store
                .get_dotbit_account_id_by_outpoint(&tx_hash, index)?,
            _ => state.store.get_spore_id_by_outpoint(&tx_hash, index)?,
        };
        ensure!(
            forward.as_deref() == Some(id),
            "item reverse history disagrees with forward outpoint index: {context}"
        );
        outpoints.push((tx_hash, index));
    }
    let mut versions = canonical_versions_at(state, id, &outpoints)?;
    versions.sort_by_key(|v| {
        (
            v.response.block_number,
            v.response.tx_index,
            v.response.output_index,
        )
    });
    // One live cell an item, but where an id can have two
    // ([`several_live_cells_an_id`]): an m-NFT token's (re-sync round C,
    // round 2, R1: the token binary under its registered data-hash pair
    // beside the `type` pair in one transaction; two class cells of one class
    // id each issuing it), and since lane "protocol drift", S, a did:ckb
    // item's, a `.bit Cell`'s and a `.bit` account's, whose one live cell an
    // id is a rule of a contract its Type ID can replace; each such cell is a
    // live version of the item. A Spore's id is unique where its data-hash
    // binary runs; what both sync paths write for a `.cell` name's second
    // live cell is lane S's STOP, not settled, and this answer pins nothing
    // about it.
    ensure!(
        several_live_cells_an_id(standard)
            || versions.iter().filter(|v| v.response.is_live).count() <= 1,
        "multiple live item cells: item=0x{}",
        hex::encode(id)
    );
    Ok(versions)
}

pub(crate) fn parse_item_id(
    raw: &str,
    standard: NftLifecycleStandard,
) -> Result<Vec<u8>, crate::response::ApiRouteError> {
    match standard {
        NftLifecycleStandard::DotCell => {
            super::identities::decode_dotcell_item_ref(raw).map(|id| id.to_vec())
        }
        NftLifecycleStandard::MnftToken => super::assets::decode_mnft_token_id(raw),
        _ => parse_asset_id_max32(raw, "item ID"),
    }
}
/// Whether an id of `standard` can have two live readable cells on a valid
/// chain while the index keeps ONE row for it: the m-NFT token's (re-sync
/// round C, round 2, R1), and since lane "protocol drift", S, did:ckb's, the
/// `.bit Cell`'s and the `.bit` AccountCell's, whose "one live cell an id"
/// is a rule of a contract a Type ID references and its holder can replace
/// (both sync paths write the second cell, and each consume of one). A Spore
/// (a data-hash binary whose source refuses it: the store contradicting
/// itself) and a `.cell` name (lane S's STOP: what both paths write for its
/// second live cell is not settled) are one live cell an id here. The one
/// list of those standards: the live cell an item answers is the one created
/// last for each of them (`assets::get_live_item_outpoints_by_ids`; round 2
/// after the gate, N1), and an address's cells hold each of them to its row
/// as the token's (`address_holdings`).
pub(crate) fn several_live_cells_an_id(standard: NftLifecycleStandard) -> bool {
    match standard {
        NftLifecycleStandard::MnftToken
        | NftLifecycleStandard::BitCell
        | NftLifecycleStandard::DidCkb
        | NftLifecycleStandard::DotBit => true,
        NftLifecycleStandard::Spore | NftLifecycleStandard::DotCell => false,
    }
}

/// An item's canonical cell versions, held to its row: a live item has a
/// live cell its owner holds, a gone one none. A frozen item (its row
/// carries the unread mark: the last state the read read, live) has no live
/// cell the read reads (`utils::unread::reads_live`): its last readable cell
/// is spent and the chain's is one the read refused. An id of a standard
/// whose ids can have two live cells ([`several_live_cells_an_id`]) is held
/// to its row as the m-NFT token always was: a live row's owner holds one of
/// its live cells, and a row not live (or frozen) may stand beside one.
pub(crate) fn checked_versions(
    state: &AppState,
    id: &[u8],
    standard: NftLifecycleStandard,
) -> Result<Vec<CanonicalCellVersion>, crate::response::ApiRouteError> {
    let (expected_live, expected_owner) = match standard {
        NftLifecycleStandard::Spore | NftLifecycleStandard::MnftToken => {
            let object = if matches!(standard, NftLifecycleStandard::Spore) {
                state.store.get_spore(id)
            } else {
                state.store.get_mnft(id)
            }
            .map_err(|e| ApiError::internal(e.to_string()))?
            .ok_or_else(|| ApiError::not_found("Object not found"))?;
            let expected = if matches!(standard, NftLifecycleStandard::Spore) {
                ObjectStandard::Spore
            } else {
                ObjectStandard::MnftToken
            };
            if object.standard != expected {
                return Err(ApiError::bad_request("Item standard mismatch"));
            }
            (
                crate::utils::unread::reads_live(object.is_live, object.unread.as_ref()),
                object.owner_lock_hash,
            )
        }
        _ => {
            // The route's standard's item of the id (`identity_data` is keyed
            // by the standard and the id): an id only another standard holds
            // is not found here.
            let expected = match standard {
                NftLifecycleStandard::DotBit => IdentityStandard::DotBit,
                NftLifecycleStandard::DidCkb => IdentityStandard::DidCkb,
                NftLifecycleStandard::BitCell => IdentityStandard::BitCell,
                NftLifecycleStandard::DotCell => IdentityStandard::DotCell,
                _ => unreachable!(),
            };
            let entry = state
                .store
                .get_identity(expected, id)
                .map_err(|e| ApiError::internal(e.to_string()))?
                .ok_or_else(|| ApiError::not_found("Identity not found"))?;
            (
                crate::utils::unread::reads_live(entry.is_live, entry.unread.as_ref()),
                entry.owner_lock_hash,
            )
        }
    };
    let data = canonical_versions(state, id, standard)
        .map_err(|e| ApiError::internal(format!("{e:#}")))?;
    if data.is_empty() {
        return Err(ApiError::internal(format!(
            "item missing canonical history: 0x{}",
            hex::encode(id)
        )));
    }
    if several_live_cells_an_id(standard) {
        // ONE row an id, though the id can have two live cells: the row is
        // its last event's. A creation over a live row rewrites it with the
        // new cell's owner; a consumption makes it not live while the other
        // cell of the id may still live; a freeze marks it while the other
        // may still live. So a live row's owner is a live version's, and a
        // row not live, or frozen, may stand beside a live version.
        if expected_live
            && !data.iter().any(|v| {
                v.response.is_live
                    && Some(v.cell.lock_script_hash().as_slice()) == expected_owner.as_deref()
            })
        {
            return Err(ApiError::internal(format!(
                "item current owner disagrees with every live canonical cell: 0x{}",
                hex::encode(id)
            )));
        }
        return Ok(data);
    }
    if expected_live && !matches!(standard, NftLifecycleStandard::DotCell) {
        let actual = data
            .iter()
            .find(|v| v.response.is_live)
            .map(|v| v.cell.lock_script_hash());
        if actual.as_ref().map(|hash| hash.as_slice()) != expected_owner.as_deref() {
            return Err(ApiError::internal(format!(
                "item current owner disagrees with canonical cell: 0x{}",
                hex::encode(id)
            )));
        }
    }
    if data.iter().any(|v| v.response.is_live) != expected_live {
        return Err(ApiError::internal(format!(
            "item live state disagrees with canonical versions: 0x{}",
            hex::encode(id)
        )));
    }
    Ok(data)
}
/// What one lifecycle transaction was for an item, as its feed row and its
/// versions both state it (one join): the versions it created and consumed,
/// one each, the one created last (block, transaction index, output index:
/// rule M, re-sync round E, round 4, J1; an id of a standard that can have
/// several cells, [`several_live_cells_an_id`], can have two made or spent by
/// one transaction, every other item one an id, so a second is the store
/// contradicting itself), and the context: `itemId`, `action`, `protocolActions`,
/// `ringRelink`, `actedOn` (the lifecycle computation's, never re-derived) and
/// `versionDiff` (the two versions the transaction moves between; a mint or a
/// burn has one, so none).
pub(super) fn item_tx_context<'a>(
    state: &AppState,
    standard: NftLifecycleStandard,
    id: &[u8],
    versions: &'a [CanonicalCellVersion],
    meaning: &super::assets::NftLifecycleRow,
    hash: &str,
) -> Result<
    (
        Option<&'a CanonicalCellVersion>,
        Option<&'a CanonicalCellVersion>,
        serde_json::Value,
    ),
    crate::response::ApiRouteError,
> {
    let created: Vec<_> = versions
        .iter()
        .filter(|v| v.response.tx_hash == hash)
        .collect();
    let consumed: Vec<_> = versions
        .iter()
        .filter(|v| v.response.consumed_by_tx.as_deref() == Some(hash))
        .collect();
    // An id that can have two live cells ([`several_live_cells_an_id`], the
    // one list: the token's rule since round 3 after the gate, A3) can have
    // two made, or two spent, by one transaction.
    let several = several_live_cells_an_id(standard);
    if !several && (created.len() > 1 || consumed.len() > 1) {
        return Err(ApiError::internal(format!(
            "item=0x{} transaction={hash} has multiple item cell versions",
            hex::encode(id)
        )));
    }
    let last = |of: &[&'a CanonicalCellVersion]| {
        of.iter().copied().max_by_key(|v| {
            (
                v.response.block_number,
                v.response.tx_index,
                v.response.output_index,
            )
        })
    };
    let (created, consumed) = (last(&created), last(&consumed));
    let version_diff = match (consumed, created) {
        (Some(old), Some(new)) => Some(
            super::asset_protocol::version_diff(state, standard, old, new).map_err(|e| {
                ApiError::internal(format!(
                    "item=0x{} transaction={hash}: {e:#}",
                    hex::encode(id)
                ))
            })?,
        ),
        _ => None,
    };
    Ok((
        created,
        consumed,
        serde_json::json!({
            "itemId": format!("0x{}", hex::encode(id)),
            "action": meaning.action,
            "protocolActions": meaning.protocol_actions,
            "ringRelink": meaning.ring_relink,
            "actedOn": meaning.acted_on,
            "versionDiff": version_diff,
        }),
    ))
}

/// An item's versions as the versions route states them, in their order: each cell and what made it (fix round,
/// READ-M M4), the context [`item_tx_context`] reads for the lifecycle
/// transaction that created it, and `neighbourActions`. A version no recorded
/// lifecycle transaction created is the store contradicting itself.
fn version_rows(
    state: &Arc<AppState>,
    id: &[u8],
    standard: NftLifecycleStandard,
    versions: &[CanonicalCellVersion],
) -> Result<Vec<VersionRow>, crate::response::ApiRouteError> {
    let lifecycle = super::assets::collect_nft_item_lifecycle_actions(state, id, standard)?;
    let by_tx: std::collections::HashMap<String, &super::assets::NftLifecycleRow> = lifecycle
        .iter()
        .map(|row| (format!("0x{}", hex::encode(&row.tx_hash)), row))
        .collect();
    versions
        .iter()
        .map(|version| {
            let hash = version.response.tx_hash.as_str();
            let meaning = by_tx.get(hash).ok_or_else(|| {
                ApiError::internal(format!(
                    "item=0x{} version {hash}:{} was made by no lifecycle transaction",
                    hex::encode(id),
                    version.response.output_index
                ))
            })?;
            let (_, _, mut created_by) =
                item_tx_context(state, standard, id, versions, meaning, hash)?;
            created_by["neighbourActions"] = serde_json::json!(meaning.neighbour_actions);
            Ok(VersionRow {
                cell: version.response.clone(),
                created_by,
            })
        })
        .collect()
}

async fn history(
    state: Arc<AppState>,
    raw: String,
    standard: NftLifecycleStandard,
) -> ApiResult<CellVersionsResponse> {
    let id = parse_item_id(&raw, standard)?;
    let data = tokio::task::spawn_blocking(
        move || -> Result<Vec<VersionRow>, crate::response::ApiRouteError> {
            let versions = checked_versions(&state, &id, standard)?;
            version_rows(&state, &id, standard, &versions)
        },
    )
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;
    ok(CellVersionsResponse {
        total: data.len(),
        data,
    })
}

macro_rules! history_handler {
    ($name:ident,$standard:ident) => {
        async fn $name(
            State(state): State<Arc<AppState>>,
            Path(id): Path<String>,
        ) -> ApiResult<CellVersionsResponse> {
            history(state, id, NftLifecycleStandard::$standard).await
        }
    };
}
history_handler!(spore, Spore);
history_handler!(mnft, MnftToken);
history_handler!(dotbit, DotBit);
history_handler!(did, DidCkb);
history_handler!(bit_cell, BitCell);
history_handler!(dotcell, DotCell);
macro_rules! protocol_handler {
    ($name:ident,$standard:ident) => {
        async fn $name(
            State(state): State<Arc<AppState>>,
            Path(id): Path<String>,
        ) -> ApiResult<super::asset_protocol::ProtocolResponse> {
            tokio::task::spawn_blocking(move || {
                super::asset_protocol::protocol(&state, &id, NftLifecycleStandard::$standard)
            })
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
        }
    };
}
protocol_handler!(spore_protocol, Spore);
protocol_handler!(mnft_protocol, MnftToken);
protocol_handler!(dotbit_protocol, DotBit);
protocol_handler!(did_protocol, DidCkb);
protocol_handler!(bit_cell_protocol, BitCell);
protocol_handler!(dotcell_protocol, DotCell);

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/spore/clusters/{cluster_id}/protocol",
            get(super::asset_protocol::cluster_protocol),
        )
        .route(
            "/assets/identities/did/pds",
            get(super::asset_protocol::pds_groups),
        )
        .route("/spore/objects/{spore_id}/protocol", get(spore_protocol))
        .route(
            "/assets/objects/items/{object_id}/protocol",
            get(mnft_protocol),
        )
        .route(
            "/assets/identities/dotbit/items/{identity_id}/protocol",
            get(dotbit_protocol),
        )
        .route(
            "/assets/identities/did/items/{identity_id}/protocol",
            get(did_protocol),
        )
        .route(
            "/assets/identities/bit-cell/items/{identity_id}/protocol",
            get(bit_cell_protocol),
        )
        .route(
            "/assets/identities/dotcell/items/{id_or_name}/protocol",
            get(dotcell_protocol),
        )
        .route("/spore/objects/{spore_id}/cell-versions", get(spore))
        .route("/assets/objects/items/{object_id}/cell-versions", get(mnft))
        .route(
            "/assets/identities/dotbit/items/{identity_id}/cell-versions",
            get(dotbit),
        )
        .route(
            "/assets/identities/did/items/{identity_id}/cell-versions",
            get(did),
        )
        .route(
            "/assets/identities/bit-cell/items/{identity_id}/cell-versions",
            get(bit_cell),
        )
        .route(
            "/assets/identities/dotcell/items/{id_or_name}/cell-versions",
            get(dotcell),
        )
}

/// One proof path for a current unique type-script instance. The domain type
/// index establishes candidate membership; markers, transaction location and
/// immutable script fields must all agree before returning the Cell.
pub(crate) fn canonical_live_type_version(
    state: &AppState,
    type_hash: &[u8],
) -> anyhow::Result<Option<CanonicalCellVersion>> {
    ensure!(
        type_hash.len() == 32,
        "live type reference hash width {}",
        type_hash.len()
    );
    let mut found = None;
    for row in state
        .store
        .prefix_iterator_cf(state.store.cf_cell_by_type(), type_hash)
    {
        let (key, value) = row?;
        if !key.starts_with(type_hash) {
            break;
        }
        ensure!(
            key.len() == 74 && value.is_empty(),
            "malformed live type index: reference=0x{} key=0x{}",
            hex::encode(type_hash),
            hex::encode(&key)
        );
        let block = i64::from_be_bytes(key[32..40].try_into()?);
        let (tx, index) = ckbadger_store::keys::decode_outpoint(&key[40..]);
        let version = canonical_version_at(state, type_hash, &tx, index)?;
        ensure!(
            version.response.is_live
                && version.response.block_number == block
                && version
                    .cell
                    .type_script_hash()
                    .is_some_and(|hash| hash.as_slice() == type_hash),
            "live type index disagrees with canonical cell: reference=0x{} outpoint=0x{}:{index}",
            hex::encode(type_hash),
            hex::encode(tx)
        );
        ensure!(
            found.is_none(),
            "multiple live cells for unique type reference=0x{}",
            hex::encode(type_hash)
        );
        found = Some(version);
    }
    Ok(found)
}

/// Cluster metadata has no item reverse index. Current physical existence is
/// instead proved by the canonical live type-instance index, across every
/// Cluster deployment recognized by the same registry as the owning parser.
pub(crate) fn cluster_current(
    network: ckbadger_indexer::parser::registry::Network,
    state: &AppState,
    id: &[u8],
) -> anyhow::Result<Option<CanonicalCellVersion>> {
    use ckbadger_indexer::parser::registry::{ProtocolScript, PROTOCOL_REGISTRY};
    let mut found = None;
    // Every pair a Cluster deployment runs at (the registry's own pairs).
    for ((code, hash_type), _) in PROTOCOL_REGISTRY
        .protocol_pairs_on(network)
        .filter(|(_, kind)| *kind == ProtocolScript::Cluster)
    {
        {
            let type_hash = crate::utils::address::compute_script_hash(code, hash_type, id);
            if let Some(version) = canonical_live_type_version(state, &type_hash)
                .with_context(|| format!("cluster=0x{}", hex::encode(id)))?
            {
                ensure!(
                    found.is_none(),
                    "multiple live cluster cells: cluster=0x{}",
                    hex::encode(id)
                );
                found = Some(version);
            }
        }
    }
    Ok(found)
}
