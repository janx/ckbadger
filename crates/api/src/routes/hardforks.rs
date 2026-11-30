use axum::{
    extract::{Query, State},
    routing::get,
    Router,
};
use ckbadger_common::{hardforks_for_network, normalize_network};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use crate::consensus::{load_hardfork_features, HardforkFeature};
use crate::response::{ok, ApiError, ApiResult, ApiRouteError};
use crate::routes::scripts::first_code_cell_deployment;
use crate::utils::hash_type_to_string;
use crate::utils::script_resolution::{
    observed_type_id_references_from_versions, reference_form_member_version_with_lineage,
};
use crate::utils::type_id_entries::{type_id_entry_cells, EntryCandidate};
use crate::AppState;
use ckbadger_store::ReferenceCode;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Debug, Deserialize)]
pub struct HardforksQuery {
    pub network: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardforkResourceResponse {
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardforkEventResponse {
    pub id: String,
    pub name: String,
    pub short_name: String,
    pub edition_year: i32,
    pub activation_epoch: i64,
    pub activation_date: String,
    pub activation_block: Option<i64>,
    pub status: String,
    pub summary: String,
    pub resources: Vec<HardforkResourceResponse>,
}

/// The hardfork events at the indexed tip (`/hardforks/events`, and the head
/// of `/hardforks`): what a page that marks the editions needs, read by
/// [`hardfork_events`] alone, so a page that needs the events pays for them
/// and fails with them only (polish lane H3, fix round 2, READ-H3-2 R3).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardforkEventsResponse {
    pub network: String,
    pub tip_epoch: i64,
    pub tip_block: i64,
    pub events: Vec<HardforkEventResponse>,
    pub consensus_features: Vec<HardforkFeature>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardforkTimelineResponse {
    /// `network`, `tipEpoch`, `tipBlock`, `events`, `consensusFeatures`: the
    /// events' answer, the same computation (`/hardforks/events`).
    #[serde(flatten)]
    pub head: HardforkEventsResponse,
    /// Header timestamp (ms) of the genesis block — the clock
    /// `scriptDeployments[].timestampMs` uses; `null` while the store has no
    /// indexed header (R-10, the timeline's left end).
    pub genesis_timestamp_ms: Option<i64>,
    /// Header timestamp (ms) of the indexed tip block `tipBlock`; `null`
    /// while the store has no indexed header (R-10, the timeline's right end).
    pub tip_timestamp_ms: Option<i64>,
    pub script_deployments: Vec<ScriptDeploymentMarkerResponse>,
    /// One lane per reference `hash_type`, in VM order: `type`, `data1`,
    /// `data2`, `data` (CH-41).
    pub hash_type_lanes: Vec<HashTypeLaneResponse>,
    /// Today's use of the known versions at `tipBlock`, one entry a hash type
    /// in lane order ([`live_use`]): a present-tense fact the page says beside
    /// the lanes, never drawn on them (polish lane H3, (c)).
    pub live_use: Vec<LiveUseResponse>,
    /// What cells have ever done, per data hash type in lane order (`data1`,
    /// `data2`, `data`): the known versions some cell, live or spent, has
    /// referenced with it ([`referenced_ever`]). The fact a card's "yet" may
    /// stand on (polish lane H3, fix round, READ-H3 H2).
    pub referenced_ever: Vec<ReferencedEverResponse>,
}

/// The known versions some cell has ever referenced with one data hash type.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferencedEverResponse {
    pub hash_type: &'static str,
    pub known_versions: i64,
}

/// Per data hash type, the known versions some cell, live or spent, has
/// referenced with it: a data form names its own binary, so the form
/// (version, hash type) is the version referenced that way, and its persisted
/// per-form counter (`script_reference_info`) counts every cell ever created
/// with it as lock or type (consumption leaves it; a rolled-back block takes
/// its cells back, the CF is journaled). Exact, history, one point read a
/// known version and hash type.
fn referenced_ever(
    store: &ckbadger_store::CkbadgerStore,
    versions: &[(Vec<u8>, ckbadger_store::ScriptVersionInfo)],
) -> anyhow::Result<Vec<ReferencedEverResponse>> {
    HASH_TYPE_LANES
        .iter()
        .filter(|hash_type| **hash_type != 1)
        .map(|hash_type| {
            let mut known_versions = 0i64;
            for (version, info) in versions {
                if info.family_id.is_none() {
                    continue;
                }
                let Some(counter) = store.get_script_reference_info(*hash_type, version)? else {
                    continue; // no cell ever referenced it so
                };
                anyhow::ensure!(
                    counter.lock_cells_count >= 0 && counter.type_cells_count >= 0,
                    "negative cell counter: hash_type={hash_type} reference=0x{} lock={} type={}",
                    hex::encode(version),
                    counter.lock_cells_count,
                    counter.type_cells_count
                );
                if counter.lock_cells_count > 0 || counter.type_cells_count > 0 {
                    known_versions = known_versions
                        .checked_add(1)
                        .ok_or_else(|| anyhow::anyhow!("referenced version count overflow"))?;
                }
            }
            Ok(ReferencedEverResponse {
                hash_type: hash_type_to_string(*hash_type)
                    .ok_or_else(|| anyhow::anyhow!("hash type lane {hash_type} has no label"))?,
                known_versions,
            })
        })
        .collect()
}

/// What live cells run of the known script versions with one `hash_type`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveUseResponse {
    pub hash_type: &'static str,
    /// Known versions (the registry's, with a family) some live cell runs with
    /// this hash type: an observed reference form of it with a live cell runs
    /// exactly that version.
    pub known_versions: i64,
    /// Observed reference forms of this hash type with a live cell whose live
    /// code cells hold several binaries, a known version among them: each runs
    /// whichever a spender puts in the cell deps, no one version, so it is
    /// counted here and no version is counted for it.
    pub several_references: i64,
}

/// What live cells run of the known script versions, by hash type, at the
/// response's tip (polish lane H3, (c); the computation lane O's reverted
/// `liveHashTypes` made, kept to the counts the page's sentence says). Every
/// observed reference form with a live cell (its per-form counter,
/// `script_reference_info`) is resolved to what it runs now by the one
/// resolver ([`reference_form_member_version_with_lineage`]: a data form its
/// own hash where a code cell carries it or it is a known version, a type form
/// its Type ID's binding or its live code cells' binary). A form that runs one
/// known version counts that version under its hash type; one that runs
/// several, a known one among them, is counted apart; one that runs none
/// (retired, or code no cell carries) counts nowhere. No deployment marker
/// carries any of it: today's use is not drawn on a lane of history.
fn live_use(
    store: &ckbadger_store::CkbadgerStore,
    versions: &[(Vec<u8>, ckbadger_store::ScriptVersionInfo)],
) -> anyhow::Result<Vec<LiveUseResponse>> {
    let known: HashSet<&[u8]> = versions
        .iter()
        .filter(|(_, info)| info.family_id.is_some())
        .map(|(hash, _)| hash.as_slice())
        .collect();
    let observed_type_ids = observed_type_id_references_from_versions(versions);
    let mut run: HashMap<u8, HashSet<Vec<u8>>> = HASH_TYPE_LANES
        .iter()
        .map(|lane| (*lane, HashSet::new()))
        .collect();
    let mut several: HashMap<u8, i64> = HASH_TYPE_LANES.iter().map(|lane| (*lane, 0)).collect();
    for ((reference, hash_type), info) in store.list_script_reference_infos()? {
        anyhow::ensure!(
            info.lock_live_cells_count >= 0 && info.type_live_cells_count >= 0,
            "negative live reference counter: hash_type={hash_type} reference=0x{} lock={} type={}",
            hex::encode(&reference),
            info.lock_live_cells_count,
            info.type_live_cells_count
        );
        if info.lock_live_cells_count == 0 && info.type_live_cells_count == 0 {
            continue;
        }
        anyhow::ensure!(
            HASH_TYPE_LANES.contains(&hash_type),
            "reference 0x{} is counted under hash_type {hash_type}, which no lane holds",
            hex::encode(&reference)
        );
        match reference_form_member_version_with_lineage(
            store,
            hash_type,
            &reference,
            &|hash| known.contains(hash),
            Some(observed_type_ids.contains(&reference)),
        )? {
            ReferenceCode::One(version) => {
                if known.contains(version.as_slice()) {
                    run.get_mut(&hash_type)
                        .ok_or_else(|| anyhow::anyhow!("no lane for hash_type {hash_type}"))?
                        .insert(version);
                }
            }
            ReferenceCode::Several(binaries) => {
                if binaries
                    .iter()
                    .any(|binary| known.contains(binary.as_slice()))
                {
                    let count = several
                        .get_mut(&hash_type)
                        .ok_or_else(|| anyhow::anyhow!("no lane for hash_type {hash_type}"))?;
                    *count = count.checked_add(1).ok_or_else(|| {
                        anyhow::anyhow!("several-binary reference count overflow")
                    })?;
                }
            }
            ReferenceCode::None => {}
        }
    }
    HASH_TYPE_LANES
        .iter()
        .map(|hash_type| {
            Ok(LiveUseResponse {
                hash_type: hash_type_to_string(*hash_type)
                    .ok_or_else(|| anyhow::anyhow!("hash type lane {hash_type} has no label"))?,
                known_versions: i64::try_from(run[hash_type].len())?,
                several_references: several[hash_type],
            })
        })
        .collect()
}

/// The known script versions of one `hash_type` lane.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HashTypeLaneResponse {
    pub hash_type: &'static str,
    /// `type`: the known versions ever bound to a Type ID (each with a
    /// non-empty `typeIdBindings`, a chain fact). A data hash type: the
    /// known versions with at least one registered reference form of it (the
    /// registry's declaration), deployed or not: a version never deployed, or
    /// deployed before the hash type's edition, is counted and has no dot on
    /// the lane (READ-H3-2 R7).
    pub known_versions: i64,
    /// Live references, exact decimal: the locks and types of live cells that
    /// name one of the lane's forms, each counted (a cell whose lock and type
    /// both name forms of the set counts twice, one form or two; polish lane
    /// H3, fix round 2, READ-H3-2 R2): on `type` the Type IDs the versions
    /// were bound to (whatever code each holds at the tip, if any), on a data
    /// hash type the registry's forms.
    pub live_references: String,
}

/// The lanes in VM order: `type` (resolved by type id), then the
/// data-hash forms by the CKB-VM version they run on.
const HASH_TYPE_LANES: [u8; 4] = [1, 2, 4, 0];

/// Count, per `hash_type`, the known versions of its lane and the live
/// references of their forms, both of one set (polish lane H3, fix rounds,
/// READ-H3 H4, READ-H3-2 R7): on `type` the known versions bound to a Type
/// ID (`type_id_deployments`, the chain's record) and the live references
/// naming the Type IDs they were bound to, whatever code each holds at the
/// tip; on a data lane the known versions the registry pins with that hash
/// type and the live references of those forms. A form's live references are
/// its persisted per-form counters, lock and type added (a cell naming forms
/// of the set as both lock and type counts twice); a form with no counter row
/// was never used on chain and contributes none.
fn hash_type_lanes(
    store: &ckbadger_store::CkbadgerStore,
    versions: &[(Vec<u8>, ckbadger_store::ScriptVersionInfo)],
) -> anyhow::Result<Vec<HashTypeLaneResponse>> {
    let mut lanes = Vec::with_capacity(HASH_TYPE_LANES.len());
    for hash_type in HASH_TYPE_LANES {
        let mut known_versions = 0i64;
        let mut forms = std::collections::BTreeSet::new();
        for (version_hash, info) in versions {
            if info.family_id.is_none() {
                continue;
            }
            // the forms of the lane's set (polish lane H3, fix rounds, H4,
            // R7): on `type` the Type IDs the version was bound to, on a data
            // lane the registry's forms of that hash type, deployed or not
            if hash_type == 1 {
                for (reference, _) in &info.type_id_deployments {
                    forms.insert(reference.clone());
                }
            } else {
                for (reference, form_type) in &info.registered_references {
                    if *form_type == hash_type {
                        forms.insert(reference.clone());
                    }
                }
            }
            let on_lane = if hash_type == 1 {
                !info.type_id_deployments.is_empty()
            } else {
                info.registered_references
                    .iter()
                    .any(|(_, form_type)| *form_type == hash_type)
            };
            if on_lane {
                known_versions = known_versions.checked_add(1).ok_or_else(|| {
                    anyhow::anyhow!(
                        "known version count overflow at 0x{}",
                        hex::encode(version_hash)
                    )
                })?;
            }
        }
        let mut live_references = 0i128;
        for reference in &forms {
            let Some(counter) = store.get_script_reference_info(hash_type, reference)? else {
                continue; // never referenced on chain
            };
            anyhow::ensure!(
                counter.lock_live_cells_count >= 0 && counter.type_live_cells_count >= 0,
                "negative live reference counter: hash_type={hash_type} reference=0x{} lock={} type={}",
                hex::encode(reference),
                counter.lock_live_cells_count,
                counter.type_live_cells_count
            );
            live_references = live_references
                .checked_add(i128::from(counter.lock_live_cells_count))
                .and_then(|sum| sum.checked_add(i128::from(counter.type_live_cells_count)))
                .ok_or_else(|| anyhow::anyhow!("live reference count overflow"))?;
        }
        lanes.push(HashTypeLaneResponse {
            hash_type: ckbadger_common::hash_type_label(hash_type)
                .ok_or_else(|| anyhow::anyhow!("no label for hash_type {hash_type}"))?,
            known_versions,
            live_references: live_references.to_string(),
        });
    }
    Ok(lanes)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptDeploymentMarkerResponse {
    pub family_name: String,
    pub version_name: String,
    pub version_hash: String,
    pub code_cell_tx_hash: String,
    pub tx_index: i32,
    pub code_cell_output_index: i16,
    pub block_number: i64,
    pub timestamp_ms: i64,
    pub epoch_number: i64,
    /// The hash types the version is registered under (its registered
    /// reference forms), in lane order `type`, `data1`, `data2`, `data`. The
    /// data lanes of `hashTypeLanes` it belongs to; the `type` lane reads
    /// `typeIdBindings` instead.
    pub hash_types: Vec<&'static str>,
    /// Every binding of the version to a Type ID, in chain order: each code
    /// cell where a Type ID STARTS running the version (its first code, a
    /// change, or a return to it), read from the store's `type_id_deployments`
    /// (written by the indexer and undone with its block) by the rule of
    /// [`type_id_bindings`]; a same-code re-creation is none. A version bound
    /// twice has two, also in one block (a change and a return there); one
    /// never bound has none.
    pub type_id_bindings: Vec<TypeIdBindingResponse>,
}

/// One binding of a known version to a Type ID: the code cell holding the
/// version, created under the Type ID, where the Type ID starts running it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeIdBindingResponse {
    /// The Type ID's reference: the hash of the code cell's type script, the
    /// code hash a script names with hash type `type`.
    pub type_id_hash: String,
    pub block_number: i64,
    /// The block's header time (ms), the clock of `timestampMs` above.
    pub timestamp_ms: i64,
    pub epoch_number: i64,
    /// The transaction that created the binding's code cell, its index in
    /// the block, and the cell's output index: the very cell where the Type
    /// ID starts running the version (a block can hold two bindings of one
    /// version under one Type ID, each its own cell).
    pub tx_hash: String,
    pub tx_index: i32,
    pub output_index: i16,
    /// Whether the registry names this Type ID for the version's family (a
    /// registered `type` form of one of the family's versions). Anyone may
    /// bind a copy of a known binary to a Type ID of their own: such a
    /// binding is the chain's fact too, and this says it is not the script's
    /// own deployment (fix round, READ-H3 H7).
    pub registered_for_family: bool,
}

/// One code cell of a version in the code index: its out point and its place
/// (the creating transaction's index in its block).
struct CodeCellInBlock {
    tx_hash: Vec<u8>,
    output_index: i16,
    place: ckbadger_store::CodeCellPlace,
}

/// The code cells of `version_hash` created in `block`, from the code index
/// (`cell_by_data_hash`, keyed binary(32) + block(8 BE) + out point(34), its
/// value the place): one seek to the block's rows. A row of another width is
/// refused, naming it.
fn code_cells_in_block(
    store: &ckbadger_store::CkbadgerStore,
    version_hash: &[u8],
    block: i64,
) -> anyhow::Result<Vec<CodeCellInBlock>> {
    let mut prefix = version_hash.to_vec();
    prefix.extend_from_slice(&block.to_be_bytes());
    let mut rows = Vec::new();
    for item in store.iterator_cf(
        store.cf_cell_by_data_hash(),
        rocksdb::IteratorMode::From(&prefix, rocksdb::Direction::Forward),
    ) {
        let (key, value) = item.map_err(|e| {
            anyhow::anyhow!(
                "failed to read cell_by_data_hash at version 0x{} block {block}: {e}",
                hex::encode(version_hash)
            )
        })?;
        if !key.starts_with(&prefix) {
            break;
        }
        anyhow::ensure!(
            key.len() == 74,
            "cell_by_data_hash key 0x{} is {} bytes, expected 74",
            hex::encode(&key),
            key.len()
        );
        let (tx_hash, output_index) = ckbadger_store::keys::decode_outpoint(&key[40..74]);
        rows.push(CodeCellInBlock {
            tx_hash,
            output_index,
            place: ckbadger_store::CodeCellPlace::decode(&key, &value)?,
        });
    }
    Ok(rows)
}

/// The code cells of each (version, block) asked, by that pair.
type CandidatesByBlock = HashMap<(Vec<u8>, i64), Vec<EntryCandidate>>;

/// Every code cell of each (version, block) asked, as the Type ID entry
/// reading reads it: the code index's rows at that block (one seek each) and
/// each row's cell payload, for its type script (one batched read in the
/// append-only store for all of them). A row whose cell the append-only store
/// does not hold is refused, naming it.
fn entry_candidates(
    state: &AppState,
    wanted: &BTreeSet<(Vec<u8>, i64)>,
) -> anyhow::Result<CandidatesByBlock> {
    let mut rows = Vec::new();
    for (version, block) in wanted {
        for row in code_cells_in_block(&state.store, version, *block)? {
            rows.push(((version.clone(), *block), row));
        }
    }
    let keys: Vec<[u8; ckbadger_store::keys::OUTPOINT_KEY_SIZE]> = rows
        .iter()
        .map(|(_, row)| ckbadger_store::keys::encode_outpoint(&row.tx_hash, row.output_index))
        .collect();
    let cells = &state.append_only_store;
    let values = cells.multi_get_cf_sorted(
        keys.iter()
            .map(|key| (cells.cf_cells(), key.as_slice()))
            .collect(),
    );
    let mut candidates = CandidatesByBlock::new();
    for ((at, row), value) in rows.into_iter().zip(values) {
        let outpoint = || {
            format!(
                "version=0x{} block={} outpoint=0x{}:{}",
                hex::encode(&at.0),
                at.1,
                hex::encode(&row.tx_hash),
                row.output_index
            )
        };
        let value = value
            .map_err(|e| {
                anyhow::anyhow!("failed to read a code cell's payload: {}: {e}", outpoint())
            })?
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "code index row names a cell the append-only store does not hold: {}",
                    outpoint()
                )
            })?;
        let cell = ckbadger_store::LiveCellInfo::decode(&value)
            .map_err(|e| anyhow::anyhow!("code cell payload: {}: {e}", outpoint()))?;
        let block = at.1;
        candidates.entry(at).or_default().push(EntryCandidate {
            tx_hash: row.tx_hash,
            output_index: row.output_index,
            block,
            tx_index: row.place.tx_index,
            type_script_hash: cell.type_script_hash(),
        });
    }
    Ok(candidates)
}

/// One entry of a version's `type_id_deployments` with every code cell it
/// stands for: the version's code cells its block created under the Type ID,
/// in chain order (the indexer writes one entry a version, Type ID and block,
/// however many such cells the block created).
struct PairedEntry {
    version: Vec<u8>,
    reference: Vec<u8>,
    block: i64,
    cells: Vec<EntryCandidate>,
}

/// Each entry `(version, Type ID reference, block)` with the code cells it
/// stands for, by THE reading (`utils::type_id_entries`, which a script's
/// history uses too), each candidate checked against its cell's type script.
/// An entry with no such cell is no state a sync leaves: an error naming the
/// version, the Type ID and the block.
fn pair_entries(
    state: &AppState,
    entries: &[(Vec<u8>, Vec<u8>, i64)],
) -> anyhow::Result<Vec<PairedEntry>> {
    let wanted: BTreeSet<(Vec<u8>, i64)> = entries
        .iter()
        .map(|(version, _, block)| (version.clone(), *block))
        .collect();
    let candidates = entry_candidates(state, &wanted)?;
    entries
        .iter()
        .map(|(version, reference, block)| {
            let in_block = candidates.get(&(version.clone(), *block)).ok_or_else(|| {
                anyhow::anyhow!(
                    "Type ID binding has no code cell: version=0x{} type_id=0x{} block={} (no code index row of the version in the block)",
                    hex::encode(version),
                    hex::encode(reference),
                    block
                )
            })?;
            let cells: Vec<EntryCandidate> = type_id_entry_cells(in_block, reference, *block)
                .into_iter()
                .cloned()
                .collect();
            anyhow::ensure!(
                !cells.is_empty(),
                "Type ID binding has no code cell: version=0x{} type_id=0x{} block={}",
                hex::encode(version),
                hex::encode(reference),
                block
            );
            Ok(PairedEntry {
                version: version.clone(),
                reference: reference.clone(),
                block: *block,
                cells,
            })
        })
        .collect()
}

/// Each cell's consuming transaction position, by the cell's out point.
type Consumers = HashMap<(Vec<u8>, i16), (i64, i32)>;

/// The consuming transaction's position of each cell asked, from its
/// consumed marker (one batched read of `consumed_cells`). A cell with no
/// marker is refused: it is asked only where a later code cell of its Type ID
/// exists, so it cannot be live.
fn consumers_of(state: &AppState, cells: &[&EntryCandidate]) -> anyhow::Result<Consumers> {
    let keys: Vec<[u8; ckbadger_store::keys::OUTPOINT_KEY_SIZE]> = cells
        .iter()
        .map(|cell| ckbadger_store::keys::encode_outpoint(&cell.tx_hash, cell.output_index))
        .collect();
    let values = state.store.multi_get_cf_sorted(
        keys.iter()
            .map(|key| (state.store.cf_consumed_cells(), key.as_slice()))
            .collect(),
    );
    let mut consumers = Consumers::with_capacity(cells.len());
    for (cell, value) in cells.iter().zip(values) {
        let outpoint = || format!("0x{}:{}", hex::encode(&cell.tx_hash), cell.output_index);
        let value = value
            .map_err(|e| anyhow::anyhow!("failed to read consumed_cells at {}: {e}", outpoint()))?
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "a Type ID's code cell is not consumed though a later code cell of the Type ID exists: outpoint={}",
                    outpoint()
                )
            })?;
        let meta = ckbadger_store::decode_consumed_cell_meta(&value)
            .map_err(|e| anyhow::anyhow!("consumed_cells at {}: {e}", outpoint()))?;
        consumers.insert(
            (cell.tx_hash.clone(), cell.output_index),
            meta.consumer_position(),
        );
    }
    Ok(consumers)
}

/// One code cell under a Type ID, as the binding rule reads the Type ID's
/// history: the version it holds, the Type ID, its block and its cell.
struct HeldCell<'a> {
    version: &'a [u8],
    reference: &'a [u8],
    block: i64,
    cell: &'a EntryCandidate,
}

/// Every known version's bindings to a Type ID, by version, in chain order:
/// where a Type ID STARTS running the version (fix round, READ-H3 H1).
/// `type_id_deployments` holds an entry a version, Type ID and block whenever
/// the block created a code cell holding the version under the Type ID, also
/// where the same code is re-created to change the cell's lock or capacity.
/// So, per Type ID a known version was bound to, every entry under it (of
/// every version row, a version of no family included: what the Type ID ran
/// between two known ones) is paired with its code cell, and every code cell
/// those entries stand for (a block can create the same code under the Type
/// ID more than once) is put in chain order (block, transaction index,
/// output). A cell is a binding where it is the Type ID's first, or where the
/// cell before it holds another version, or where the cell before it (the
/// same version) was consumed by another transaction than this cell's (the
/// Type ID held no code in between). A cell whose own transaction consumed
/// the same version's cell is a re-creation, no binding. Each binding carries
/// its block's header time and epoch; a missing header is an error naming the
/// version, the Type ID and the block.
fn type_id_bindings(
    state: &AppState,
    versions: &[(Vec<u8>, ckbadger_store::ScriptVersionInfo)],
) -> anyhow::Result<HashMap<Vec<u8>, Vec<TypeIdBindingResponse>>> {
    // the Type IDs known versions were bound to, and every entry under them
    let references: BTreeSet<&[u8]> = versions
        .iter()
        .filter(|(_, info)| info.family_id.is_some())
        .flat_map(|(_, info)| {
            info.type_id_deployments
                .iter()
                .map(|(reference, _)| reference.as_slice())
        })
        .collect();
    let entries: Vec<(Vec<u8>, Vec<u8>, i64)> = versions
        .iter()
        .flat_map(|(version, info)| {
            info.type_id_deployments
                .iter()
                .filter(|(reference, _)| references.contains(reference.as_slice()))
                .map(move |(reference, block)| (version.clone(), reference.clone(), *block))
        })
        .collect();
    let paired = pair_entries(state, &entries)?;
    // each Type ID's code cells, in chain order
    let mut by_reference: BTreeMap<&[u8], Vec<HeldCell>> = BTreeMap::new();
    for entry in &paired {
        for cell in &entry.cells {
            by_reference
                .entry(entry.reference.as_slice())
                .or_default()
                .push(HeldCell {
                    version: &entry.version,
                    reference: &entry.reference,
                    block: entry.block,
                    cell,
                });
        }
    }
    for list in by_reference.values_mut() {
        list.sort_by_key(|held| (held.block, held.cell.tx_index, held.cell.output_index));
    }
    // where one version follows itself, what consumed the earlier cell
    let earlier: Vec<&EntryCandidate> = by_reference
        .values()
        .flat_map(|list| {
            list.windows(2)
                .filter(|pair| pair[0].version == pair[1].version)
                .map(|pair| pair[0].cell)
        })
        .collect();
    let consumers = consumers_of(state, &earlier)?;
    let mut starts: Vec<&HeldCell> = Vec::new();
    for list in by_reference.values() {
        for (k, held) in list.iter().enumerate() {
            let binding = match k.checked_sub(1).map(|before| &list[before]) {
                None => true,
                Some(before) if before.version != held.version => true,
                Some(before) => {
                    let consumer = consumers
                        .get(&(before.cell.tx_hash.clone(), before.cell.output_index))
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "no consumer read for 0x{}:{}",
                                hex::encode(&before.cell.tx_hash),
                                before.cell.output_index
                            )
                        })?;
                    *consumer != (held.block, i32::try_from(held.cell.tx_index)?)
                }
            };
            if binding {
                starts.push(held);
            }
        }
    }
    // the family the registry names each `type` form for
    let mut registered: HashMap<&[u8], &str> = HashMap::new();
    for (_, info) in versions {
        let Some(family) = info.family_id.as_deref() else {
            continue;
        };
        for (reference, form) in &info.registered_references {
            if *form == 1 {
                registered.insert(reference.as_slice(), family);
            }
        }
    }
    let family_of: HashMap<&[u8], &str> = versions
        .iter()
        .filter_map(|(version, info)| {
            info.family_id
                .as_deref()
                .map(|family| (version.as_slice(), family))
        })
        .collect();
    // every known version, one bound to no Type ID with none
    let mut bindings: HashMap<Vec<u8>, Vec<TypeIdBindingResponse>> = versions
        .iter()
        .filter(|(_, info)| info.family_id.is_some())
        .map(|(version, _)| (version.clone(), Vec::new()))
        .collect();
    for held in starts {
        if !bindings.contains_key(held.version) {
            continue; // a version of no family: what the Type ID ran, not drawn
        }
        let header = state.store.get_block_header(held.block)?.ok_or_else(|| {
            anyhow::anyhow!(
                "Type ID binding header missing: version=0x{} type_id=0x{} block={}",
                hex::encode(held.version),
                hex::encode(held.reference),
                held.block
            )
        })?;
        bindings
            .get_mut(held.version)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Type ID binding of a version that is not known: 0x{}",
                    hex::encode(held.version)
                )
            })?
            .push(TypeIdBindingResponse {
                type_id_hash: format!("0x{}", hex::encode(held.reference)),
                block_number: held.block,
                timestamp_ms: header.timestamp,
                epoch_number: header.epoch_number,
                tx_hash: format!("0x{}", hex::encode(&held.cell.tx_hash)),
                tx_index: i32::try_from(held.cell.tx_index).map_err(|_| {
                    anyhow::anyhow!(
                        "Type ID binding transaction index {} exceeds i32: version=0x{} block={}",
                        held.cell.tx_index,
                        hex::encode(held.version),
                        held.block
                    )
                })?,
                output_index: held.cell.output_index,
                registered_for_family: registered
                    .get(held.reference)
                    .is_some_and(|family| family_of.get(held.version) == Some(family)),
            });
    }
    for list in bindings.values_mut() {
        list.sort_by(|left, right| {
            (left.block_number, left.tx_index, left.output_index)
                .cmp(&(right.block_number, right.tx_index, right.output_index))
                .then_with(|| left.type_id_hash.cmp(&right.type_id_hash))
        });
    }
    Ok(bindings)
}

/// A version's registered reference hash types, in [`HASH_TYPE_LANES`] order.
fn registered_hash_types(
    info: &ckbadger_store::ScriptVersionInfo,
) -> anyhow::Result<Vec<&'static str>> {
    HASH_TYPE_LANES
        .iter()
        .filter(|lane| {
            info.registered_references
                .iter()
                .any(|(_, form)| form == *lane)
        })
        .map(|lane| {
            hash_type_to_string(*lane)
                .ok_or_else(|| anyhow::anyhow!("hash type lane {lane} has no label"))
        })
        .collect()
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/hardforks", get(list_hardforks))
        .route("/hardforks/events", get(list_hardfork_events))
}

/// The hardfork events and the indexed tip they were read at.
struct HardforkEvents {
    response: HardforkEventsResponse,
    tip: Option<(i64, ckbadger_store::CachedBlockHeader)>,
}

/// THE computation of the hardfork events (READ-H3-2 R3: one function, the
/// events' answer and the head of `/hardforks`): the network asked against
/// this node's, each edition's activation epoch against the node's
/// `get_consensus`, then the indexed tip and each edition's activation block
/// and status. Nothing of the lanes: their reads and their refusals stay in
/// `/hardforks`.
async fn hardfork_events(
    state: &Arc<AppState>,
    network_raw: Option<&str>,
) -> Result<HardforkEvents, ApiRouteError> {
    let network_raw = network_raw.unwrap_or(&state.ckb_network);
    let network = normalize_network(network_raw).ok_or_else(|| {
        ApiError::bad_request(format!(
            "unsupported network '{}' (expected mainnet/testnet)",
            network_raw
        ))
    })?;
    if normalize_network(&state.ckb_network) != Some(network) {
        return Err(ApiError::bad_request(format!(
            "requested network '{}' differs from this node's configured network '{}'",
            network, state.ckb_network
        )));
    }

    let hardforks = hardforks_for_network(network).ok_or_else(|| {
        ApiError::internal(format!(
            "hardfork list missing for normalized network '{}'",
            network
        ))
    })?;

    let consensus_features = load_hardfork_features(&state.ckb_rpc_url)
        .await
        .map_err(ApiError::internal)?;
    for (rfc, expected) in [
        ("0032", hardforks[0].activation_epoch),
        ("0049", hardforks[1].activation_epoch),
    ] {
        let actual = consensus_features
            .iter()
            .find(|feature| feature.rfc == rfc)
            .and_then(|feature| feature.activation_epoch);
        if actual != Some(expected as u64) {
            return Err(ApiError::internal(format!(
                "get_consensus RFC {rfc} activation {:?} disagrees with {} edition epoch {expected}",
                actual, network
            )));
        }
    }
    let store = state.store.clone();
    let network_owned = network.to_string();
    let hardforks_owned: Vec<_> = hardforks.to_vec();
    tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let tip = store.get_sync_tip_block()?;
        let (tip_block, tip_epoch) = tip
            .as_ref()
            .map_or((0i64, 0i64), |(num, header)| (*num, header.epoch_number));
        let mut events = Vec::with_capacity(hardforks_owned.len());
        for spec in &hardforks_owned {
            let activation_block = store
                .get_epoch_stats(spec.activation_epoch)?
                .map(|stats| stats.start_block);

            let status = if tip_epoch >= spec.activation_epoch {
                "activated"
            } else {
                "upcoming"
            };

            events.push(HardforkEventResponse {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                short_name: spec.short_name.to_string(),
                edition_year: spec.edition_year,
                activation_epoch: spec.activation_epoch,
                activation_date: spec.activation_date.to_string(),
                activation_block,
                status: status.to_string(),
                summary: spec.summary.to_string(),
                resources: spec
                    .resources
                    .iter()
                    .map(|resource| HardforkResourceResponse {
                        label: resource.label.to_string(),
                        url: resource.url.to_string(),
                    })
                    .collect(),
            });
        }
        Ok(HardforkEvents {
            response: HardforkEventsResponse {
                network: network_owned,
                tip_epoch,
                tip_block,
                events,
                consensus_features,
            },
            tip,
        })
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))
}

/// `/hardforks/events`: the events alone (chart pages, an activation block's
/// page), without the lanes' reads or refusals.
async fn list_hardfork_events(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HardforksQuery>,
) -> ApiResult<HardforkEventsResponse> {
    let events = hardfork_events(&state, query.network.as_deref()).await?;
    ok(events.response)
}

async fn list_hardforks(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HardforksQuery>,
) -> ApiResult<HardforkTimelineResponse> {
    let HardforkEvents {
        response: head,
        tip,
    } = hardfork_events(&state, query.network.as_deref()).await?;
    let store = state.store.clone();
    let evidence_state = state.clone();
    let result = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let (genesis_timestamp_ms, tip_timestamp_ms) = match &tip {
            None => (None, None),
            Some((number, header)) => {
                let genesis = store.get_block_header(0)?.ok_or_else(|| {
                    anyhow::anyhow!("store has indexed tip block {number} but no genesis header")
                })?;
                (Some(genesis.timestamp), Some(header.timestamp))
            }
        };

        let versions = store.list_script_versions()?;
        let hash_type_lanes = hash_type_lanes(&store, &versions)?;
        let live_use = live_use(&store, &versions)?;
        let referenced_ever = referenced_ever(&store, &versions)?;
        let mut bindings = type_id_bindings(&evidence_state, &versions)?;
        // Every family row, read once for the request (lane I6B: a version's
        // words are its family's, `utils::version_words`).
        let families: std::collections::HashMap<String, ckbadger_store::ScriptFamilyInfo> =
            store.list_script_families()?.into_iter().collect();
        let mut script_deployments = Vec::new();
        for (version_hash, info) in versions {
            let Some(family_id) = info.family_id.as_deref() else {
                continue;
            };
            let family = families.get(family_id);
            let Some(words) = crate::utils::version_words(&version_hash, &info, family)? else {
                anyhow::bail!(
                    "script version 0x{} of family {family_id} has no words",
                    hex::encode(&version_hash)
                );
            };
            let Some(first) = first_code_cell_deployment(&evidence_state, &version_hash)? else {
                // a version never deployed on chain; a bound one was (its
                // binding is a code cell)
                anyhow::ensure!(
                    info.type_id_deployments.is_empty(),
                    "known script version 0x{} has Type ID bindings but no code cell in the code index",
                    hex::encode(&version_hash)
                );
                continue;
            };
            // The marker's epoch, beyond what the code index holds: its
            // block's header, read once per marker.
            let epoch_number = store
                .get_block_header(first.block_number)?
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "script deployment header missing: version_hash=0x{}, code_cell=0x{}:{}, block={}",
                        hex::encode(&version_hash),
                        hex::encode(&first.tx_hash),
                        first.output_index,
                        first.block_number
                    )
                })?
                .epoch_number;
            let hash_types = registered_hash_types(&info)?;
            let type_id_bindings = bindings.remove(&version_hash).ok_or_else(|| {
                anyhow::anyhow!(
                    "known script version 0x{} has no binding list",
                    hex::encode(&version_hash)
                )
            })?;
            script_deployments.push(ScriptDeploymentMarkerResponse {
                family_name: words.name.clone(),
                version_name: words.name,
                version_hash: format!("0x{}", hex::encode(version_hash)),
                code_cell_tx_hash: format!("0x{}", hex::encode(first.tx_hash)),
                tx_index: first.tx_index,
                code_cell_output_index: first.output_index,
                block_number: first.block_number,
                timestamp_ms: first.timestamp_ms,
                epoch_number,
                hash_types,
                type_id_bindings,
            });
        }
        script_deployments.sort_by(|left, right| {
            left.block_number
                .cmp(&right.block_number)
                .then_with(|| left.tx_index.cmp(&right.tx_index))
                .then_with(|| {
                    left.code_cell_output_index
                        .cmp(&right.code_cell_output_index)
                })
                .then_with(|| left.version_hash.cmp(&right.version_hash))
        });

        Ok(HardforkTimelineResponse {
            head,
            genesis_timestamp_ms,
            tip_timestamp_ms,
            script_deployments,
            hash_type_lanes,
            live_use,
            referenced_ever,
        })
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?;

    ok(result)
}
