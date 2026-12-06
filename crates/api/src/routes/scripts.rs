#![allow(clippy::type_complexity)]

use axum::{
    extract::{rejection::JsonRejection, Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use ckb_types::{packed, prelude::*};
use ckbadger_store::{ScriptFamilyMembershipIndex, ScriptFamilyUsage};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use super::statistics::StackedAreaChartResponse;
use crate::response::{
    decode_cursor_single, default_limit, encode_cursor_single, ok, ApiError, ApiResult,
    ApiRouteError, CursorPaginatedResponse, ScriptCodeClassTotalResponse,
    ScriptCustodyOwnerResponse, ScriptCustodyResponse, ScriptFamiliesListResponse,
    ScriptFamilyDetailResponse, ScriptFamilyListItemResponse, ScriptFirstDeploymentResponse,
    ScriptHistoryMarkerResponse, ScriptObservedReferenceResponse, ScriptRoleCountsResponse,
    ScriptVersionDeploymentResponse, ScriptVersionDetailResponse,
};
use crate::utils::script_resolution::{
    observed_type_id_references_from_versions, resolve_dep_cells_for_transaction,
    resolve_live_type_reference,
};
use crate::utils::{
    apply_owned_capacity_delta, date_keys_inclusive, hash_type_to_string, hash_type_to_u8,
    list_version_code_cells, pair_deployment_hashes, parse_chart_date_range, parse_hash32,
    resolve_script_by_hash, resolve_script_form_by_hash, CurrentScriptVersionResolution,
    VersionCodeCell, MAX_CHART_DAYS,
};
use crate::warmup::CACHE_KEY_SCRIPT_FAMILIES_ALL;
use crate::AppState;

pub(crate) fn load_script_families_cached(
    state: &Arc<AppState>,
) -> Result<Vec<(String, ckbadger_store::types::ScriptFamilyInfo)>, ApiRouteError> {
    state
        .mem_cache
        .get::<Vec<(String, ckbadger_store::types::ScriptFamilyInfo)>>(
            CACHE_KEY_SCRIPT_FAMILIES_ALL,
        )
        .ok_or_else(|| ApiError::warmup_pending("script cache unavailable; warmup in progress"))
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/scripts", get(list_scripts))
        .route("/scripts/lookup", post(lookup_scripts))
        .route("/scripts/code-cell", get(get_code_cell))
        .route("/scripts/code-cells", get(get_code_cells))
        .route(
            "/scripts/charts/capacity-history",
            get(get_script_capacity_history_chart_by_code_hash),
        )
        .route("/scripts/{name}", get(get_script))
        .route("/scripts/{name}/usage", get(get_script_usage))
        .route(
            "/scripts/{name}/charts/capacity-history",
            get(get_script_capacity_history_chart),
        )
}

#[derive(Debug, Deserialize)]
pub struct ListParams {
    #[serde(default = "default_limit")]
    limit: i64,
    cursor: Option<String>,
    network: Option<String>,
    #[serde(rename = "decoder_type")]
    _decoder_type: Option<String>,
    search: Option<String>,
    role: Option<String>,
    #[serde(default = "default_script_sort_key")]
    sort_key: ScriptSortKey,
    #[serde(default = "default_sort_direction")]
    sort_direction: SortDirection,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ScriptSortKey {
    Name,
    UsedAs,
    Description,
    Used,
    Capacity,
    UsedRatio,
    LiveCells,
    Cells,
}

fn default_script_sort_key() -> ScriptSortKey {
    ScriptSortKey::Name
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SortDirection {
    Asc,
    Desc,
}

fn default_sort_direction() -> SortDirection {
    SortDirection::Asc
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptResolutionAmbiguityResponse {
    pub version_hashes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptUsageResponse {
    pub name: String,
    pub cells_count: i64,
    pub live_cells_count: i64,
    pub capacity_sum: String,
    pub owned_capacity_sum: String,
    #[serde(rename = "commonKnowledgeSizeSum")]
    pub used_capacity_sum: String,
    pub owned_knowledge_sum: String,
    /// Current binary bindings only; retired family references remain in the
    /// top-level totals and are not assigned to a historical binary.
    pub by_deployment: Vec<DeploymentUsage>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeploymentUsage {
    pub code_hash: String,
    pub script_kind: Option<String>,
    pub cells_count: i64,
    pub live_cells_count: i64,
    pub capacity_sum: String,
    pub owned_capacity_sum: String,
    #[serde(rename = "commonKnowledgeSizeSum")]
    pub used_capacity_sum: String,
    pub owned_knowledge_sum: String,
}

/// Request body for bulk script lookup, each script by its pair (code hash,
/// hash type): CKB identifies a script by the pair, so a code hash alone asks
/// for no script (lane rd/api-lock-names).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LookupScriptsRequest {
    /// The scripts asked, at most 100.
    pub scripts: Vec<LookupScriptPair>,
    #[serde(default)]
    pub tx_hash: Option<String>,
}

/// One script asked of `POST /scripts/lookup`: its code hash (0x and 64 hex
/// digits) and its hash type (`data`, `type`, `data1`, `data2`).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LookupScriptPair {
    pub code_hash: String,
    pub hash_type: String,
}

/// The key of one pair in the lookup's answer: `"<code hash>:<hash type>"`,
/// the code hash lowercase with its 0x.
pub fn script_lookup_key(code_hash: &[u8], hash_type: &str) -> String {
    format!("0x{}:{hash_type}", hex::encode(code_hash))
}

/// One pair's lookup result: the script (`reference_hash`, `hash_type`) asked.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptLookupInfo {
    pub reference_hash: String,
    /// The resolved binary (its code's data hash); the reference itself when
    /// the pair resolves to no one binary (`resolutionState` says which).
    pub code_hash: String,
    /// The pair's name by the one naming rule (`utils::ScriptNamer`, every
    /// route reads it; `docs/API.md` states it once); "Unknown" where that
    /// rule names none (never a name across hash kinds).
    pub name: String,
    /// The pair's hash type where the named pair is not the registry's
    /// reference for its code (the same code by another reference), written
    /// beside the name; `null` for a registered reference and an unnamed pair.
    pub name_by: Option<String>,
    /// The family the pair has, whose page is `/scripts/{name}` (fix round,
    /// P1): the family of the code it runs; of a retired registered Type ID,
    /// its observed lineage's; of a retired Type ID the registry declares, the
    /// declaring family; `null` for a pseudo deployment (named, no family
    /// page) and an unnamed pair. Resolved or not, a pair with a family has
    /// that family's page.
    pub family_id: Option<String>,
    /// The named family's (or pseudo deployment's) description; `null` when
    /// it has none or the pair is unnamed.
    pub description: Option<String>,
    pub deprecated: bool,
    pub script_kind: Option<String>,
    pub decoder_type: Option<String>,
    /// The hash type asked: the pair's.
    pub hash_type: String,
    pub deployment_type_hash: Option<String>,
    pub deployment_data_hash: Option<String>,
    pub code_cell_tx_hash: Option<String>,
    pub code_cell_output_index: Option<i32>,
    /// Whether the registry lists the binary the pair resolves to for the
    /// pair's family (`familyId`): listed AND a version of that family
    /// (`utils::is_registered_for_reference`, the one decision since lane X;
    /// `false` also for another family's binary, `otherFamily` saying whose);
    /// `null` where the pair resolves to no one binary (`resolutionState`
    /// `ambiguous` or `unresolved`).
    pub registered: Option<bool>,
    /// The resolved binary's family where it is another family's than the
    /// pair's (a registered Type ID running another family's binary: lane
    /// X's rule, `utils::other_family`), `null` otherwise (and where the pair
    /// resolves to no one binary): with it `registered: false` tells another
    /// family's binary from one the registry lists nowhere.
    pub other_family: Option<crate::response::OtherFamilyResponse>,
    /// The pair's own usage (`script_reference_info`): cells ever and live
    /// whose lock or type script is exactly this pair, and the live ones'
    /// capacity and occupied capacity.
    pub cells_count: i64,
    pub live_cells_count: i64,
    pub owned_capacity_sum: String,
    pub owned_knowledge_sum: String,
    pub code_cells_live_count: i64,
    pub code_cells_total: i64,
    /// `resolved` (one binary), `ambiguous` (several live binaries), or
    /// `unresolved` (no binary resolves the pair; its name and usage stand).
    pub resolution_state: String,
    pub ambiguity: Option<ScriptResolutionAmbiguityResponse>,
}

fn script_kind_from_counts(lock_cells_count: i64, type_cells_count: i64) -> Option<String> {
    match (lock_cells_count > 0, type_cells_count > 0) {
        (true, true) => Some("lock+type".to_string()),
        (true, false) => Some("lock".to_string()),
        (false, true) => Some("type".to_string()),
        (false, false) => None,
    }
}

/// Usage is the authority once the chain observes a role. An unused family
/// uses its declared role from the same effective bundled/workdir registry
/// metadata as label import. Check names so stale declarations fail loudly.
fn script_kind_for_family(
    state: &AppState,
    info: &ckbadger_store::types::ScriptFamilyInfo,
) -> Result<Option<String>, ApiRouteError> {
    if let Some(observed) = script_kind_from_counts(info.lock_cells_count, info.type_cells_count) {
        return Ok(Some(observed));
    }
    let Some((name, role)) = state.script_roles.get(&info.family_id) else {
        return Ok(None);
    };
    if name != &info.name {
        return Err(ApiError::internal(format!(
            "effective script role name conflicts with imported family {} ({})",
            info.family_id, info.name
        )));
    }
    Ok(Some(role.clone()))
}

const SECP_TYPE_HASH: &str = "9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";
const MULTISIG_TYPE_HASHES: [&str; 2] = [
    "5c5069eb0857efc65e1bca0c07df34c31663b3622fd3876c876320fc9634e2a8",
    "d1a9f877aed3f5e07cb9c52b61ab96d06f250ae6883cc7f0a2423db0976fc821",
];
const MULTISIG_DATA1_HASH: &str =
    "36c971b8d41fbd94aabca77dc75e826729ac98447b46f91e00796155dddb0d29";

fn custody_without_witness(
    class: &str,
    lock: Option<&ckbadger_store::CodeCellLock>,
) -> ScriptCustodyResponse {
    ScriptCustodyResponse {
        class: class.to_string(),
        lock_code_hash: lock.map(|lock| format!("0x{}", hex::encode(lock.code_hash))),
        lock_hash_type: lock
            .and_then(|lock| hash_type_to_string(lock.hash_type))
            .map(str::to_string),
        lock_args: lock.map(|lock| format!("0x{}", hex::encode(&lock.args))),
        threshold: None,
        key_count: None,
        require_first_n: None,
        key_hashes: Vec::new(),
        verified_by_tx: None,
        verified_code_cell: None,
        witness_state: if class == "fixed" || class == "unspendable" {
            "not_applicable"
        } else {
            "unavailable"
        }
        .to_string(),
        owners: Vec::new(),
    }
}

/// THE custody class of a code cell, from its lock alone (lane "scripts
/// list": the lock is in the cell's `live_code_cells_by_type` row, and a
/// deployment row's cell gives the same lock).
fn classify_code_cell_lock(
    lock: &ckbadger_store::CodeCellLock,
) -> Result<ScriptCustodyResponse, ApiRouteError> {
    let kind = match (lock.code_hash.as_slice(), lock.hash_type) {
        (hash, 0) if hash == [0u8; 32] => "unspendable",
        // D6: secp256k1 over 20 zero bytes names no key anyone holds (the
        // multisig v2 Type ID code cell's lock), so the cell can never be
        // spent and its code is effectively immutable.
        (hash, 1)
            if hex::encode(hash) == SECP_TYPE_HASH
                && lock.args.len() == 20
                && lock.args.iter().all(|byte| *byte == 0) =>
        {
            "unspendable"
        }
        (hash, 1) if hex::encode(hash) == SECP_TYPE_HASH && lock.args.len() == 20 => "one_key",
        (hash, 1)
            if MULTISIG_TYPE_HASHES.contains(&hex::encode(hash).as_str())
                && matches!(lock.args.len(), 20 | 28) =>
        {
            "multisig"
        }
        (hash, 2)
            if hex::encode(hash) == MULTISIG_DATA1_HASH && matches!(lock.args.len(), 20 | 28) =>
        {
            "multisig"
        }
        _ => "unsupported",
    };
    if hash_type_to_string(lock.hash_type).is_none() {
        return Err(ApiError::internal(format!(
            "invalid code-cell lock hash type {}",
            lock.hash_type
        )));
    }
    Ok(custody_without_witness(kind, Some(lock)))
}

/// The lock of a code cell read whole (a deployment row's): custody's one
/// input, as a live code cell's row holds it.
fn code_cell_lock(
    cell: &ckbadger_store::types::LiveCellInfo,
) -> Result<ckbadger_store::CodeCellLock, ApiRouteError> {
    ckbadger_store::CodeCellLock::new(
        cell.lock_code_hash,
        cell.lock_hash_type,
        cell.lock_args.clone(),
    )
    .map_err(|e| ApiError::internal(format!("code cell lock: {e}")))
}

/// A lock cannot have supplied a signing witness if none of its cells has ever
/// been consumed. The address balance counts *all* cells under this exact lock
/// hash, including non-code cells; a missing row is insufficient evidence.
fn mark_never_signed_if_proven(
    state: &AppState,
    lock: &ckbadger_store::CodeCellLock,
    custody: &mut ScriptCustodyResponse,
) -> Result<(), ApiRouteError> {
    if custody.class != "multisig" {
        return Ok(());
    }
    let lock_hash = lock.script_hash();
    let balance = state.store.get_addr_balance(&lock_hash).map_err(|e| {
        ApiError::internal(format!(
            "custodian address balance 0x{}: {e}",
            hex::encode(lock_hash)
        ))
    })?;
    if let Some(balance) = balance {
        if balance.total_cells_count < i64::from(balance.live_cells_count)
            || balance.live_cells_count < 0
        {
            return Err(ApiError::internal(format!(
                "invalid custodian cell counts at lock 0x{}: total={} live={}",
                hex::encode(lock_hash),
                balance.total_cells_count,
                balance.live_cells_count
            )));
        }
        if balance.total_cells_count > 0
            && balance.total_cells_count == i64::from(balance.live_cells_count)
        {
            custody.witness_state = "never_signed".to_string();
        }
    }
    Ok(())
}

/// The legacy and v2 system multisig locks commit the S/R/M/N config plus N
/// key hashes in the first twenty bytes of lock args. Signatures follow that
/// config in the first group witness and are deliberately excluded from the
/// committed hash. See ckb-system-scripts/secp256k1_blake160_multisig_all.c.
fn verified_multisig_config(
    lock_args: &[u8],
    witness: &[u8],
    tx_hash: &[u8],
    (code_tx_hash, code_output_index): (&[u8], i16),
) -> Result<ScriptCustodyResponse, ApiRouteError> {
    let parsed = packed::WitnessArgs::from_slice(witness).map_err(|e| {
        ApiError::internal(format!(
            "multisig witness in tx 0x{} is invalid WitnessArgs: {e}",
            hex::encode(tx_hash)
        ))
    })?;
    let lock = parsed.lock().to_opt().ok_or_else(|| {
        ApiError::internal(format!(
            "multisig witness in tx 0x{} has no lock field",
            hex::encode(tx_hash)
        ))
    })?;
    let bytes = lock.raw_data();
    if bytes.len() < 4 {
        return Err(ApiError::internal(format!(
            "multisig witness in tx 0x{} lacks S/R/M/N",
            hex::encode(tx_hash)
        )));
    }
    let (s, r, m, n) = (bytes[0], bytes[1], bytes[2], bytes[3]);
    if s != 0 || n == 0 || m == 0 || m > n || r > m {
        return Err(ApiError::internal(format!(
            "invalid multisig config in tx 0x{}: S={s} R={r} M={m} N={n}",
            hex::encode(tx_hash)
        )));
    }
    let config_len = 4usize + 20usize * n as usize;
    let expected_len = config_len + 65usize * m as usize;
    if bytes.len() != expected_len {
        return Err(ApiError::internal(format!(
            "multisig witness length mismatch in tx 0x{}: got {} expected {expected_len}",
            hex::encode(tx_hash),
            bytes.len()
        )));
    }
    if !matches!(lock_args.len(), 20 | 28)
        || ckb_hash::blake2b_256(&bytes[..config_len])[..20] != lock_args[..20]
    {
        return Err(ApiError::internal(format!(
            "multisig config hash differs from lock args in tx 0x{}",
            hex::encode(tx_hash)
        )));
    }
    Ok(ScriptCustodyResponse {
        class: "multisig".to_string(),
        lock_code_hash: None,
        lock_hash_type: None,
        lock_args: Some(format!("0x{}", hex::encode(lock_args))),
        threshold: Some(m),
        key_count: Some(n),
        require_first_n: Some(r),
        key_hashes: bytes[4..config_len]
            .as_chunks::<20>()
            .0
            .iter()
            .map(|key| format!("0x{}", hex::encode(key)))
            .collect(),
        verified_by_tx: Some(format!("0x{}", hex::encode(tx_hash))),
        verified_code_cell: Some(format!(
            "0x{}:{code_output_index}",
            hex::encode(code_tx_hash)
        )),
        witness_state: "verified".to_string(),
        owners: Vec::new(),
    })
}

fn attach_multisig_witness(
    state: &AppState,
    tx_hash: &[u8],
    output_index: i16,
    cell: &ckbadger_store::types::LiveCellInfo,
    consuming_tx: Option<&[u8]>,
    custody: &mut ScriptCustodyResponse,
) -> Result<(), ApiRouteError> {
    if custody.class != "multisig" {
        return Ok(());
    }
    let Some(consuming_tx) = consuming_tx else {
        return Ok(());
    };
    let Some(reader) = &state.ckb_store else {
        return Ok(());
    };
    let hash: [u8; 32] = consuming_tx.try_into().map_err(|_| {
        ApiError::internal(format!(
            "invalid consuming tx hash for 0x{}:{}",
            hex::encode(tx_hash),
            output_index
        ))
    })?;
    let view = reader
        .get_transaction(&hash)
        .map_err(ApiError::node_store)?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "missing committed upgrade tx 0x{} from node store",
                hex::encode(consuming_tx)
            ))
        })?;
    let tx = ckb_store_reader::convert_transaction_view(&view);
    let mut first_group_input = None;
    let mut target_seen = false;
    for (index, input) in tx.inputs.iter().enumerate() {
        let input_hash = hex::decode(input.previous_output.tx_hash.trim_start_matches("0x"))
            .map_err(|e| {
                ApiError::internal(format!(
                    "invalid upgrade input hash in 0x{}: {e}",
                    hex::encode(consuming_tx)
                ))
            })?;
        let input_index =
            u32::from_str_radix(input.previous_output.index.trim_start_matches("0x"), 16).map_err(
                |e| {
                    ApiError::internal(format!(
                        "invalid upgrade input index in 0x{}: {e}",
                        hex::encode(consuming_tx)
                    ))
                },
            )?;
        let input_index = i16::try_from(input_index).map_err(|_| {
            ApiError::internal(format!(
                "upgrade input index exceeds i16 in 0x{}",
                hex::encode(consuming_tx)
            ))
        })?;
        if input_hash == tx_hash && input_index == output_index {
            target_seen = true;
        }
        let input_cell = state
            .append_only_store
            .get_cell_by_outpoint_key(&ckbadger_store::keys::encode_outpoint(
                &input_hash,
                input_index,
            ))
            .map_err(|e| {
                ApiError::internal(format!(
                    "upgrade input cell in 0x{}: {e}",
                    hex::encode(consuming_tx)
                ))
            })?
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "missing canonical upgrade input 0x{}:{} in tx 0x{}",
                    hex::encode(input_hash),
                    input_index,
                    hex::encode(consuming_tx)
                ))
            })?;
        if input_cell.lock_script_hash() == cell.lock_script_hash() && first_group_input.is_none() {
            first_group_input = Some(index);
        }
    }
    if !target_seen {
        return Err(ApiError::internal(format!(
            "consuming tx 0x{} does not input code cell 0x{}:{}",
            hex::encode(consuming_tx),
            hex::encode(tx_hash),
            output_index
        )));
    }
    let witness_index = first_group_input.ok_or_else(|| {
        ApiError::internal(format!(
            "no lock group for code cell 0x{}:{} in 0x{}",
            hex::encode(tx_hash),
            output_index,
            hex::encode(consuming_tx)
        ))
    })?;
    let witness = tx.witnesses.get(witness_index).ok_or_else(|| {
        ApiError::internal(format!(
            "missing multisig witness {witness_index} in 0x{}",
            hex::encode(consuming_tx)
        ))
    })?;
    let witness = hex::decode(witness.trim_start_matches("0x")).map_err(|e| {
        ApiError::internal(format!(
            "invalid witness hex in 0x{}: {e}",
            hex::encode(consuming_tx)
        ))
    })?;
    let verified = verified_multisig_config(
        &cell.lock_args,
        &witness,
        consuming_tx,
        (tx_hash, output_index),
    )?;
    custody.threshold = verified.threshold;
    custody.key_count = verified.key_count;
    custody.require_first_n = verified.require_first_n;
    custody.key_hashes = verified.key_hashes;
    custody.verified_by_tx = verified.verified_by_tx;
    custody.verified_code_cell = verified.verified_code_cell;
    custody.witness_state = verified.witness_state;
    Ok(())
}

/// How much of a reference's custody a caller shows: its class (the class
/// totals of the list and of a family page), or the class with the evidence
/// a custody row carries beyond it (a multisig owner that never signed), read
/// where the full custody is shown (lane "scripts list").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CustodyEvidence {
    ClassOnly,
    Full,
}

/// A reference's custody: from its form (resolved once, with the member) and
/// its live code cells' rows (binary, Type ID flag, lock), one prefix seek
/// and no cell read (lane "scripts list"); the class by the one rule,
/// [`classify_code_cell_lock`], fed from each row's lock.
fn reference_custody(
    state: &AppState,
    member: &FamilyMemberForm,
    observed_type_id: bool,
    evidence: CustodyEvidence,
) -> Result<ScriptCustodyResponse, ApiRouteError> {
    let reference_hash = member.reference_hash.as_slice();
    match member.hash_type {
        0 | 2 | 4 => Ok(custody_without_witness("fixed", None)),
        1 => {
            let live = resolve_live_type_reference(&state.store, reference_hash).map_err(|e| {
                ApiError::internal(format!(
                    "code cells for type reference 0x{}: {e}",
                    hex::encode(reference_hash)
                ))
            })?;
            let Some(current) = member.current_version_hash.as_deref() else {
                if live.native_type_id {
                    return Ok(custody_without_witness("retired", None));
                }
                let unique: HashSet<&[u8]> = live
                    .matches
                    .iter()
                    .map(|candidate| candidate.version_hash.as_slice())
                    .collect();
                return Ok(custody_without_witness(
                    if unique.len() > 1 {
                        "ambiguous"
                    } else {
                        "retired"
                    },
                    None,
                ));
            };
            if live.matches.is_empty() {
                if observed_type_id {
                    return Err(ApiError::internal(format!("persisted native Type ID binding 0x{} for reference 0x{} has no live code cell", hex::encode(current), hex::encode(reference_hash))));
                }
                return Ok(custody_without_witness("retired", None));
            }
            let mut version: Option<&[u8]> = None;
            let mut owners: BTreeMap<&ckbadger_store::CodeCellLock, (String, Vec<String>, bool)> =
                BTreeMap::new();
            for candidate in &live.matches {
                if live.native_type_id && current != candidate.version_hash.as_slice() {
                    return Err(ApiError::internal(format!(
                        "persisted binding 0x{} for type reference 0x{} conflicts with live native Type ID code 0x{} at 0x{}:{}",
                        hex::encode(current), hex::encode(reference_hash),
                        hex::encode(&candidate.version_hash), hex::encode(&candidate.tx_hash), candidate.output_index
                    )));
                }
                if version.is_some_and(|previous| previous != candidate.version_hash.as_slice()) {
                    return Ok(custody_without_witness("ambiguous", None));
                }
                version = Some(candidate.version_hash.as_slice());
                let mut custody = classify_code_cell_lock(&candidate.lock)?;
                if evidence == CustodyEvidence::Full {
                    mark_never_signed_if_proven(state, &candidate.lock, &mut custody)?;
                }
                let entry = owners.entry(&candidate.lock).or_insert_with(|| {
                    (
                        custody.class,
                        Vec::new(),
                        custody.witness_state == "never_signed",
                    )
                });
                entry.1.push(format!(
                    "0x{}:{}",
                    hex::encode(&candidate.tx_hash),
                    candidate.output_index
                ));
            }
            let mut owner_rows = Vec::with_capacity(owners.len());
            let single_owner_never_signed =
                owners.len() == 1 && owners.values().next().is_some_and(|(_, _, never)| *never);
            for (lock, (class, code_cells, _)) in owners {
                owner_rows.push(ScriptCustodyOwnerResponse {
                    lock_code_hash: format!("0x{}", hex::encode(lock.code_hash)),
                    lock_hash_type: hash_type_to_string(lock.hash_type)
                        .ok_or_else(|| {
                            ApiError::internal(format!(
                                "invalid lock hash type {} for reference 0x{}",
                                lock.hash_type,
                                hex::encode(reference_hash)
                            ))
                        })?
                        .to_string(),
                    lock_args: format!("0x{}", hex::encode(&lock.args)),
                    class,
                    code_cells,
                });
            }
            let mut custody = if owner_rows.len() == 1 {
                let owner = &owner_rows[0];
                ScriptCustodyResponse {
                    class: owner.class.clone(),
                    lock_code_hash: Some(owner.lock_code_hash.clone()),
                    lock_hash_type: Some(owner.lock_hash_type.clone()),
                    lock_args: Some(owner.lock_args.clone()),
                    ..custody_without_witness(&owner.class, None)
                }
            } else {
                custody_without_witness("mixed", None)
            };
            if single_owner_never_signed {
                custody.witness_state = "never_signed".to_string();
            }
            custody.owners = owner_rows;
            Ok(custody)
        }
        _ => Err(ApiError::internal(format!(
            "unknown script reference hash type {}: 0x{}",
            member.hash_type,
            hex::encode(reference_hash)
        ))),
    }
}

fn version_totals(
    version: &ckbadger_store::types::ScriptVersionInfo,
) -> (i64, i64, i128, i128, i128, i128) {
    (
        version.lock_cells_count + version.type_cells_count,
        version.lock_live_cells_count + version.type_live_cells_count,
        version.lock_capacity_sum + version.type_capacity_sum,
        version.lock_owned_capacity_sum + version.type_owned_capacity_sum,
        version.lock_used_capacity_sum + version.type_used_capacity_sum,
        version.lock_owned_knowledge_sum + version.type_owned_knowledge_sum,
    )
}

fn version_script_kind(info: &ckbadger_store::types::ScriptVersionInfo) -> Option<String> {
    script_kind_from_counts(info.lock_cells_count, info.type_cells_count)
}

fn sort_code_cells(code_cells: &mut [VersionCodeCell]) {
    code_cells.sort_by(|left, right| {
        right
            .3
            .cmp(&left.3)
            .then_with(|| left.2.created_at_block.cmp(&right.2.created_at_block))
            .then_with(|| left.0.cmp(&right.0))
            .then_with(|| left.1.cmp(&right.1))
    });
}

struct ResolvedScriptIdentifier {
    version_hash: Vec<u8>,
    version_info: ckbadger_store::types::ScriptVersionInfo,
    code_cells: Vec<VersionCodeCell>,
}

struct AmbiguousScriptIdentifier {
    version_hashes: Vec<Vec<u8>>,
}

enum ScriptIdentifierResolution {
    Resolved(Box<ResolvedScriptIdentifier>),
    Ambiguous(AmbiguousScriptIdentifier),
    NotFound,
}

/// A resolved binary with no `script_versions` row: a version the registry
/// does not label, so it carries no label and no usage of its own. (It once
/// borrowed both from the `script_info` row of the reference's code hash —
/// whatever hash type that row had summed — and of the version hash: lane
/// rd/api-lock-names.) The asked pair's own label and usage come from its
/// pair's rows, in `build_lookup_info`.
fn unlabelled_script_version_info(version_hash: &[u8]) -> ckbadger_store::types::ScriptVersionInfo {
    ckbadger_store::types::ScriptVersionInfo {
        version_hash: version_hash.to_vec(),
        ..Default::default()
    }
}

fn resolve_script_identifier(
    state: &AppState,
    hash_bytes: &[u8],
) -> Result<ScriptIdentifierResolution, ApiRouteError> {
    let resolution = resolve_script_by_hash(&state.store, hash_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    finish_script_identifier_resolution(state, resolution)
}

/// Resolve exactly one observed reference form (code_hash + hash_type) into the
/// same shape [`resolve_script_identifier`] returns, so callers that know the
/// form get its code cells and nothing else.
fn resolve_script_identifier_for_form(
    state: &AppState,
    hash_bytes: &[u8],
    hash_type: u8,
) -> Result<ScriptIdentifierResolution, ApiRouteError> {
    let resolution = resolve_script_form_by_hash(&state.store, hash_type, hash_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    finish_script_identifier_resolution(state, resolution)
}

fn finish_script_identifier_resolution(
    state: &AppState,
    resolution: CurrentScriptVersionResolution,
) -> Result<ScriptIdentifierResolution, ApiRouteError> {
    match resolution {
        CurrentScriptVersionResolution::Resolved(resolved) => {
            let resolved = *resolved;
            let version_info = match resolved.version_info {
                Some(version_info) => version_info,
                None => unlabelled_script_version_info(&resolved.version_hash),
            };
            let code_cells = list_version_code_cells(
                &state.store,
                &state.append_only_store,
                &resolved.version_hash,
            )
            .map_err(|e| ApiError::internal(e.to_string()))?;
            Ok(ScriptIdentifierResolution::Resolved(Box::new(
                ResolvedScriptIdentifier {
                    version_hash: resolved.version_hash,
                    version_info,
                    code_cells,
                },
            )))
        }
        CurrentScriptVersionResolution::Ambiguous(ambiguous) => {
            let ambiguous = *ambiguous;
            Ok(ScriptIdentifierResolution::Ambiguous(
                AmbiguousScriptIdentifier {
                    version_hashes: ambiguous.version_hashes,
                },
            ))
        }
        CurrentScriptVersionResolution::NotFound => Ok(ScriptIdentifierResolution::NotFound),
    }
}

fn checked_capacity_totals(
    info: &ckbadger_store::ScriptReferenceInfo,
    context: &str,
) -> Result<(i128, i128), ApiRouteError> {
    let overflow = || {
        ApiError::internal(format!(
            "live capacity overflow in {}: code_hash=0x{}, hash_type={}",
            context,
            hex::encode(&info.reference_hash),
            info.hash_type
        ))
    };
    let capacity = info
        .lock_owned_capacity_sum
        .checked_add(info.type_owned_capacity_sum)
        .ok_or_else(overflow)?;
    let used = info
        .lock_owned_knowledge_sum
        .checked_add(info.type_owned_knowledge_sum)
        .ok_or_else(overflow)?;
    if capacity < 0 {
        return Err(ApiError::internal(format!(
            "negative live capacity in {}: code_hash=0x{}, hash_type={}, capacity={}",
            context,
            hex::encode(&info.reference_hash),
            info.hash_type,
            capacity
        )));
    }
    if used < 0 {
        return Err(ApiError::internal(format!(
            "negative live common knowledge size in {}: code_hash=0x{}, hash_type={}, used={}",
            context,
            hex::encode(&info.reference_hash),
            info.hash_type,
            used
        )));
    }
    if used > capacity {
        return Err(ApiError::internal(format!(
            "live common knowledge size exceeds total in {}: code_hash=0x{}, hash_type={}, used={}, capacity={}",
            context,
            hex::encode(&info.reference_hash),
            info.hash_type,
            used,
            capacity
        )));
    }
    Ok((capacity, used))
}

/// The queried pair's OWN usage: (cells, live_cells, owned_capacity,
/// owned_knowledge), validated fail-fast.
///
/// `/scripts/lookup` responses are keyed by the pair (code hash, hash type)
/// the caller asked about, so the numbers must be that pair's usage row
/// (`CF_SCRIPT_REFERENCE_INFO`, keyed by the pair) and nothing else: not the
/// same code hash by another hash type (another script; lane
/// rd/api-lock-names, when one row by the code hash summed them), and not a
/// sibling deployment of the same binary (e.g. the RGB++ testnet signet and
/// BTC-testnet3 type-id deployments share one binary; resolving stats through
/// the version served one deployment's numbers for every sibling). A pair
/// with no usage row was never used on chain: zero is the truth, not a
/// fallback.
fn reference_own_stats(
    usage: Option<&ckbadger_store::ScriptReferenceInfo>,
) -> Result<(i64, i64, i128, i128), ApiRouteError> {
    match usage {
        Some(info) => {
            let (owned_capacity, owned_knowledge) =
                checked_capacity_totals(info, "script lookup reference stats")?;
            let count_overflow = || {
                ApiError::internal(format!(
                    "script lookup reference cell count overflow: code_hash=0x{}, hash_type={}",
                    hex::encode(&info.reference_hash),
                    info.hash_type
                ))
            };
            Ok((
                info.lock_cells_count
                    .checked_add(info.type_cells_count)
                    .ok_or_else(count_overflow)?,
                info.lock_live_cells_count
                    .checked_add(info.type_live_cells_count)
                    .ok_or_else(count_overflow)?,
                owned_capacity,
                owned_knowledge,
            ))
        }
        None => Ok((0, 0, 0, 0)),
    }
}
fn apply_direction(ordering: Ordering, direction: SortDirection) -> Ordering {
    match direction {
        SortDirection::Asc => ordering,
        SortDirection::Desc => ordering.reverse(),
    }
}

fn compare_used_ratio(
    left: Option<(i128, i128)>,
    right: Option<(i128, i128)>,
    direction: SortDirection,
) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some((left_used, left_capacity)), Some((right_used, right_capacity))) => {
            let left_side = left_used * right_capacity;
            let right_side = right_used * left_capacity;
            apply_direction(left_side.cmp(&right_side), direction)
        }
    }
}

fn checked_family_totals(
    info: &ckbadger_store::types::ScriptFamilyInfo,
    context: &str,
) -> Result<(i128, i128), ApiRouteError> {
    if info.owned_capacity_sum < 0 {
        return Err(ApiError::internal(format!(
            "negative live capacity in {}: family_id={}, capacity={}",
            context, info.family_id, info.owned_capacity_sum
        )));
    }
    if info.owned_knowledge_sum < 0 {
        return Err(ApiError::internal(format!(
            "negative live common knowledge size in {}: family_id={}, used={}",
            context, info.family_id, info.owned_knowledge_sum
        )));
    }
    if info.owned_knowledge_sum > info.owned_capacity_sum {
        return Err(ApiError::internal(format!(
            "live common knowledge size exceeds total in {}: family_id={}, used={}, capacity={}",
            context, info.family_id, info.owned_knowledge_sum, info.owned_capacity_sum
        )));
    }
    Ok((info.owned_capacity_sum, info.owned_knowledge_sum))
}

fn family_display_name(info: &ckbadger_store::types::ScriptFamilyInfo) -> &str {
    crate::utils::family_name(info)
}

fn family_used_as_for_sort<'a>(
    info: &ckbadger_store::types::ScriptFamilyInfo,
    declared: Option<&'a str>,
) -> &'a str {
    match (info.lock_cells_count > 0, info.type_cells_count > 0) {
        (true, true) => "lock+type",
        (true, false) => "lock",
        (false, true) => "type",
        (false, false) => declared.unwrap_or(""),
    }
}

fn used_ratio_for_family_sort(
    info: &ckbadger_store::types::ScriptFamilyInfo,
) -> Option<(i128, i128)> {
    if info.owned_capacity_sum <= 0 {
        return None;
    }
    Some((info.owned_knowledge_sum, info.owned_capacity_sum))
}

fn compare_script_family_entries(
    left: &(String, ckbadger_store::types::ScriptFamilyInfo),
    right: &(String, ckbadger_store::types::ScriptFamilyInfo),
    sort_key: ScriptSortKey,
    direction: SortDirection,
    roles: &HashMap<String, String>,
) -> Ordering {
    let compared = match sort_key {
        ScriptSortKey::Name => apply_direction(
            family_display_name(&left.1).cmp(family_display_name(&right.1)),
            direction,
        ),
        ScriptSortKey::UsedAs => apply_direction(
            family_used_as_for_sort(&left.1, roles.get(&left.0).map(String::as_str)).cmp(
                family_used_as_for_sort(&right.1, roles.get(&right.0).map(String::as_str)),
            ),
            direction,
        ),
        ScriptSortKey::Description => apply_direction(
            left.1
                .description
                .as_deref()
                .unwrap_or("")
                .cmp(right.1.description.as_deref().unwrap_or("")),
            direction,
        ),
        ScriptSortKey::Used => apply_direction(
            left.1.owned_knowledge_sum.cmp(&right.1.owned_knowledge_sum),
            direction,
        ),
        ScriptSortKey::Capacity => apply_direction(
            left.1.owned_capacity_sum.cmp(&right.1.owned_capacity_sum),
            direction,
        ),
        ScriptSortKey::UsedRatio => compare_used_ratio(
            used_ratio_for_family_sort(&left.1),
            used_ratio_for_family_sort(&right.1),
            direction,
        ),
        ScriptSortKey::LiveCells => apply_direction(
            left.1.live_cells_count.cmp(&right.1.live_cells_count),
            direction,
        ),
        ScriptSortKey::Cells => {
            apply_direction(left.1.cells_count.cmp(&right.1.cells_count), direction)
        }
    };

    if compared != Ordering::Equal {
        return compared;
    }

    family_display_name(&left.1)
        .cmp(family_display_name(&right.1))
        .then_with(|| left.0.cmp(&right.0))
}

fn script_family_to_response(
    state: &AppState,
    family_id: &str,
    info: &ckbadger_store::types::ScriptFamilyInfo,
    code_classes: Vec<ScriptCodeClassTotalResponse>,
) -> Result<ScriptFamilyListItemResponse, ApiRouteError> {
    let (owned_capacity, owned_knowledge) = checked_family_totals(info, "script family response")?;
    Ok(ScriptFamilyListItemResponse {
        family_id: family_id.to_string(),
        name: crate::utils::family_name(info).to_string(),
        description: info.description.clone(),
        script_kind: script_kind_for_family(state, info)?,
        deprecated: info.deprecated,
        website: info.website.clone(),
        live_cells_count: info.live_cells_count,
        cells_count: info.cells_count,
        owned_capacity_sum: owned_capacity.to_string(),
        owned_knowledge_sum: owned_knowledge.to_string(),
        versions_count: info.versions_count,
        code_classes,
        first_deployed_at: None,
    })
}

/// A family's earliest code cell over all its versions: each version's first
/// code cell from [`first_code_cell_deployment`] (the code index alone),
/// earliest by block, transaction index and output index.
fn family_first_deployment(
    state: &AppState,
    versions: &[&(Vec<u8>, ckbadger_store::types::ScriptVersionInfo)],
) -> anyhow::Result<Option<ScriptFirstDeploymentResponse>> {
    let mut first: Option<(FirstCodeCellDeployment, &[u8])> = None;
    for (version_hash, _) in versions {
        let Some(deployment) = first_code_cell_deployment(state, version_hash)? else {
            continue;
        };
        let key = |d: &FirstCodeCellDeployment| (d.block_number, d.tx_index, d.output_index);
        if first
            .as_ref()
            .is_none_or(|(best, _)| key(&deployment) < key(best))
        {
            first = Some((deployment, version_hash.as_slice()));
        }
    }
    Ok(
        first.map(|(deployment, version_hash)| ScriptFirstDeploymentResponse {
            block_number: deployment.block_number,
            timestamp_ms: deployment.timestamp_ms,
            version_hash: format!("0x{}", hex::encode(version_hash)),
        }),
    )
}

/// A `/scripts?search=` term: `0x` + hex digits is a code-hash prefix (any
/// version data hash or registered reference hash of the family, or a
/// declared retired Type ID reference the family has at the synced block, by
/// the one membership); anything else is a case-insensitive name substring.
enum ScriptSearch {
    CodeHashPrefix(String),
    Name(String),
}

impl ScriptSearch {
    fn parse(raw: &str) -> Self {
        let lower = raw.to_lowercase();
        match lower.strip_prefix("0x") {
            Some(hex) if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
                ScriptSearch::CodeHashPrefix(hex.to_string())
            }
            _ => ScriptSearch::Name(lower),
        }
    }

    fn matches(
        &self,
        family_id: &str,
        info: &ckbadger_store::types::ScriptFamilyInfo,
        versions: &[&(Vec<u8>, ckbadger_store::types::ScriptVersionInfo)],
        membership: &ScriptFamilyMembershipIndex,
    ) -> bool {
        match self {
            ScriptSearch::Name(pattern) => info.name.to_lowercase().contains(pattern),
            ScriptSearch::CodeHashPrefix(prefix) => {
                versions.iter().any(|(hash, version)| {
                    hex::encode(hash).starts_with(prefix)
                        || version
                            .registered_references
                            .iter()
                            .any(|(reference, _)| hex::encode(reference).starts_with(prefix))
                }) || membership.declared_references().any(|(reference, family)| {
                    family == family_id && hex::encode(reference).starts_with(prefix)
                })
            }
        }
    }
}

fn reference_totals(info: &ckbadger_store::types::ScriptReferenceInfo) -> (i64, i64, i128, i128) {
    (
        info.lock_live_cells_count + info.type_live_cells_count,
        info.lock_cells_count + info.type_cells_count,
        info.lock_owned_capacity_sum + info.type_owned_capacity_sum,
        info.lock_owned_knowledge_sum + info.type_owned_knowledge_sum,
    )
}

fn reference_info_to_response(
    state: &AppState,
    member: &FamilyMemberForm,
    observed_type_ids: &HashSet<Vec<u8>>,
) -> Result<ScriptObservedReferenceResponse, ApiRouteError> {
    let info = &member.info;
    let (live_cells_count, cells_count, owned_capacity_sum, owned_knowledge_sum) =
        reference_totals(info);
    if owned_capacity_sum < 0 || owned_knowledge_sum < 0 || owned_knowledge_sum > owned_capacity_sum
    {
        return Err(ApiError::internal(format!(
            "invalid script reference totals while building family detail: reference_hash=0x{}, hash_type={}, owned_capacity_sum={}, owned_knowledge_sum={}",
            hex::encode(&info.reference_hash),
            info.hash_type,
            owned_capacity_sum,
            owned_knowledge_sum
        )));
    }
    Ok(ScriptObservedReferenceResponse {
        reference_hash: format!("0x{}", hex::encode(&info.reference_hash)),
        hash_type: hash_type_to_string(info.hash_type)
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "invalid hash type {} for reference 0x{}",
                    info.hash_type,
                    hex::encode(&info.reference_hash)
                ))
            })?
            .to_string(),
        live_cells_count,
        cells_count,
        owned_capacity_sum: owned_capacity_sum.to_string(),
        owned_knowledge_sum: owned_knowledge_sum.to_string(),
        current_version_hash: member
            .current_version_hash
            .as_ref()
            .map(|hash| format!("0x{}", hex::encode(hash))),
        custody: reference_custody(
            state,
            member,
            observed_type_ids.contains(&member.reference_hash),
            CustodyEvidence::Full,
        )?,
    })
}

fn class_totals_for_members(
    state: &AppState,
    members: &[FamilyMemberForm],
    observed_type_ids: &HashSet<Vec<u8>>,
) -> Result<Vec<ScriptCodeClassTotalResponse>, ApiRouteError> {
    let mut totals: BTreeMap<String, (i64, i128, i64)> = BTreeMap::new();
    for member in members {
        let capacity = member.info.lock_owned_capacity_sum;
        if capacity < 0 || member.info.lock_live_cells_count < 0 {
            return Err(ApiError::internal(format!(
                "negative lock usage for script reference 0x{} hash_type={}",
                hex::encode(&member.reference_hash),
                member.hash_type
            )));
        }
        // The class alone: a class total needs no evidence beyond it.
        let custody = reference_custody(
            state,
            member,
            observed_type_ids.contains(&member.reference_hash),
            CustodyEvidence::ClassOnly,
        )?;
        let entry = totals.entry(custody.class).or_default();
        entry.0 = entry
            .0
            .checked_add(member.info.lock_live_cells_count)
            .ok_or_else(|| ApiError::internal("script class lock-cell count overflow"))?;
        entry.1 = entry
            .1
            .checked_add(capacity)
            .ok_or_else(|| ApiError::internal("script class capacity overflow"))?;
        entry.2 += 1;
    }
    Ok(totals
        .into_iter()
        .map(|(class, (lock_cells_count, capacity, reference_count))| {
            ScriptCodeClassTotalResponse {
                class,
                lock_cells_count,
                lock_owned_capacity_sum: capacity.to_string(),
                reference_count,
                family_count: None,
            }
        })
        .collect())
}

fn family_classes_for_list(
    state: &AppState,
    versions: &[(Vec<u8>, ckbadger_store::types::ScriptVersionInfo)],
    membership: &ScriptFamilyMembershipIndex,
    included_families: &HashSet<String>,
) -> Result<HashMap<String, Vec<ScriptCodeClassTotalResponse>>, ApiRouteError> {
    let allowed_versions: HashSet<Vec<u8>> =
        versions.iter().map(|(hash, _)| hash.clone()).collect();
    let registered = registered_reference_set(versions);
    let observed_type_ids = observed_type_id_references_from_versions(versions);
    let references = state.store.list_script_reference_infos().map_err(|e| {
        ApiError::internal(format!("list script references for class summary: {e}"))
    })?;
    let mut members_by_family: HashMap<String, Vec<FamilyMemberForm>> = HashMap::new();
    for ((reference_hash, hash_type), info) in references {
        let (family_id, member) = resolve_member_form(
            state,
            membership,
            &allowed_versions,
            &observed_type_ids,
            reference_hash,
            hash_type,
            info,
        )?;
        if family_id.is_none()
            && member.current_version_hash.is_none()
            && !member.runs_several
            && registered.contains(&(member.hash_type, member.reference_hash.clone()))
        {
            return Err(ApiError::internal(format!("script list registered reference 0x{} type {} lacks current binding and family lineage", hex::encode(&member.reference_hash), member.hash_type)));
        }
        if let Some(family_id) = family_id.filter(|id| included_families.contains(id)) {
            members_by_family.entry(family_id).or_default().push(member);
        }
    }
    members_by_family
        .into_iter()
        .map(|(family, members)| {
            Ok((
                family,
                class_totals_for_members(state, &members, &observed_type_ids)?,
            ))
        })
        .collect()
}

fn checked_version_totals(
    version_hash: &[u8],
    info: &ckbadger_store::types::ScriptVersionInfo,
    context: &str,
) -> Result<(i64, i64, i128, i128, i128, i128), ApiRouteError> {
    let (
        cells_count,
        live_cells_count,
        capacity_sum,
        owned_capacity_sum,
        used_capacity_sum,
        owned_knowledge_sum,
    ) = version_totals(info);

    if capacity_sum < 0 {
        return Err(ApiError::internal(format!(
            "negative capacity in {}: version_hash=0x{}, value={}",
            context,
            hex::encode(version_hash),
            capacity_sum
        )));
    }
    if used_capacity_sum < 0 {
        return Err(ApiError::internal(format!(
            "negative used capacity in {}: version_hash=0x{}, value={}",
            context,
            hex::encode(version_hash),
            used_capacity_sum
        )));
    }
    if used_capacity_sum > capacity_sum {
        return Err(ApiError::internal(format!(
            "used capacity exceeds total in {}: version_hash=0x{}, used={}, capacity={}",
            context,
            hex::encode(version_hash),
            used_capacity_sum,
            capacity_sum
        )));
    }
    if owned_capacity_sum < 0 {
        return Err(ApiError::internal(format!(
            "negative live capacity in {}: version_hash=0x{}, value={}",
            context,
            hex::encode(version_hash),
            owned_capacity_sum
        )));
    }
    if owned_knowledge_sum < 0 {
        return Err(ApiError::internal(format!(
            "negative live common knowledge size in {}: version_hash=0x{}, value={}",
            context,
            hex::encode(version_hash),
            owned_knowledge_sum
        )));
    }
    if owned_knowledge_sum > owned_capacity_sum {
        return Err(ApiError::internal(format!(
            "live common knowledge size exceeds total in {}: version_hash=0x{}, used={}, capacity={}",
            context,
            hex::encode(version_hash),
            owned_knowledge_sum,
            owned_capacity_sum
        )));
    }

    Ok((
        cells_count,
        live_cells_count,
        capacity_sum,
        owned_capacity_sum,
        used_capacity_sum,
        owned_knowledge_sum,
    ))
}

/// The time of the block that consumed a code cell of `version_hash` (the
/// history's consumption event; a creation's time is its code index row's).
fn consumption_timestamp(
    state: &AppState,
    version_hash: &[u8],
    consumed_at_block: i64,
) -> Result<i64, ApiRouteError> {
    let header = state
        .store
        .get_block_header(consumed_at_block)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "missing block header of a code cell's consuming block while building script \
                 history: version_hash=0x{}, consumed_at_block={}",
                hex::encode(version_hash),
                consumed_at_block
            ))
        })?;

    Ok(header.timestamp)
}

pub(crate) struct FirstCodeCellDeployment {
    pub tx_hash: Vec<u8>,
    pub tx_index: i32,
    pub output_index: i16,
    pub block_number: i64,
    pub timestamp_ms: i64,
}

/// THE first deployment of a version (the list, the family page, the
/// `/hardforks` marker): its earliest code cell by block, transaction index
/// and output index, from the code index alone (lane "scripts list": no
/// payload, no transaction lookup, no header). That the row's cell carries
/// the version and that its transaction index lies inside its block are
/// held against the chain by verify (`code_index_values_match_chain`).
pub(crate) fn first_code_cell_deployment(
    state: &AppState,
    version_hash: &[u8],
) -> anyhow::Result<Option<FirstCodeCellDeployment>> {
    let Some(first) = state.store.first_code_cell_of_version(version_hash)? else {
        return Ok(None);
    };
    let tx_index = i32::try_from(first.place.tx_index).map_err(|_| {
        anyhow::anyhow!(
            "script deployment transaction index {} exceeds i32: version_hash=0x{}, code_cell=0x{}:{}",
            first.place.tx_index,
            hex::encode(version_hash),
            hex::encode(&first.tx_hash),
            first.output_index
        )
    })?;
    let timestamp_ms = i64::try_from(first.place.timestamp_ms).map_err(|_| {
        anyhow::anyhow!(
            "script deployment timestamp {} exceeds i64: version_hash=0x{}, code_cell=0x{}:{}",
            first.place.timestamp_ms,
            hex::encode(version_hash),
            hex::encode(&first.tx_hash),
            first.output_index
        )
    })?;
    Ok(Some(FirstCodeCellDeployment {
        tx_hash: first.tx_hash,
        tx_index,
        output_index: first.output_index,
        block_number: first.block_number,
        timestamp_ms,
    }))
}

/// A version's code cells (sorted), each consumed one's marker and the hash of
/// the transaction that consumed it.
struct VersionCells {
    code_cells: Vec<VersionCodeCell>,
    consumed: Vec<Option<ckbadger_store::ConsumedCellInfo>>,
    consumers: Vec<Option<[u8; 32]>>,
}

/// The code cells of each version in `version_hashes`, in order: per version
/// its cells and their consumed markers, then the consumers of every
/// version's consumed cells with one `consumer_tx_hashes` read for the
/// response.
fn versions_code_cells(
    state: &AppState,
    version_hashes: &[&[u8]],
) -> Result<Vec<VersionCells>, ApiRouteError> {
    let mut versions = Vec::with_capacity(version_hashes.len());
    for version_hash in version_hashes {
        let mut code_cells =
            list_version_code_cells(&state.store, &state.append_only_store, version_hash).map_err(
                |e| {
                    ApiError::internal(format!(
                        "code cells of version 0x{}: {e:#}",
                        hex::encode(version_hash)
                    ))
                },
            )?;
        sort_code_cells(&mut code_cells);
        let consumed = consumed_code_cells(state, &code_cells)?;
        versions.push((code_cells, consumed));
    }
    let positions: Vec<(i64, i32)> = versions
        .iter()
        .flat_map(|(_, consumed)| consumed.iter().flatten())
        .map(|consumed| consumed.consumer_position())
        .collect();
    let mut consumers = state
        .store
        .consumer_tx_hashes(&positions)
        .map_err(|e| ApiError::internal(format!("consumers of script code cells: {e:#}")))?
        .into_iter();
    versions
        .into_iter()
        .map(|(code_cells, consumed)| {
            let consumers = consumed
                .iter()
                .map(|consumed| match consumed {
                    Some(_) => consumers.next().map(Some).ok_or_else(|| {
                        ApiError::internal("code cell consumer resolution came up short")
                    }),
                    None => Ok(None),
                })
                .collect::<Result<Vec<_>, ApiRouteError>>()?;
            Ok(VersionCells {
                code_cells,
                consumed,
                consumers,
            })
        })
        .collect()
}

/// The consumed marker of every consumed code cell (`None` for a live one).
fn consumed_code_cells(
    state: &AppState,
    code_cells: &[VersionCodeCell],
) -> Result<Vec<Option<ckbadger_store::ConsumedCellInfo>>, ApiRouteError> {
    code_cells
        .iter()
        .map(|(tx_hash, output_index, _, is_live, _)| {
            if *is_live {
                return Ok(None);
            }
            state
                .store
                .get_consumed_cell_info(tx_hash, *output_index, &state.append_only_store)
                .map_err(|e| {
                    ApiError::internal(format!(
                        "consumed code cell 0x{}:{}: {e}",
                        hex::encode(tx_hash),
                        output_index
                    ))
                })?
                .ok_or_else(|| {
                    ApiError::internal(format!(
                        "indexed dead code cell is missing consumed marker: 0x{}:{}",
                        hex::encode(tx_hash),
                        output_index
                    ))
                })
                .map(Some)
        })
        .collect()
}

fn script_version_deployments(
    state: &AppState,
    version_hash: &[u8],
    cells: &VersionCells,
) -> Result<Vec<ScriptVersionDeploymentResponse>, ApiRouteError> {
    cells
        .code_cells
        .iter()
        .zip(&cells.consumed)
        .zip(&cells.consumers)
        .map(
            |(((tx_hash, output_index, cell, is_live, place), consumed), consumer)| {
                let type_script_hash = cell.type_script_hash();
                let hash_type = if type_script_hash.is_some() {
                    "type".to_string()
                } else {
                    "data".to_string()
                };
                let type_reference_hash =
                    type_script_hash.map(|hash| format!("0x{}", hex::encode(hash)));

                let lock = code_cell_lock(&cell.cell)?;
                let mut custody = classify_code_cell_lock(&lock)?;
                mark_never_signed_if_proven(state, &lock, &mut custody)?;
                attach_multisig_witness(
                    state,
                    tx_hash,
                    *output_index,
                    &cell.cell,
                    consumer.as_ref().map(|hash| hash.as_slice()),
                    &mut custody,
                )?;

                Ok(ScriptVersionDeploymentResponse {
                    hash_type,
                    type_reference_hash,
                    data_reference_hash: format!("0x{}", hex::encode(version_hash)),
                    code_cell_tx_hash: format!("0x{}", hex::encode(tx_hash)),
                    code_cell_output_index: i32::from(*output_index),
                    // the code cell's creation time: its code index row's
                    deployed_at: i64::try_from(place.timestamp_ms).map_err(|_| {
                        ApiError::internal(format!(
                            "code cell 0x{}:{output_index} block time {} exceeds i64",
                            hex::encode(tx_hash),
                            place.timestamp_ms
                        ))
                    })?,
                    created_at_block: cell.created_at_block,
                    status: if *is_live { "live" } else { "consumed" }.to_string(),
                    consumed_at_block: consumed.as_ref().map(|c| c.consumed_at_block),
                    consumed_by_tx: consumer.map(|hash| format!("0x{}", hex::encode(hash))),
                    custody,
                    consumed_tx_index: consumed.as_ref().map(|c| c.consumer_position().1),
                    created_tx_index: i32::try_from(place.tx_index).map_err(|_| {
                        ApiError::internal(format!(
                            "code cell 0x{}:{output_index} transaction index {} exceeds i32",
                            hex::encode(tx_hash),
                            place.tx_index
                        ))
                    })?,
                })
            },
        )
        .collect()
}

/// Family provenance survives retirement; a current binary binding may not.
struct FamilyMemberForm {
    reference_hash: Vec<u8>,
    hash_type: u8,
    current_version_hash: Option<Vec<u8>>,
    /// A generic type reference whose live code cells hold several binaries:
    /// it has no current binary, and a family only where all are one family's
    /// versions (the lead's ruling), so missing a family is no lost binding.
    runs_several: bool,
    info: ckbadger_store::types::ScriptReferenceInfo,
}

fn resolve_member_form(
    state: &AppState,
    membership: &ScriptFamilyMembershipIndex,
    allowed_versions: &HashSet<Vec<u8>>,
    observed_type_ids: &HashSet<Vec<u8>>,
    reference_hash: Vec<u8>,
    hash_type: u8,
    info: ckbadger_store::types::ScriptReferenceInfo,
) -> Result<(Option<String>, FamilyMemberForm), ApiRouteError> {
    // THE family of a form (`utils::reference_form_family`), the rule every
    // script name reads too: counting and naming agree by construction. A
    // generic reference may have no current binary (retired or ambiguous),
    // while the indexed binding still identifies the family of its historical
    // usage; that binding is never presented as the current executable.
    let form = crate::utils::reference_form_family(
        &state.store,
        membership,
        &|hash| allowed_versions.contains(hash),
        observed_type_ids.contains(&reference_hash),
        &reference_hash,
        hash_type,
    )
    .map_err(|e| {
        ApiError::internal(format!(
            "resolve family for script reference 0x{} type {}: {e:#}",
            hex::encode(&reference_hash),
            hash_type
        ))
    })?;
    let family_id = form.family_id.map(str::to_string);
    let current_version_hash = form.current_version_hash;
    Ok((
        family_id,
        FamilyMemberForm {
            reference_hash,
            hash_type,
            current_version_hash,
            runs_several: form.runs_several,
            info,
        },
    ))
}

fn registered_reference_set(
    versions: &[(Vec<u8>, ckbadger_store::types::ScriptVersionInfo)],
) -> HashSet<(u8, Vec<u8>)> {
    versions
        .iter()
        .flat_map(|(_, info)| {
            info.registered_references
                .iter()
                .map(|(reference, hash_type)| (*hash_type, reference.clone()))
        })
        .collect()
}

/// Enumerate family provenance independently of current binary resolution.
/// Charts include retired references; version rows include only current bindings.
/// The indexer and API share the same family membership operator.
fn family_member_reference_forms(
    state: &AppState,
    membership_context: &str,
    family_id: Option<&str>,
    allowed_versions: &HashSet<Vec<u8>>,
    registered_references: &HashSet<(u8, Vec<u8>)>,
) -> Result<(Vec<FamilyMemberForm>, HashSet<Vec<u8>>), ApiRouteError> {
    let versions = state
        .store
        .list_script_versions()
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let families = state
        .store
        .list_script_families()
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let membership = crate::utils::script_membership(
        &state.store,
        &versions,
        families.iter().map(|(_, family)| family),
    )
    .map_err(|e| ApiError::internal(e.to_string()))?;
    let observed_type_ids = observed_type_id_references_from_versions(&versions);
    let mut members = Vec::new();
    for ((reference_hash, hash_type), info) in state
        .store
        .list_script_reference_infos()
        .map_err(|e| ApiError::internal(e.to_string()))?
    {
        let (resolved_family, member) = resolve_member_form(
            state,
            &membership,
            allowed_versions,
            &observed_type_ids,
            reference_hash,
            hash_type,
            info,
        )?;
        let is_member = match family_id {
            Some(family_id) => resolved_family.as_deref() == Some(family_id),
            None => member
                .current_version_hash
                .as_ref()
                .is_some_and(|hash| allowed_versions.contains(hash)),
        };
        if !is_member {
            if member.current_version_hash.is_none()
                && !member.runs_several
                && registered_references
                    .contains(&(member.hash_type, member.reference_hash.clone()))
            {
                return Err(ApiError::internal(format!(
                    "script family detail is missing reference->version mapping: context={}, reference_hash=0x{}, hash_type={}",
                    membership_context, hex::encode(&member.reference_hash), member.hash_type
                )));
            }
            continue;
        }
        // A registered Type ID of this family may run another family's
        // binary (lane X: the family rule): its form is the family's member
        // while its code is not one of the family's versions. Any other form
        // runs a version of its own family.
        let registered_type_id_of_family = member.hash_type == 1
            && family_id.is_some()
            && membership.registered_type_id_family(&member.reference_hash) == family_id;
        if !registered_type_id_of_family
            && member
                .current_version_hash
                .as_ref()
                .is_some_and(|hash| !allowed_versions.contains(hash))
        {
            return Err(ApiError::internal(format!(
                "script family membership resolved to an unlisted version: context={}, reference_hash=0x{}, hash_type={}",
                membership_context, hex::encode(&member.reference_hash), member.hash_type
            )));
        }
        members.push(member);
    }
    Ok((members, observed_type_ids))
}

fn observed_references_by_version(
    state: &AppState,
    family_id: &str,
    versions: &[(Vec<u8>, ckbadger_store::types::ScriptVersionInfo)],
) -> Result<
    (
        HashMap<Vec<u8>, Vec<ScriptObservedReferenceResponse>>,
        Vec<ScriptObservedReferenceResponse>,
        Vec<FamilyMemberForm>,
        HashSet<Vec<u8>>,
    ),
    ApiRouteError,
> {
    let mut by_version: HashMap<Vec<u8>, Vec<ScriptObservedReferenceResponse>> = HashMap::new();
    let mut all_references = Vec::new();
    let allowed_versions: HashSet<Vec<u8>> = versions
        .iter()
        .map(|(version_hash, _)| version_hash.clone())
        .collect();
    let registered_references = registered_reference_set(versions);

    let (members, observed_type_ids) = family_member_reference_forms(
        state,
        family_id,
        Some(family_id),
        &allowed_versions,
        &registered_references,
    )?;
    for member in &members {
        let response = reference_info_to_response(state, member, &observed_type_ids)?;
        if let Some(version_hash) = &member.current_version_hash {
            by_version
                .entry(version_hash.clone())
                .or_default()
                .push(response.clone());
        }
        all_references.push(response);
    }

    for references in by_version.values_mut() {
        references.sort_by(|left, right| {
            right
                .live_cells_count
                .cmp(&left.live_cells_count)
                .then_with(|| right.cells_count.cmp(&left.cells_count))
                .then_with(|| left.hash_type.cmp(&right.hash_type))
                .then_with(|| left.reference_hash.cmp(&right.reference_hash))
        });
    }

    all_references.sort_by(|a, b| {
        a.reference_hash
            .cmp(&b.reference_hash)
            .then_with(|| a.hash_type.cmp(&b.hash_type))
    });
    Ok((by_version, all_references, members, observed_type_ids))
}

fn load_script_family_by_name(
    state: &AppState,
    name: &str,
) -> Result<(String, ckbadger_store::types::ScriptFamilyInfo), ApiRouteError> {
    let family_id = state
        .store
        .get_script_family_id_by_name(name)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Script not found"))?;
    let family = state
        .store
        .get_script_family(&family_id)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "script family name index points to missing family: name={}, family_id={}",
                name, family_id
            ))
        })?;

    if family.family_id != family_id {
        return Err(ApiError::internal(format!(
            "script family record mismatch while resolving family by name: name={}, indexed_family_id={}, record_family_id={}",
            name, family_id, family.family_id
        )));
    }

    Ok((family_id, family))
}

fn load_family_versions(
    state: &Arc<AppState>,
    family_id: &str,
) -> Result<Vec<(Vec<u8>, ckbadger_store::types::ScriptVersionInfo)>, ApiRouteError> {
    let version_hashes = state
        .store
        .list_script_version_hashes_by_family(family_id)
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let mut versions = Vec::with_capacity(version_hashes.len());
    for version_hash in version_hashes {
        // The family index, binding, and mutable version counters must all
        // come from this request's pinned canonical read view.
        let version_info = state
            .store
            .get_script_version(&version_hash)
            .map_err(|e| ApiError::internal(e.to_string()))?
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "script family references missing version: family_id={}, version_hash=0x{}",
                    family_id,
                    hex::encode(&version_hash)
                ))
            })?;

        if version_info.family_id.as_deref() != Some(family_id) {
            return Err(ApiError::internal(format!(
                "script version family mismatch while building family detail: family_id={}, version_hash=0x{}, version_family_id={:?}",
                family_id,
                hex::encode(&version_hash),
                version_info.family_id
            )));
        }

        versions.push((version_hash, version_info));
    }

    Ok(versions)
}

/// What a code cell's binary is, by the scripts registry (R-9, SC-K5): the
/// family whose version it is, and which version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeCellIdentity {
    /// The registry family's name.
    pub script_name: String,
    /// The binary's data hash: the version's identity.
    pub version_hash: String,
    /// The version's place among the family's versions in deployment order
    /// (v1 = first deployed; [`family_version_numbers`]). `null` only while
    /// the binary has no indexed code cell yet (a pending deployment).
    pub version: Option<usize>,
}

/// Per-request memo of [`family_version_numbers`], by family id.
#[derive(Default)]
pub(crate) struct FamilyVersionNumbers(HashMap<String, HashMap<Vec<u8>, usize>>);

/// The registry family version a cell with `data` holds, if any: its data
/// hash is a script version bound to a family (registered, or observed on the
/// family's Type ID lineage). Empty data and binaries no family claims are
/// not code cells of any script.
pub(crate) fn code_cell_identity(
    state: &Arc<AppState>,
    data: &[u8],
    memo: &mut FamilyVersionNumbers,
) -> Result<Option<CodeCellIdentity>, ApiRouteError> {
    if data.is_empty() {
        return Ok(None);
    }
    let version_hash = ckb_hash::blake2b_256(data).to_vec();
    let Some(info) = state
        .store
        .get_script_version(&version_hash)
        .map_err(|e| ApiError::internal(e.to_string()))?
    else {
        return Ok(None);
    };
    let Some(family_id) = info.family_id.as_deref() else {
        return Ok(None);
    };
    let family = state
        .store
        .get_script_family(family_id)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "script version 0x{} points to missing family {family_id}",
                hex::encode(&version_hash)
            ))
        })?;
    if !memo.0.contains_key(family_id) {
        let numbers = family_version_numbers(state, family_id)?;
        memo.0.insert(family_id.to_string(), numbers);
    }
    Ok(Some(CodeCellIdentity {
        script_name: crate::utils::family_name(&family).to_string(),
        version: memo.0[family_id].get(&version_hash).copied(),
        version_hash: format!("0x{}", hex::encode(&version_hash)),
    }))
}

/// The family's versions numbered in deployment order: by each version's
/// first indexed code cell (block, transaction index, output index), from 1.
/// A version with no indexed code cell has no number.
pub(crate) fn family_version_numbers(
    state: &Arc<AppState>,
    family_id: &str,
) -> Result<HashMap<Vec<u8>, usize>, ApiRouteError> {
    let mut deployed = Vec::new();
    for (version_hash, _) in load_family_versions(state, family_id)? {
        if let Some(first) = first_code_cell_deployment(state, &version_hash)
            .map_err(|e| ApiError::internal(e.to_string()))?
        {
            deployed.push((
                (first.block_number, first.tx_index, first.output_index),
                version_hash,
            ));
        }
    }
    deployed.sort();
    Ok(deployed
        .into_iter()
        .enumerate()
        .map(|(index, (_, version_hash))| (version_hash, index + 1))
        .collect())
}

/// `cells` is the version's [`versions_code_cells`] entry (read for the whole
/// response); `family` the row of the version's family (`None` for a version
/// with no family). Its name and words are the family's
/// ([`crate::utils::version_words`]); a version with no family is named by its
/// hash and has no words.
fn script_version_to_detail_response(
    state: &AppState,
    version_hash: &[u8],
    info: &ckbadger_store::types::ScriptVersionInfo,
    family: Option<&ckbadger_store::types::ScriptFamilyInfo>,
    observed_references: Vec<ScriptObservedReferenceResponse>,
    cells: VersionCells,
    deployed_under_other_families: Vec<crate::response::ScriptDeploymentUnderOtherFamilyResponse>,
) -> Result<ScriptVersionDetailResponse, ApiRouteError> {
    let words = crate::utils::version_words(version_hash, info, family)
        .map_err(|error| ApiError::internal(format!("{error:#}")))?;
    let (cells_count, live_cells_count, _, owned_capacity_sum, _, owned_knowledge_sum) =
        checked_version_totals(version_hash, info, "script family detail")?;
    let code_cells = &cells.code_cells;

    let first = first_code_cell_deployment(state, version_hash)
        .map_err(|error| ApiError::internal(error.to_string()))?;
    let deployed_at = first.as_ref().map(|deployment| deployment.timestamp_ms);
    let first_position = first
        .as_ref()
        .map(|deployment| (deployment.block_number, deployment.tx_index));
    let code_cells_live_count = code_cells
        .iter()
        .filter(|(_, _, _, is_live, _)| *is_live)
        .count() as i64;
    let code_cells_total = code_cells.len() as i64;
    let deployments = script_version_deployments(state, version_hash, &cells)?;

    Ok(ScriptVersionDetailResponse {
        version_hash: format!("0x{}", hex::encode(version_hash)),
        name: words
            .as_ref()
            .map(|words| words.name.clone())
            .unwrap_or_else(|| format!("0x{}", hex::encode(version_hash))),
        description: words.as_ref().and_then(|words| words.description.clone()),
        script_kind: version_script_kind(info),
        website: words.as_ref().and_then(|words| words.website.clone()),
        deprecated: info.deprecated,
        // Registered for the family whose page lists it (lane X: one rule).
        registered: crate::utils::is_registered_for_reference(
            version_hash,
            info,
            family.map(|family| family.family_id.as_str()),
        )
        .map_err(|error| ApiError::internal(format!("{error:#}")))?,
        canonical_reference_hash: info
            .canonical_reference_hash
            .as_ref()
            .map(|hash| format!("0x{}", hex::encode(hash))),
        canonical_hash_type: info
            .canonical_hash_type
            .and_then(hash_type_to_string)
            .map(str::to_string),
        deployed_at,
        first_deployed_block: first_position.map(|(block, _)| block),
        first_deployed_tx_index: first_position.map(|(_, index)| index),
        live_cells_count,
        cells_count,
        owned_capacity_sum: owned_capacity_sum.to_string(),
        owned_knowledge_sum: owned_knowledge_sum.to_string(),
        code_cells_live_count,
        code_cells_total,
        deployments,
        references: observed_references,
        deployed_under_other_families,
    })
}

/// The deployment history of `family_versions`: each version's code cells as deployments
/// (`deployments`, [`script_version_deployments`], in the order of `family_versions`). A marker
/// names no script: the history reads nothing of a version's family (lane I6B fix round, R6).
fn script_history(
    state: &AppState,
    family_versions: &[(Vec<u8>, ckbadger_store::types::ScriptVersionInfo)],
    deployments: &[&[ScriptVersionDeploymentResponse]],
) -> Result<Vec<ScriptHistoryMarkerResponse>, ApiRouteError> {
    fn calendar(state: &AppState, block_number: i64) -> Result<(i64, String), ApiRouteError> {
        let header = state
            .store
            .get_block_header(block_number)
            .map_err(|e| ApiError::internal(format!("script history block {block_number}: {e}")))?
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "script history missing block header {block_number}"
                ))
            })?;
        let indexed_day = ckbadger_common::stats_bucket::stats_day(header.chain_time_ms)
            .map_err(|e| {
                ApiError::internal(format!(
                    "script history block {block_number} invalid chain time: {e}"
                ))
            })?
            .format("%Y-%m-%d")
            .to_string();
        Ok((header.chain_time_ms, indexed_day))
    }
    if family_versions.len() != deployments.len() {
        return Err(ApiError::internal(format!(
            "script history: {} versions but the deployments of {}",
            family_versions.len(),
            deployments.len()
        )));
    }
    let mut history = Vec::new();
    for ((version_hash, info), deployments) in family_versions.iter().zip(deployments) {
        let version_hex = format!("0x{}", hex::encode(version_hash));
        if let Some(other) = deployments
            .iter()
            .find(|deployment| deployment.data_reference_hash != version_hex)
        {
            return Err(ApiError::internal(format!(
                "script history: the deployments of version {version_hex} hold a code cell of {}",
                other.data_reference_hash
            )));
        }
        // The version's code cells as the Type ID entry reading reads them
        // (polish lane H3, fix rounds: one reading for this route and
        // `/hardforks`, `utils::type_id_entries`; each asks its own question).
        let candidates = deployments
            .iter()
            .map(|deployment| {
                let decode = |hex_hash: &str| {
                    hex::decode(hex_hash.trim_start_matches("0x"))
                        .map_err(|e| ApiError::internal(e.to_string()))
                };
                Ok(crate::utils::type_id_entries::EntryCandidate {
                    tx_hash: decode(&deployment.code_cell_tx_hash)?,
                    output_index: i16::try_from(deployment.code_cell_output_index).map_err(
                        |_| {
                            ApiError::internal(format!(
                                "code cell output index {} exceeds i16",
                                deployment.code_cell_output_index
                            ))
                        },
                    )?,
                    block: deployment.created_at_block,
                    tx_index: u32::try_from(deployment.created_tx_index).map_err(|_| {
                        ApiError::internal(format!(
                            "code cell 0x{}:{} transaction index {} is negative",
                            deployment.code_cell_tx_hash,
                            deployment.code_cell_output_index,
                            deployment.created_tx_index
                        ))
                    })?,
                    type_script_hash: deployment
                        .type_reference_hash
                        .as_deref()
                        .map(|hash| {
                            <[u8; 32]>::try_from(decode(hash)?).map_err(|_| {
                                ApiError::internal(format!(
                                    "type script hash {hash} is not 32 bytes"
                                ))
                            })
                        })
                        .transpose()?,
                })
            })
            .collect::<Result<Vec<_>, ApiRouteError>>()?;
        for (deployment, candidate) in deployments.iter().zip(&candidates) {
            let mut references: Vec<(String, String)> = Vec::new();
            if let Some(type_hash) = &deployment.type_reference_hash {
                // a "deployed by type" marker: every code cell one of the
                // version's Type ID entries stands for (a block can create
                // several under its Type ID; each is a deployment, with its
                // own consumption)
                if info.type_id_deployments.iter().any(|(reference, block)| {
                    crate::utils::type_id_entries::type_id_entry_cells(
                        &candidates,
                        reference,
                        *block,
                    )
                    .contains(&candidate)
                }) {
                    references.push((type_hash.clone(), "type".to_string()));
                }
            }
            for (reference, hash_type) in &info.registered_references {
                if matches!(hash_type, 0 | 2 | 4) && reference == version_hash {
                    references.push((
                        format!("0x{}", hex::encode(reference)),
                        hash_type_to_string(*hash_type)
                            .ok_or_else(|| {
                                ApiError::internal(format!(
                                    "invalid registered hash type {}",
                                    hash_type
                                ))
                            })?
                            .to_string(),
                    ));
                }
            }
            for (reference_hash, hash_type) in references {
                let (chain_time_ms, indexed_day) = calendar(state, deployment.created_at_block)?;
                // the creating transaction's index: the code index row's
                let tx_index = deployment.created_tx_index;
                history.push(ScriptHistoryMarkerResponse {
                    reference_hash: reference_hash.clone(),
                    hash_type: hash_type.clone(),
                    version_hash: Some(version_hex.clone()),
                    event: "deployed".to_string(),
                    block_number: deployment.created_at_block,
                    tx_index: Some(tx_index),
                    timestamp: deployment.deployed_at,
                    chain_time_ms,
                    indexed_day,
                    code_cell_tx_hash: deployment.code_cell_tx_hash.clone(),
                    code_cell_output_index: deployment.code_cell_output_index,
                    event_tx_hash: deployment.code_cell_tx_hash.clone(),
                    custody: deployment.custody.clone(),
                });
                if let Some(block_number) = deployment.consumed_at_block {
                    let (chain_time_ms, indexed_day) = calendar(state, block_number)?;
                    let consuming_tx = deployment.consumed_by_tx.as_ref().ok_or_else(|| {
                        ApiError::internal(format!(
                            "consumed code cell {}:{} lacks consuming transaction",
                            deployment.code_cell_tx_hash, deployment.code_cell_output_index
                        ))
                    })?;
                    // The consumed marker's own position: the consuming
                    // transaction's hash was resolved from it.
                    let consumed_tx_index = deployment.consumed_tx_index.ok_or_else(|| {
                        ApiError::internal(format!(
                            "consumed code cell {}:{} lacks its consuming transaction's position",
                            deployment.code_cell_tx_hash, deployment.code_cell_output_index
                        ))
                    })?;
                    if (block_number, consumed_tx_index) <= (deployment.created_at_block, tx_index)
                    {
                        return Err(ApiError::internal(format!("code cell {}:{} consumption at ({block_number},{consumed_tx_index}) does not follow creation at ({},{tx_index})", deployment.code_cell_tx_hash, deployment.code_cell_output_index, deployment.created_at_block)));
                    }
                    history.push(ScriptHistoryMarkerResponse {
                        reference_hash,
                        hash_type,
                        version_hash: Some(version_hex.clone()),
                        event: "consumed".to_string(),
                        block_number,
                        tx_index: Some(consumed_tx_index),
                        timestamp: consumption_timestamp(state, version_hash, block_number)?,
                        chain_time_ms,
                        indexed_day,
                        code_cell_tx_hash: deployment.code_cell_tx_hash.clone(),
                        code_cell_output_index: deployment.code_cell_output_index,
                        event_tx_hash: consuming_tx.clone(),
                        custody: deployment.custody.clone(),
                    });
                }
            }
        }
    }
    history.sort_by(|a, b| {
        a.block_number
            .cmp(&b.block_number)
            .then_with(|| a.tx_index.cmp(&b.tx_index))
            .then_with(|| a.reference_hash.cmp(&b.reference_hash))
            .then_with(|| a.hash_type.cmp(&b.hash_type))
            .then_with(|| a.code_cell_output_index.cmp(&b.code_cell_output_index))
            .then_with(|| a.event.cmp(&b.event))
    });
    Ok(history)
}

/// Exact observed Type ID chronology, independent of imported family membership.
/// Unregistered binaries and family changes remain visible as chain facts. It
/// reads what its markers hold (lane I6B fix round, R6): the versions, each
/// version's code cells and their deployments; nothing of a family (no family
/// row, no words), nor a version's totals or first deployment.
pub(crate) fn script_type_id_history(
    state: &Arc<AppState>,
    reference_hash: &[u8],
) -> Result<Vec<ScriptHistoryMarkerResponse>, ApiRouteError> {
    let versions = state
        .store
        .list_script_versions()
        .map_err(|error| ApiError::internal(format!("Type ID history versions: {error}")))?;
    let versions = observed_type_id_versions(versions, reference_hash);
    let cells = versions_code_cells(
        state,
        &versions
            .iter()
            .map(|(hash, _)| hash.as_slice())
            .collect::<Vec<_>>(),
    )?;
    let deployments = versions
        .iter()
        .zip(&cells)
        .map(|((hash, _), cells)| script_version_deployments(state, hash, cells))
        .collect::<Result<Vec<_>, _>>()?;
    let history = script_history(
        state,
        &versions,
        &deployments.iter().map(Vec::as_slice).collect::<Vec<_>>(),
    )?;
    let reference = format!("0x{}", hex::encode(reference_hash));
    Ok(history
        .into_iter()
        .filter(|marker| marker.hash_type == "type" && marker.reference_hash == reference)
        .collect())
}

fn observed_type_id_versions(
    versions: Vec<(Vec<u8>, ckbadger_store::types::ScriptVersionInfo)>,
    reference_hash: &[u8],
) -> Vec<(Vec<u8>, ckbadger_store::types::ScriptVersionInfo)> {
    versions
        .into_iter()
        .filter(|(_, info)| {
            info.type_id_deployments
                .iter()
                .any(|(hash, _)| hash == reference_hash)
        })
        .collect()
}

/// What the lookup knows of one asked pair (code hash, hash type) before its
/// binary is resolved: its name (the one rule, `utils::ScriptNamer`) and its
/// own usage row.
struct LookupPair {
    reference_hash: Vec<u8>,
    hash_type: u8,
    hash_type_label: &'static str,
    named: Option<crate::utils::ScriptName>,
    usage: Option<ckbadger_store::ScriptReferenceInfo>,
}

impl LookupPair {
    fn read(
        state: &AppState,
        names: &mut crate::utils::ScriptNamer<'_>,
        reference_hash: Vec<u8>,
        hash_type_label: &str,
    ) -> Result<Self, ApiRouteError> {
        let hash_type = hash_type_to_u8(hash_type_label).ok_or_else(|| {
            ApiError::bad_request(format!(
                "Invalid hashType '{hash_type_label}': expected one of data, type, data1, data2"
            ))
        })?;
        let hash_type_label = hash_type_to_string(hash_type)
            .ok_or_else(|| ApiError::internal(format!("hash type {hash_type} has no label")))?;
        let context = || {
            format!(
                "script lookup 0x{} by {hash_type_label}",
                hex::encode(&reference_hash)
            )
        };
        let named = names
            .name(&reference_hash, hash_type)
            .map_err(|e| ApiError::internal(format!("{}: {e:#}", context())))?;
        let usage = state
            .store
            .get_script_reference_info(hash_type, &reference_hash)
            .map_err(|e| ApiError::internal(format!("{}: {e:#}", context())))?;
        Ok(Self {
            reference_hash,
            hash_type,
            hash_type_label,
            named,
            usage,
        })
    }

    fn key(&self) -> String {
        script_lookup_key(&self.reference_hash, self.hash_type_label)
    }

    /// The name of the code the pair runs, or "Unknown" where it runs no
    /// registered family's code.
    fn name(&self) -> String {
        match &self.named {
            Some(named) => named.name.clone(),
            None => "Unknown".to_string(),
        }
    }

    /// The hash type to write beside the name ([`crate::utils::ScriptName::by`]).
    fn name_by(&self) -> Option<String> {
        self.named.as_ref().and_then(|named| named.by())
    }

    fn family_id(&self) -> Option<String> {
        self.named
            .as_ref()
            .and_then(|named| named.family_id.clone())
    }

    /// An answer for a pair no single binary resolves (`ambiguous` with the
    /// candidates, or `unresolved`): its name, label and usage stand.
    fn unresolved_info(
        &self,
        resolution_state: &str,
        ambiguity: Option<ScriptResolutionAmbiguityResponse>,
    ) -> Result<ScriptLookupInfo, ApiRouteError> {
        let reference_hash_hex = format!("0x{}", hex::encode(&self.reference_hash));
        let (cells_count, live_cells_count, owned_capacity_sum, owned_knowledge) =
            reference_own_stats(self.usage.as_ref())?;
        let (deployment_type_hash, deployment_data_hash) =
            pair_deployment_hashes(&self.reference_hash, self.hash_type);
        Ok(ScriptLookupInfo {
            reference_hash: reference_hash_hex.clone(),
            code_hash: reference_hash_hex,
            name: self.name(),
            name_by: self.name_by(),
            family_id: self.family_id(),
            description: self
                .named
                .as_ref()
                .and_then(|named| named.description.clone()),
            deprecated: self.named.as_ref().is_some_and(|named| named.deprecated),
            script_kind: self.usage.as_ref().and_then(|usage| {
                script_kind_from_counts(usage.lock_cells_count, usage.type_cells_count)
            }),
            decoder_type: None,
            hash_type: self.hash_type_label.to_string(),
            deployment_type_hash: deployment_type_hash.map(|h| format!("0x{}", hex::encode(h))),
            deployment_data_hash: deployment_data_hash.map(|h| format!("0x{}", hex::encode(h))),
            code_cell_tx_hash: None,
            code_cell_output_index: None,
            registered: None,
            other_family: None,
            cells_count,
            live_cells_count,
            owned_capacity_sum: owned_capacity_sum.to_string(),
            owned_knowledge_sum: owned_knowledge.to_string(),
            code_cells_live_count: 0,
            code_cells_total: 0,
            resolution_state: resolution_state.to_string(),
            ambiguity,
        })
    }
}

/// Build a ScriptLookupInfo for a pair resolved to one binary.
///
/// Shared by both per-tx and global resolution paths. The response is keyed
/// by the queried pair, so everything in it belongs to THAT pair:
///
/// - Its name, description and deprecated flag are the name of the code the
///   pair runs (`utils::ScriptNamer`: the family of the binary it resolves
///   to, as the family pages count it; never a name across hash kinds).
/// - Stats come from the queried pair's own `CF_SCRIPT_REFERENCE_INFO` row
///   ([`reference_own_stats`]), never resolved through the version.
/// - Code cells are the resolved bytecode's instances restricted to this
///   deployment: for a type-form reference the cells whose type script IS the
///   reference; when the reference is the bytecode hash itself, every
///   instance of that bytecode.
/// - Its decoder type is the category of the resolved version's words
///   (`words`: [`crate::utils::version_words`], its family's).
fn build_lookup_info(
    pair: &LookupPair,
    version_hash: &[u8],
    version_info: &ckbadger_store::types::ScriptVersionInfo,
    words: Option<&crate::utils::VersionWords>,
    other_family: Option<crate::response::OtherFamilyResponse>,
    code_cells: Vec<VersionCodeCell>,
) -> Result<ScriptLookupInfo, ApiRouteError> {
    let reference_hash = pair.reference_hash.as_slice();
    let mut code_cells: Vec<VersionCodeCell> = code_cells
        .into_iter()
        .filter(|(_, _, cell, _, _)| {
            reference_hash == version_hash
                || cell
                    .type_script_hash()
                    .is_some_and(|hash| hash.as_slice() == reference_hash)
        })
        .collect();
    sort_code_cells(&mut code_cells);
    let (cells_count, live_cells_count, owned_capacity_sum, owned_knowledge) =
        reference_own_stats(pair.usage.as_ref())?;
    let code_cell = code_cells.first();
    // The deployment a resolved pair runs: by `type` its type hash is the
    // reference; its data hash is the resolved binary's (a data pair's
    // reference is that binary).
    let (deployment_type_hash, _) = pair_deployment_hashes(reference_hash, pair.hash_type);
    let deployment_data_hash = Some(version_hash.to_vec());

    Ok(ScriptLookupInfo {
        reference_hash: format!("0x{}", hex::encode(reference_hash)),
        code_hash: format!("0x{}", hex::encode(version_hash)),
        name: pair.name(),
        name_by: pair.name_by(),
        family_id: pair.family_id(),
        description: pair
            .named
            .as_ref()
            .and_then(|named| named.description.clone()),
        deprecated: version_info.deprecated
            || pair.named.as_ref().is_some_and(|named| named.deprecated),
        script_kind: pair.usage.as_ref().and_then(|usage| {
            script_kind_from_counts(usage.lock_cells_count, usage.type_cells_count)
        }),
        decoder_type: words.and_then(|words| words.category.clone()),
        hash_type: pair.hash_type_label.to_string(),
        deployment_type_hash: deployment_type_hash.map(|h| format!("0x{}", hex::encode(h))),
        deployment_data_hash: deployment_data_hash.map(|h| format!("0x{}", hex::encode(h))),
        code_cell_tx_hash: code_cell
            .map(|(tx_hash, _, _, _, _)| format!("0x{}", hex::encode(tx_hash))),
        code_cell_output_index: code_cell
            .map(|(_, output_index, _, _, _)| i32::from(*output_index)),
        // Registered for the pair's family (lane X): a registered Type ID
        // running another family's binary is not.
        registered: Some(
            crate::utils::is_registered_for_reference(
                version_hash,
                version_info,
                pair.family_id().as_deref(),
            )
            .map_err(|error| ApiError::internal(format!("{error:#}")))?,
        ),
        other_family,
        cells_count,
        live_cells_count,
        owned_capacity_sum: owned_capacity_sum.to_string(),
        owned_knowledge_sum: owned_knowledge.to_string(),
        code_cells_live_count: code_cells
            .iter()
            .filter(|(_, _, _, is_live, _)| *is_live)
            .count() as i64,
        code_cells_total: code_cells.len() as i64,
        resolution_state: "resolved".to_string(),
        ambiguity: None,
    })
}

async fn lookup_scripts(
    State(state): State<Arc<AppState>>,
    request: Result<Json<LookupScriptsRequest>, JsonRejection>,
) -> ApiResult<HashMap<String, ScriptLookupInfo>> {
    // A body that is not the request (the old `{"codeHashes":[…]}`, a pair
    // without its hash type, an unknown field, no JSON content type) is this
    // route's 400 in its own JSON error, as every other fault of the request
    // is, never axum's plain-text 422 (lane rd/api-lock-names, L S3).
    let Json(request) = request.map_err(|rejection| {
        ApiError::bad_request(format!(
            "Invalid lookup body: {}; expected {{\"scripts\": [{{\"codeHash\", \"hashType\"}}], \"txHash\"?}}",
            rejection.body_text()
        ))
    })?;
    if request.scripts.len() > 100 {
        return Err(ApiError::bad_request(format!(
            "Too many scripts: {} asked, maximum is 100",
            request.scripts.len()
        )));
    }

    // Every request-supplied hash is validated before any short-circuit below,
    // so whether a malformed one is reported never depends on an unrelated
    // field. `txHash` used to be checked after the empty-list early return,
    // which made an empty list with `"txHash": "0x1234"` a silent 200 and the
    // same body with one script a 400 — one field, two contracts.
    let tx_hash = match request.tx_hash.as_deref() {
        Some(tx_hash) => {
            parse_hash32(tx_hash, "txHash")?;
            Some(tx_hash)
        }
        None => None,
    };

    // One malformed pair fails the whole batch rather than being truncated
    // into a lookup for a different script. The answer holds one entry per
    // pair, so a pair asked twice is a fault of the request, named.
    let mut asked = HashSet::new();
    let pairs = request
        .scripts
        .iter()
        .map(|pair| {
            let code_hash = parse_hash32(&pair.code_hash, "scripts entry codeHash")?;
            hash_type_to_u8(&pair.hash_type).ok_or_else(|| {
                ApiError::bad_request(format!(
                    "Invalid hashType '{}' for {}: expected one of data, type, data1, data2",
                    pair.hash_type, pair.code_hash
                ))
            })?;
            if !asked.insert((code_hash.clone(), pair.hash_type.as_str())) {
                return Err(ApiError::bad_request(format!(
                    "Script {} by {} is asked twice: ask each pair once",
                    pair.code_hash, pair.hash_type
                )));
            }
            Ok((code_hash, pair.hash_type.as_str()))
        })
        .collect::<Result<Vec<(Vec<u8>, &str)>, ApiRouteError>>()?;

    if pairs.is_empty() {
        return ok(HashMap::new());
    }

    let mut result: HashMap<String, ScriptLookupInfo> = HashMap::new();
    let per_tx_mappings = match tx_hash {
        Some(tx_hash) => resolve_dep_cells_for_transaction(&state, tx_hash).map_err(|e| {
            ApiError::internal(format!("failed to resolve cell deps of tx {tx_hash}: {e}"))
        })?,
        None => None,
    };

    let mut names = crate::utils::ScriptNamer::new(&state.store);
    for (code_hash, hash_type_label) in pairs {
        let pair = LookupPair::read(&state, &mut names, code_hash, hash_type_label)?;
        let key = pair.key();

        // Per-tx resolution: the transaction's cell deps bind a type
        // reference to its binary (type script hash -> data hash) and a data
        // reference to itself (data hash -> data hash); each binds only its
        // own form of the pair.
        if let Some(version_hash) = per_tx_mappings
            .as_ref()
            .and_then(|m| m.get(pair.reference_hash.as_slice()))
            .filter(|version_hash| {
                (pair.hash_type == 1) == (version_hash.as_slice() != pair.reference_hash.as_slice())
            })
        {
            let version_info = match state.store.get_script_version(version_hash).map_err(|e| {
                ApiError::internal(format!(
                    "failed to read script version 0x{} for tx lookup: {e}",
                    hex::encode(version_hash)
                ))
            })? {
                Some(info) => info,
                None => unlabelled_script_version_info(version_hash),
            };

            let code_cells =
                list_version_code_cells(&state.store, &state.append_only_store, version_hash)
                    .map_err(|e| {
                        ApiError::internal(format!(
                            "failed to list code cells for script version 0x{}: {e}",
                            hex::encode(version_hash)
                        ))
                    })?;

            let words = names
                .version_words(version_hash, &version_info)
                .map_err(|e| ApiError::internal(format!("{e:#}")))?;
            let other_family = names
                .other_family(
                    version_hash,
                    &version_info,
                    &pair.reference_hash,
                    pair.hash_type,
                )
                .map_err(|e| ApiError::internal(format!("{e:#}")))?;
            let info = build_lookup_info(
                &pair,
                version_hash,
                &version_info,
                words.as_ref(),
                other_family,
                code_cells,
            )?;
            result.insert(key, info);
            continue;
        }

        match resolve_script_identifier_for_form(&state, &pair.reference_hash, pair.hash_type)? {
            ScriptIdentifierResolution::Resolved(resolved) => {
                let ResolvedScriptIdentifier {
                    version_hash,
                    version_info,
                    code_cells,
                } = *resolved;
                let words = names
                    .version_words(&version_hash, &version_info)
                    .map_err(|e| ApiError::internal(format!("{e:#}")))?;
                let other_family = names
                    .other_family(
                        &version_hash,
                        &version_info,
                        &pair.reference_hash,
                        pair.hash_type,
                    )
                    .map_err(|e| ApiError::internal(format!("{e:#}")))?;
                let info = build_lookup_info(
                    &pair,
                    &version_hash,
                    &version_info,
                    words.as_ref(),
                    other_family,
                    code_cells,
                )?;
                result.insert(key, info);
            }
            ScriptIdentifierResolution::Ambiguous(ambiguous) => {
                let AmbiguousScriptIdentifier { version_hashes } = ambiguous;
                let info = pair.unresolved_info(
                    "ambiguous",
                    Some(ScriptResolutionAmbiguityResponse {
                        version_hashes: version_hashes
                            .into_iter()
                            .map(|hash| format!("0x{}", hex::encode(hash)))
                            .collect(),
                    }),
                )?;
                result.insert(key, info);
            }
            // A pair no binary resolves is still answered when the registry
            // names it or the chain has used it: its name and usage stand.
            ScriptIdentifierResolution::NotFound => {
                if pair.named.is_some() || pair.usage.is_some() {
                    result.insert(key, pair.unresolved_info("unresolved", None)?);
                }
            }
        }
    }

    ok(result)
}

#[derive(Debug, Deserialize)]
pub struct CodeCellQuery {
    code_hash: String,
    hash_type: Option<String>,
}

impl CodeCellQuery {
    /// Resolve the queried script the way the caller asked for it: with a
    /// hash_type this is the exact observed reference form, without one it is
    /// the whole deployment family. Both code-cell endpoints go through here so
    /// they can never disagree.
    fn resolve(&self, state: &AppState) -> Result<ScriptIdentifierResolution, ApiRouteError> {
        let code_hash_bytes = parse_hash32(&self.code_hash, "code_hash")?;

        match self.hash_type.as_deref() {
            Some(raw) => {
                let hash_type = hash_type_to_u8(raw).ok_or_else(|| {
                    ApiError::bad_request(format!(
                        "Invalid hash_type '{raw}': expected one of data, type, data1, data2"
                    ))
                })?;
                resolve_script_identifier_for_form(state, &code_hash_bytes, hash_type)
            }
            None => resolve_script_identifier(state, &code_hash_bytes),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct ScriptCapacityHistoryQuery {
    code_hash: Option<String>,
    script_kind: Option<String>,
    from: Option<String>,
    to: Option<String>,
    /// The window by its length: the last `days` complete chain days (lane L7).
    days: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ScriptCapacityHistoryByCodeHashQuery {
    code_hash: String,
    hash_type: Option<String>,
    script_kind: Option<String>,
    from: Option<String>,
    to: Option<String>,
    /// The window by its length: the last `days` complete chain days (lane L7).
    days: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeCellResponse {
    pub tx_hash: Option<String>,
    pub output_index: Option<i32>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeCellEntry {
    pub tx_hash: String,
    pub output_index: i32,
    pub status: &'static str,
    pub created_at_block: i64,
    pub capacity: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeCellsResponse {
    pub code_cells: Vec<CodeCellEntry>,
    pub live_count: i64,
    pub total_count: i64,
    pub resolved_version_hash: Option<String>,
    pub ambiguity: Option<ScriptResolutionAmbiguityResponse>,
}

async fn get_code_cell(
    State(state): State<Arc<AppState>>,
    Query(params): Query<CodeCellQuery>,
) -> ApiResult<CodeCellResponse> {
    match params.resolve(&state)? {
        ScriptIdentifierResolution::Resolved(resolved) => {
            let ResolvedScriptIdentifier { mut code_cells, .. } = *resolved;
            sort_code_cells(&mut code_cells);
            let tx_hash = code_cells
                .first()
                .map(|(tx_hash, _, _, _, _)| format!("0x{}", hex::encode(tx_hash)));
            let output_index = code_cells
                .first()
                .map(|(_, output_index, _, _, _)| i32::from(*output_index));
            ok(CodeCellResponse {
                tx_hash,
                output_index,
            })
        }
        ScriptIdentifierResolution::Ambiguous(_) | ScriptIdentifierResolution::NotFound => {
            ok(CodeCellResponse {
                tx_hash: None,
                output_index: None,
            })
        }
    }
}

async fn get_code_cells(
    State(state): State<Arc<AppState>>,
    Query(params): Query<CodeCellQuery>,
) -> ApiResult<CodeCellsResponse> {
    match params.resolve(&state)? {
        ScriptIdentifierResolution::Resolved(resolved) => {
            let ResolvedScriptIdentifier {
                version_hash,
                mut code_cells,
                ..
            } = *resolved;
            sort_code_cells(&mut code_cells);
            let live_count = code_cells
                .iter()
                .filter(|(_, _, _, is_live, _)| *is_live)
                .count() as i64;
            let total_count = code_cells.len() as i64;
            let code_cells = code_cells
                .into_iter()
                .map(|(tx_hash, output_index, cell, is_live, _)| CodeCellEntry {
                    tx_hash: format!("0x{}", hex::encode(&tx_hash)),
                    output_index: i32::from(output_index),
                    status: if is_live { "live" } else { "consumed" },
                    created_at_block: cell.created_at_block,
                    capacity: cell.cell.capacity.to_string(),
                })
                .collect();

            ok(CodeCellsResponse {
                code_cells,
                live_count,
                total_count,
                resolved_version_hash: Some(format!("0x{}", hex::encode(version_hash))),
                ambiguity: None,
            })
        }
        ScriptIdentifierResolution::Ambiguous(ambiguous) => ok(CodeCellsResponse {
            code_cells: vec![],
            live_count: 0,
            total_count: 0,
            resolved_version_hash: None,
            ambiguity: Some(ScriptResolutionAmbiguityResponse {
                version_hashes: ambiguous
                    .version_hashes
                    .into_iter()
                    .map(|hash| format!("0x{}", hex::encode(hash)))
                    .collect(),
            }),
        }),
        ScriptIdentifierResolution::NotFound => ok(CodeCellsResponse {
            code_cells: vec![],
            live_count: 0,
            total_count: 0,
            resolved_version_hash: None,
            ambiguity: None,
        }),
    }
}

/// THE list's rule (registry 14, D3), read by the list and by the site's
/// search: a family with no version and no declared retired Type ID reference
/// is not listed (the pseudo deployments, Type ID and Zero Lock: no code cell,
/// no usage of their own; other-network-only scripts that leaked through a
/// prior label import). A family that declares a retired reference exists as
/// a script: from its declared block on it has that reference's cells; below
/// the block it has none, and is listed with none.
pub(crate) fn is_listed_family(info: &ckbadger_store::types::ScriptFamilyInfo) -> bool {
    info.versions_count > 0 || info.retired_type_id.is_some()
}

async fn list_scripts(
    State(state): State<Arc<AppState>>,
    Query(params): Query<ListParams>,
) -> ApiResult<ScriptFamiliesListResponse> {
    let limit = params.limit.clamp(1, 100) as usize;
    let _network = params.network.as_deref().unwrap_or(&state.ckb_network);
    let all_families = load_script_families_cached(&state)?;
    let versions = state
        .store
        .list_script_versions()
        .map_err(|e| ApiError::internal(format!("list script versions for script list: {e}")))?;
    let mut versions_by_family: HashMap<&str, Vec<&(Vec<u8>, _)>> = HashMap::new();
    for version in &versions {
        if let Some(family_id) = version.1.family_id.as_deref() {
            versions_by_family
                .entry(family_id)
                .or_default()
                .push(version);
        }
    }

    let search = params.search.as_deref().map(ScriptSearch::parse);
    // The list's one family membership, at the synced block: its code classes
    // read it, and a search by hash resolves a declared retired Type ID
    // reference by it (fix round, S3); no second one (last round, C2).
    let families = state
        .store
        .list_script_families()
        .map_err(|e| ApiError::internal(format!("list script families for membership: {e}")))?;
    let membership = crate::utils::script_membership(
        &state.store,
        &versions,
        families.iter().map(|(_, family)| family),
    )
    .map_err(|e| ApiError::internal(format!("list script family membership: {e}")))?;

    let mut filtered: Vec<_> = all_families
        .into_iter()
        .filter(|(family_id, info)| {
            if !is_listed_family(info) {
                return false;
            }
            if let Some(search) = &search {
                let family_versions = versions_by_family
                    .get(family_id.as_str())
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                if !search.matches(family_id, info, family_versions, &membership) {
                    return false;
                }
            }
            true
        })
        .collect();

    let mut roles = HashMap::new();
    for (family_id, info) in &filtered {
        checked_family_totals(info, "list script families")?;
        if let Some(role) = script_kind_for_family(&state, info)? {
            roles.insert(family_id.clone(), role);
        }
    }
    let role_counts = ScriptRoleCountsResponse {
        all: filtered.len() as i64,
        locks: filtered
            .iter()
            .filter(|(id, _)| {
                roles
                    .get(id)
                    .is_some_and(|role| role == "lock" || role == "lock+type")
            })
            .count() as i64,
        types: filtered
            .iter()
            .filter(|(id, _)| {
                roles
                    .get(id)
                    .is_some_and(|role| role == "type" || role == "lock+type")
            })
            .count() as i64,
        both: filtered
            .iter()
            .filter(|(id, _)| roles.get(id).is_some_and(|role| role == "lock+type"))
            .count() as i64,
        neither: filtered
            .iter()
            .filter(|(id, _)| !roles.contains_key(id))
            .count() as i64,
    };
    // the parts make the whole: a role this count does not know would fall out of all four
    if role_counts.locks + role_counts.types - role_counts.both + role_counts.neither
        != role_counts.all
    {
        return Err(ApiError::internal(format!(
            "script role counts do not make their whole: {} locks + {} types - {} both + {} neither != {} families",
            role_counts.locks, role_counts.types, role_counts.both, role_counts.neither, role_counts.all
        )));
    }
    if let Some(role) = params.role.as_deref() {
        if !matches!(role, "lock" | "type") {
            return Err(ApiError::bad_request(format!(
                "Invalid script role {role:?}: expected lock or type"
            )));
        }
        filtered.retain(|(id, _)| {
            roles
                .get(id)
                .is_some_and(|actual| actual == role || actual == "lock+type")
        });
    }
    filtered.sort_by(|a, b| {
        compare_script_family_entries(a, b, params.sort_key, params.sort_direction, &roles)
    });

    let total = filtered.len() as i64;
    let included_families: HashSet<String> = filtered.iter().map(|(id, _)| id.clone()).collect();
    let mut classes_by_family =
        family_classes_for_list(&state, &versions, &membership, &included_families)?;
    let all_items = filtered
        .iter()
        .map(|(family_id, info)| {
            script_family_to_response(
                &state,
                family_id,
                info,
                classes_by_family.remove(family_id).unwrap_or_default(),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut class_totals: BTreeMap<String, (i64, i128, i64, i64)> = BTreeMap::new();
    for item in &all_items {
        for class in &item.code_classes {
            let capacity: i128 = class.lock_owned_capacity_sum.parse().map_err(|e| {
                ApiError::internal(format!(
                    "invalid class capacity for family {}: {e}",
                    item.family_id
                ))
            })?;
            let entry = class_totals.entry(class.class.clone()).or_default();
            entry.0 = entry
                .0
                .checked_add(class.lock_cells_count)
                .ok_or_else(|| ApiError::internal("script list class cell count overflow"))?;
            entry.1 = entry
                .1
                .checked_add(capacity)
                .ok_or_else(|| ApiError::internal("script list class capacity overflow"))?;
            entry.2 = entry
                .2
                .checked_add(class.reference_count)
                .ok_or_else(|| ApiError::internal("script list class reference count overflow"))?;
            // One family lists each class at most once.
            entry.3 = entry
                .3
                .checked_add(1)
                .ok_or_else(|| ApiError::internal("script list class family count overflow"))?;
        }
    }
    let class_summary = class_totals
        .into_iter()
        .map(
            |(class, (lock_cells_count, capacity, reference_count, family_count))| {
                ScriptCodeClassTotalResponse {
                    class,
                    lock_cells_count,
                    lock_owned_capacity_sum: capacity.to_string(),
                    reference_count,
                    family_count: Some(family_count),
                }
            },
        )
        .collect();

    // An offset cursor, not a key — but a malformed one silently collapsing to
    // 0 hands the client page 1 again, so it is reported like every other
    // cursor in the API instead of being swallowed.
    let start_idx = match params.cursor.as_deref() {
        None | Some("") => 0usize,
        Some(cursor) => decode_cursor_single(cursor)
            .and_then(|v| usize::try_from(v).ok())
            .ok_or_else(|| {
                ApiError::bad_request(format!(
                    "Invalid cursor: expected a non-negative offset, got {cursor:?}"
                ))
            })?,
    };

    let page: Vec<_> = all_items
        .into_iter()
        .skip(start_idx)
        .take(limit + 1)
        .collect();
    let has_more = page.len() > limit;
    let mut page: Vec<_> = page.into_iter().take(limit).collect();
    for item in &mut page {
        // A family with no indexed version row has no code cell to date.
        let Some(family_versions) = versions_by_family.get(item.family_id.as_str()) else {
            continue;
        };
        item.first_deployed_at = family_first_deployment(&state, family_versions).map_err(|e| {
            ApiError::internal(format!(
                "first deployment of family {}: {e:#}",
                item.family_id
            ))
        })?;
    }

    let next_cursor = if has_more {
        Some(encode_cursor_single((start_idx + limit) as i64))
    } else {
        None
    };

    ok(ScriptFamiliesListResponse {
        page: CursorPaginatedResponse::new(page, total, limit as i64, next_cursor),
        class_summary,
        role_counts,
    })
}

async fn get_script(
    State(state): State<Arc<AppState>>,
    Path(name): Path<String>,
) -> ApiResult<ScriptFamilyDetailResponse> {
    let (family_id, family) = load_script_family_by_name(&state, &name)?;
    let family_versions = load_family_versions(&state, &family_id)?;
    let (mut observed_references, all_references, members, observed_type_ids) =
        observed_references_by_version(&state, &family_id, &family_versions)?;
    let code_classes = class_totals_for_members(&state, &members, &observed_type_ids)?;
    let cells = versions_code_cells(
        &state,
        &family_versions
            .iter()
            .map(|(hash, _)| hash.as_slice())
            .collect::<Vec<_>>(),
    )?;
    // Where a registered Type ID and the binary it ran are two families'
    // (lane X): both ways, from the one list.
    let all_versions = state
        .store
        .list_script_versions()
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let all_families: HashMap<String, ckbadger_store::types::ScriptFamilyInfo> = state
        .store
        .list_script_families()
        .map_err(|e| ApiError::internal(e.to_string()))?
        .into_iter()
        .collect();
    let membership =
        crate::utils::script_membership(&state.store, &all_versions, all_families.values())
            .map_err(|e| ApiError::internal(e.to_string()))?;
    let across = crate::utils::deployments_across_families(&all_versions, &membership);
    let name_of = |id: &str| -> Result<String, ApiRouteError> {
        all_families
            .get(id)
            .map(|row| crate::utils::family_name(row).to_string())
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "script family detail: family {id} has no family row"
                ))
            })
    };
    let mut versions = family_versions
        .iter()
        .zip(cells)
        .map(|((version_hash, version_info), cells)| {
            let refs = observed_references.remove(version_hash).unwrap_or_default();
            let under_others = across
                .iter()
                .filter(|crossing| &crossing.version_hash == version_hash)
                .map(|crossing| {
                    Ok(crate::response::ScriptDeploymentUnderOtherFamilyResponse {
                        type_script_hash: format!("0x{}", hex::encode(&crossing.type_script_hash)),
                        family_id: crossing.type_id_family.clone(),
                        family_name: name_of(&crossing.type_id_family)?,
                        block_number: crossing.block_number,
                    })
                })
                .collect::<Result<Vec<_>, ApiRouteError>>()?;
            script_version_to_detail_response(
                &state,
                version_hash,
                version_info,
                Some(&family),
                refs,
                cells,
                under_others,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let binaries_of_other_families = across
        .iter()
        .filter(|crossing| crossing.type_id_family == family_id)
        .map(|crossing| {
            Ok(crate::response::ScriptBinaryOfOtherFamilyResponse {
                version_hash: format!("0x{}", hex::encode(&crossing.version_hash)),
                family_id: crossing.version_family.clone(),
                family_name: crossing
                    .version_family
                    .as_deref()
                    .map(name_of)
                    .transpose()?,
                type_script_hash: format!("0x{}", hex::encode(&crossing.type_script_hash)),
                block_number: crossing.block_number,
            })
        })
        .collect::<Result<Vec<_>, ApiRouteError>>()?;

    let history = script_history(
        &state,
        &family_versions,
        &versions
            .iter()
            .map(|version| version.deployments.as_slice())
            .collect::<Vec<_>>(),
    )?;

    versions.sort_by(|left, right| {
        match (
            left.first_deployed_block.zip(left.first_deployed_tx_index),
            right
                .first_deployed_block
                .zip(right.first_deployed_tx_index),
        ) {
            (Some(left_position), Some(right_position)) => right_position.cmp(&left_position),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
        .then_with(|| left.version_hash.cmp(&right.version_hash))
    });

    let (owned_capacity_sum, owned_knowledge_sum) =
        checked_family_totals(&family, "script family detail")?;
    let script_kind = script_kind_for_family(&state, &family)?;

    ok(ScriptFamilyDetailResponse {
        family_id,
        name: crate::utils::family_name(&family).to_string(),
        description: family.description,
        category: family.category,
        script_kind,
        website: family.website,
        live_cells_count: family.live_cells_count,
        cells_count: family.cells_count,
        owned_capacity_sum: owned_capacity_sum.to_string(),
        owned_knowledge_sum: owned_knowledge_sum.to_string(),
        versions_count: family.versions_count,
        versions,
        references: all_references,
        code_classes,
        history,
        binaries_of_other_families,
    })
}

async fn get_script_usage(
    State(state): State<Arc<AppState>>,
    Path(name): Path<String>,
) -> ApiResult<ScriptUsageResponse> {
    let (family_id, family) = load_script_family_by_name(&state, &name)?;
    let versions = load_family_versions(&state, &family_id)?;
    let allowed_versions = versions.iter().map(|(hash, _)| hash.clone()).collect();
    let registered_references = registered_reference_set(&versions);
    let (members, _observed_type_ids) = family_member_reference_forms(
        &state,
        &family_id,
        Some(&family_id),
        &allowed_versions,
        &registered_references,
    )?;
    let mut usage = ScriptFamilyUsage::default();
    for member in members {
        usage
            .add_reference(&member.info)
            .map_err(|e| ApiError::internal(e.to_string()))?;
    }
    usage
        .validate_persisted(&family)
        .map_err(|e| ApiError::internal(e.to_string()))?;

    // Family totals include retired references. Per-binary rows describe only
    // currently bound versions and need not sum to the family provenance totals.
    let mut by_deployment: Vec<DeploymentUsage> = versions
        .into_iter()
        .map(|(version_hash, info)| {
            let (
                cells_count,
                live_cells_count,
                capacity_sum,
                owned_capacity_sum,
                used_capacity_sum,
                owned_knowledge_sum,
            ) = checked_version_totals(&version_hash, &info, "script family usage")?;
            let capacity_sum = capacity_sum as u128;
            let owned_capacity_sum = owned_capacity_sum as u128;
            let used_capacity_sum = used_capacity_sum as u128;
            let owned_knowledge_sum = owned_knowledge_sum as u128;

            Ok(DeploymentUsage {
                code_hash: format!("0x{}", hex::encode(&version_hash)),
                script_kind: version_script_kind(&info),
                cells_count,
                live_cells_count,
                capacity_sum: capacity_sum.to_string(),
                owned_capacity_sum: owned_capacity_sum.to_string(),
                used_capacity_sum: used_capacity_sum.to_string(),
                owned_knowledge_sum: owned_knowledge_sum.to_string(),
            })
        })
        .collect::<Result<Vec<_>, ApiRouteError>>()?;
    by_deployment.sort_by(|left, right| {
        right
            .live_cells_count
            .cmp(&left.live_cells_count)
            .then_with(|| left.code_hash.cmp(&right.code_hash))
    });

    ok(ScriptUsageResponse {
        name,
        cells_count: family.cells_count,
        live_cells_count: family.live_cells_count,
        capacity_sum: usage.capacity_sum.to_string(),
        owned_capacity_sum: family.owned_capacity_sum.to_string(),
        used_capacity_sum: usage.used_capacity_sum.to_string(),
        owned_knowledge_sum: family.owned_knowledge_sum.to_string(),
        by_deployment,
    })
}

fn format_yyyymmdd_for_chart(date_yyyymmdd: u32) -> String {
    let date = format!("{date_yyyymmdd:08}");
    format!("{}-{}-{}", &date[0..4], &date[4..6], &date[6..8])
}

fn parse_script_kind_filter(script_kind: Option<&str>) -> Result<Vec<bool>, ApiRouteError> {
    match script_kind {
        None => Ok(vec![false, true]),
        Some("lock") => Ok(vec![false]),
        Some("type") => Ok(vec![true]),
        Some("both") | Some("lock+type") => Ok(vec![false, true]),
        Some(_) => Err(ApiError::bad_request(
            "Invalid script_kind, expected lock/type/both",
        )),
    }
}

fn apply_script_chart_delta(
    cumulative_capacity: i128,
    cumulative_used: i128,
    cap_delta: i128,
    used_delta: i128,
    context: &str,
) -> Result<(i128, i128), ApiRouteError> {
    apply_owned_capacity_delta(
        cumulative_capacity,
        cumulative_used,
        cap_delta,
        used_delta,
        context,
    )
    .map_err(|e| ApiError::internal(e.to_string()))
}

fn latest_complete_script_chart_date_from_tip(
    tip_chain_time_ms: i64,
) -> Result<u32, ApiRouteError> {
    let tip_date = ckbadger_common::stats_bucket::stats_day(tip_chain_time_ms)
        .map_err(|e| ApiError::internal(format!("invalid script chart tip chain time: {e}")))?;
    let latest_complete = tip_date
        .checked_sub_signed(chrono::Duration::days(1))
        .ok_or_else(|| {
            ApiError::internal(format!(
                "tip chain time does not have a previous CKB chart day: tip_chain_time_ms={}",
                tip_chain_time_ms
            ))
        })?;

    latest_complete
        .format("%Y%m%d")
        .to_string()
        .parse::<u32>()
        .map_err(|e| {
            ApiError::internal(format!(
                "failed to encode latest complete script chart date: tip_chain_time_ms={}, date={}, error={}",
                tip_chain_time_ms,
                latest_complete,
                e
            ))
        })
}

/// The last complete chain day (UTC+8) by the sync tip's chain time: the ONE rule for "the last
/// complete day" every script capacity history ends at, ranged or not (lane L7). `None` where no
/// block is indexed: no chain day has begun.
fn latest_complete_script_chart_date(state: &AppState) -> Result<Option<u32>, ApiRouteError> {
    state
        .store
        .get_sync_tip_block()
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map(|(_, header)| latest_complete_script_chart_date_from_tip(header.chain_time_ms))
        .transpose()
}

/// The days a script capacity history is asked for (lane L7, board 18, ask 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScriptChartWindow {
    /// `from` and `to` as given, each optional: no `from` is the history's first day, no `to`
    /// the last complete day.
    Dates { from: Option<u32>, to: Option<u32> },
    /// `days`: the last `days` complete days, ending at the last complete day. A page asks for a
    /// span this way and never computes a date: the API's rule decides the window's end.
    Days(u32),
}

/// Read the window a request asks for; a window that is not well formed is refused with what is
/// wrong, never repaired: a malformed date, a `from` after `to`, a `days` that is not a whole
/// number from 1 to `MAX_CHART_DAYS`, a `days` beside `from` or `to`.
fn parse_script_chart_window(
    from: Option<&str>,
    to: Option<&str>,
    days: Option<&str>,
) -> Result<ScriptChartWindow, ApiRouteError> {
    let Some(raw_days) = days else {
        let (from, to) = parse_chart_date_range(from, to).map_err(ApiError::bad_request)?;
        return Ok(ScriptChartWindow::Dates { from, to });
    };
    if from.is_some() || to.is_some() {
        return Err(ApiError::bad_request(
            "days names a window alone: ask for days, or for from/to, not both",
        ));
    }
    match raw_days.trim().parse::<u32>() {
        Ok(days) if days >= 1 && days as usize <= MAX_CHART_DAYS => {
            Ok(ScriptChartWindow::Days(days))
        }
        _ => Err(ApiError::bad_request(format!(
            "Invalid days '{raw_days}': expected a whole number of days from 1 to {MAX_CHART_DAYS}"
        ))),
    }
}

/// The window's first day as asked (`None`: the history's first day) and its last day, resolved
/// against the last complete day; `None` for the whole history of a store with no indexed block.
/// A window that asks for a day not complete — a `to` (or a `from` alone) after the last
/// complete day, the tip's own day included — is refused, never clamped: a day not complete
/// has no daily value, and a day not begun has none at all.
fn resolve_script_chart_days(
    window: ScriptChartWindow,
    latest_complete: Option<u32>,
) -> Result<Option<(Option<u32>, u32)>, ApiRouteError> {
    let Some(last) = latest_complete else {
        return match window {
            ScriptChartWindow::Dates {
                from: None,
                to: None,
            } => Ok(None),
            _ => Err(ApiError::initializing(
                "script capacity history: no block is indexed yet, so no chain day is complete",
            )),
        };
    };
    let after_last = |which: &str, date: u32| {
        ApiError::bad_request(format!(
            "{which} {} is after the last complete chain day {}: a day not complete has no daily value",
            format_yyyymmdd_for_chart(date),
            format_yyyymmdd_for_chart(last)
        ))
    };
    match window {
        ScriptChartWindow::Days(days) => {
            let end = chrono::NaiveDate::parse_from_str(&format!("{last:08}"), "%Y%m%d").map_err(
                |e| ApiError::internal(format!("last complete day {last} is not a date: {e}")),
            )?;
            let start = end
                .checked_sub_signed(chrono::Duration::days(i64::from(days) - 1))
                .and_then(|start| start.format("%Y%m%d").to_string().parse::<u32>().ok())
                .ok_or_else(|| {
                    ApiError::internal(format!(
                        "a window of {days} days ending {last} has no first day"
                    ))
                })?;
            Ok(Some((Some(start), last)))
        }
        ScriptChartWindow::Dates { from, to } => {
            if let Some(to) = to.filter(|to| *to > last) {
                return Err(after_last("to", to));
            }
            if let Some(from) = from.filter(|from| *from > last) {
                return Err(after_last("from", from));
            }
            Ok(Some((from, to.unwrap_or(last))))
        }
    }
}

fn build_script_capacity_history_chart(
    state: &AppState,
    targets: Vec<(Vec<u8>, u8, bool)>,
    title: String,
    window: ScriptChartWindow,
) -> Result<ScriptCapacityHistoryChartResponse, ApiRouteError> {
    let series = super::asset_calendar::held_series();
    let empty = |series, title| {
        ScriptCapacityHistoryChartResponse::new(
            StackedAreaChartResponse {
                data: vec![],
                series,
                title,
                bands: None,
            },
            &[],
        )
    };

    // The window first, whatever the script resolves to (code review 2026-12-04, S3): a window
    // the route cannot answer truly is refused for what it asks, a script of no reference
    // included (it answered 200 with no day, the empty answer returned before this).
    let bounds = resolve_script_chart_days(window, latest_complete_script_chart_date(state)?)?;

    if targets.is_empty() {
        return empty(series, title);
    }

    let mut dedup = HashSet::new();
    let unique_targets: Vec<(Vec<u8>, u8, bool)> = targets
        .into_iter()
        .filter(|target| dedup.insert(target.clone()))
        .collect();

    // One path for every window (lane L7): the history's days through the window's end, read
    // once.
    let mut daily_deltas: BTreeMap<u32, (i128, i128)> = BTreeMap::new();
    for (code_hash, hash_type, is_type) in &unique_targets {
        let deltas = state
            .store
            .list_script_daily_deltas_in_range(
                code_hash,
                *hash_type,
                *is_type,
                None,
                bounds.map(|(_, end)| end),
            )
            .map_err(|e| ApiError::internal(e.to_string()))?;
        for (date, delta) in deltas {
            let entry = daily_deltas.entry(date).or_insert((0, 0));
            entry.0 += delta.owned_capacity_delta;
            entry.1 += delta.owned_knowledge_delta;
        }
    }

    let Some((asked_start, end)) = bounds else {
        if let Some(first) = daily_deltas.keys().next() {
            return Err(ApiError::internal(format!(
                "{title}: script daily deltas exist (the first on {}) but no block is indexed",
                format_yyyymmdd_for_chart(*first)
            )));
        }
        return empty(series, title);
    };
    // the history's first day: no day before it is answered (there is nothing to say of days
    // before it existed); a window wholly before it answers no day
    let Some(first_day) = daily_deltas.keys().next().copied() else {
        return empty(series, title);
    };
    // a window that opens before the history answers from its first day, and says so by its own
    // first date and `firstDay`, never by rows of zero
    let start = asked_start.map_or(first_day, |from| from.max(first_day));

    // Every day of the history from its first day through the window's end, each the sum of
    // every delta through it (code review 2026-12-04, S1): the window's days are its last, the
    // answer's points, so a ranged day is the unranged history's same day, exactly; and the
    // history's peak is read over all of them, so a window that ends at the last complete day
    // states the unranged history's peak, whatever day it opens.
    let mut cumulative_capacity: i128 = 0;
    let mut cumulative_used: i128 = 0;
    let dates = date_keys_inclusive(first_day, end).map_err(ApiError::internal)?;
    let mut history = Vec::with_capacity(dates.len());
    let mut data = Vec::new();
    for date in dates {
        if let Some((cap_delta, used_delta)) = daily_deltas.get(&date) {
            (cumulative_capacity, cumulative_used) = apply_script_chart_delta(
                cumulative_capacity,
                cumulative_used,
                *cap_delta,
                *used_delta,
                &format!("building script capacity history chart at date {}", date),
            )?;
        }
        let day = format_yyyymmdd_for_chart(date);
        if date >= start {
            data.push(
                super::asset_calendar::held_point(
                    day.clone(),
                    cumulative_capacity,
                    cumulative_used,
                    "script capacity history",
                )
                .map_err(ApiError::internal)?,
            );
        }
        history.push((day, cumulative_capacity.to_string()));
    }

    ScriptCapacityHistoryChartResponse::new(
        StackedAreaChartResponse {
            data,
            series,
            title,
            bands: None,
        },
        &history,
    )
}

/// A script's capacity history over a window, with the history's own first day and peak (SC-S8;
/// lane L7; code review 2026-12-04, S1). The per-series `peaks` stay on the chart, the window's.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptCapacityHistoryChartResponse {
    #[serde(flatten)]
    pub chart: StackedAreaChartResponse,
    /// The history's peak, whatever day the window opens: the FIRST day
    /// holding the greatest CKB (`capacity`, occupied and free) of the
    /// history from its first day through the answer's last day, exact. A
    /// window that ends at the last complete day (`days`, or no `to`: every
    /// window a page asks) states the unranged answer's peak; a window that
    /// ends before it, the history's peak through its last day (no later day
    /// is read). `None` for an answer of no day. It was `totalPeak`, the
    /// window's own first greatest day, which a page stated as the script's
    /// (code review 2026-12-04, S1).
    pub history_peak: Option<crate::response::ChartPeak>,
    /// The history's own first day, whatever window was asked (lane L7): the
    /// answer's first day where the window opens at or before it, an earlier
    /// day where the window opens inside the history, so a reader knows
    /// whether the answer's first day is the history's beginning or only the
    /// window's edge. `None` for an empty chart.
    pub first_day: Option<String>,
}

impl ScriptCapacityHistoryChartResponse {
    /// The answer for a window of a history: `chart` holds the window's days and `history` the
    /// CKB held (`capacity`) on every day of the history from its first day through the window's
    /// last, the window's days its last; the history's first day and its peak are `history`'s.
    fn new(
        chart: StackedAreaChartResponse,
        history: &[(String, String)],
    ) -> Result<Self, ApiRouteError> {
        let window_is_its_tail =
            history
                .len()
                .checked_sub(chart.data.len())
                .is_some_and(|offset| {
                    history[offset..]
                        .iter()
                        .zip(&chart.data)
                        .all(|((date, held), point)| {
                            *date == point.date && point.values.get("capacity") == Some(held)
                        })
                });
        if !window_is_its_tail || (history.is_empty() != chart.data.is_empty()) {
            return Err(ApiError::internal(format!(
                "chart {:?}: its {} answered days (the first {:?}) are not the last of its history's {} days (the first {:?})",
                chart.title,
                chart.data.len(),
                chart.data.first().map(|point| point.date.as_str()),
                history.len(),
                history.first().map(|(date, _)| date.as_str())
            )));
        }
        let history_peak = crate::response::series_peak(
            history
                .iter()
                .map(|(date, value)| (date.as_str(), value.as_str())),
        )
        .map_err(|e| ApiError::internal(format!("chart {:?} history peak: {e}", chart.title)))?;
        Ok(Self {
            history_peak,
            first_day: history.first().map(|(date, _)| date.clone()),
            chart,
        })
    }
}

async fn get_script_capacity_history_chart(
    State(state): State<Arc<AppState>>,
    Path(name): Path<String>,
    Query(params): Query<ScriptCapacityHistoryQuery>,
) -> ApiResult<ScriptCapacityHistoryChartResponse> {
    let window = parse_script_chart_window(
        params.from.as_deref(),
        params.to.as_deref(),
        params.days.as_deref(),
    )?;

    let code_hash_filter = params
        .code_hash
        .as_deref()
        .map(|raw| parse_hash32(raw, "code_hash"))
        .transpose()?;
    let kind_filter = parse_script_kind_filter(params.script_kind.as_deref())?;

    // The chart aggregates exactly the family's member reference forms — the
    // same membership computation the usage counters and family detail use.
    let (family_id, _family) = load_script_family_by_name(&state, &name)?;
    let family_versions = load_family_versions(&state, &family_id)?;
    let allowed_versions: HashSet<Vec<u8>> = family_versions
        .iter()
        .map(|(version_hash, _)| version_hash.clone())
        .collect();
    let registered_references = registered_reference_set(&family_versions);
    let (member_forms, _observed_type_ids) = family_member_reference_forms(
        &state,
        &family_id,
        Some(&family_id),
        &allowed_versions,
        &registered_references,
    )?;

    let mut targets = Vec::new();
    for member in member_forms {
        if code_hash_filter
            .as_ref()
            .map(|filter| &member.reference_hash == filter)
            .unwrap_or(true)
        {
            for is_type in &kind_filter {
                targets.push((member.reference_hash.clone(), member.hash_type, *is_type));
            }
        }
    }

    ok(build_script_capacity_history_chart(
        &state,
        targets,
        format!("{name} Capacity History"),
        window,
    )?)
}

/// Capacity-history chart addressed by code_hash.
///
/// With an explicit `hash_type` parameter the chart covers exactly the single
/// observed reference form `(code_hash, hash_type)` — no resolution.
///
/// Without `hash_type` the reference is resolved and the chart covers the
/// member reference set of the resolved version's family — the same set the
/// `/scripts/{name}/charts/capacity-history` path aggregates, so both
/// endpoints and the family counters share one membership computation. A
/// resolved version without a family charts the forms observed for that
/// version alone; an unknown reference charts every form recorded under the
/// code_hash bytes.
async fn get_script_capacity_history_chart_by_code_hash(
    State(state): State<Arc<AppState>>,
    Query(params): Query<ScriptCapacityHistoryByCodeHashQuery>,
) -> ApiResult<ScriptCapacityHistoryChartResponse> {
    let window = parse_script_chart_window(
        params.from.as_deref(),
        params.to.as_deref(),
        params.days.as_deref(),
    )?;

    let code_hash = parse_hash32(&params.code_hash, "code_hash")?;
    let kind_filter = parse_script_kind_filter(params.script_kind.as_deref())?;
    let title = format!("0x{} Capacity History", hex::encode(&code_hash));

    if let Some(hash_type_str) = params.hash_type.as_deref() {
        let hash_type = hash_type_to_u8(hash_type_str).ok_or_else(|| {
            ApiError::bad_request("Invalid hash_type, expected data/type/data1/data2")
        })?;
        let targets = kind_filter
            .iter()
            .map(|is_type| (code_hash.clone(), hash_type, *is_type))
            .collect();
        return ok(build_script_capacity_history_chart(
            &state, targets, title, window,
        )?);
    }

    let mut targets = Vec::new();
    match resolve_script_identifier(&state, &code_hash)? {
        ScriptIdentifierResolution::Resolved(resolved) => {
            let ResolvedScriptIdentifier {
                version_hash,
                version_info,
                ..
            } = *resolved;
            let (allowed_versions, registered_references, membership_context) =
                if let Some(family_id) = version_info.family_id.as_deref() {
                    let family_versions = load_family_versions(&state, family_id)?;
                    let allowed: HashSet<Vec<u8>> = family_versions
                        .iter()
                        .map(|(version_hash, _)| version_hash.clone())
                        .collect();
                    let registered = registered_reference_set(&family_versions);
                    (allowed, registered, family_id.to_string())
                } else {
                    (
                        HashSet::from([version_hash.clone()]),
                        HashSet::new(),
                        format!("version 0x{}", hex::encode(&version_hash)),
                    )
                };
            let (member_forms, _observed_type_ids) = family_member_reference_forms(
                &state,
                &membership_context,
                version_info.family_id.as_deref(),
                &allowed_versions,
                &registered_references,
            )?;
            for member in member_forms {
                for is_type in &kind_filter {
                    targets.push((member.reference_hash.clone(), member.hash_type, *is_type));
                }
            }
        }
        ScriptIdentifierResolution::Ambiguous(_) => {
            return Err(ApiError::bad_request(
                "script capacity history requires an unambiguous script reference",
            ));
        }
        ScriptIdentifierResolution::NotFound => {
            for hash_type in [0u8, 1u8, 2u8, 4u8] {
                for is_type in &kind_filter {
                    targets.push((code_hash.clone(), hash_type, *is_type));
                }
            }
        }
    }

    ok(build_script_capacity_history_chart(
        &state, targets, title, window,
    )?)
}

#[cfg(test)]
mod tests {
    use super::{
        apply_script_chart_delta, checked_capacity_totals,
        latest_complete_script_chart_date_from_tip, observed_type_id_versions,
        parse_script_chart_window, reference_own_stats, resolve_script_chart_days,
        verified_multisig_config, CodeCellQuery, ListParams, ScriptChartWindow,
    };
    use axum::extract::Query;
    use axum::http::StatusCode;
    use axum::http::Uri;
    use ckb_types::{packed, prelude::*};
    use ckbadger_store::types::ScriptVersionInfo;
    use ckbadger_store::ScriptReferenceInfo;

    #[test]
    fn type_id_history_selects_observed_versions_across_families_and_unknown() {
        let reference = vec![0x42; 32];
        let version = |byte: u8, family: Option<&str>, observed: bool| {
            let hash = vec![byte; 32];
            (
                hash.clone(),
                ScriptVersionInfo {
                    version_hash: hash,
                    family_id: family.map(str::to_owned),
                    type_id_deployments: if observed {
                        vec![(reference.clone(), i64::from(byte))]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                },
            )
        };
        let selected = observed_type_id_versions(
            vec![
                version(1, Some("F1"), true),
                version(2, Some("F2"), true),
                version(3, None, true),
                version(4, Some("F1"), false),
            ],
            &reference,
        );
        assert_eq!(
            selected.iter().map(|(hash, _)| hash[0]).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
    }

    #[test]
    fn multisig_config_is_reported_only_when_witness_matches_lock_args() {
        let mut config = vec![0, 1, 3, 5];
        for key in 1..=5 {
            config.extend([key; 20]);
        }
        let args = ckb_hash::blake2b_256(&config)[..20].to_vec();
        let mut lock = config;
        lock.extend([0u8; 65 * 3]);
        let witness = packed::WitnessArgs::new_builder()
            .lock(
                packed::BytesOpt::new_builder()
                    .set(Some(lock.pack()))
                    .build(),
            )
            .build();
        let custody =
            verified_multisig_config(&args, witness.as_slice(), &[0x55; 32], (&[0x44; 32], 2))
                .unwrap();
        // lane P2's third round (item 16): the code cell the holder signed to spend, so a page
        // opens the spending transaction at it
        assert_eq!(
            custody.verified_code_cell.as_deref(),
            Some(format!("0x{}:2", "44".repeat(32)).as_str())
        );
        assert_eq!(custody.threshold, Some(3));
        assert_eq!(custody.key_count, Some(5));
        assert_eq!(custody.require_first_n, Some(1));
        assert_eq!(custody.key_hashes.len(), 5);
        assert_eq!(custody.witness_state, "verified");
        let mut wrong = args;
        wrong[0] ^= 1;
        assert!(verified_multisig_config(
            &wrong,
            witness.as_slice(),
            &[0x55; 32],
            (&[0x44; 32], 2)
        )
        .is_err());
    }

    #[test]
    fn apply_script_chart_delta_accepts_delta_beyond_i64() {
        let huge = i128::from(i64::MAX) + 1;
        let (capacity, used) = apply_script_chart_delta(0, 0, huge, 0, "script chart").unwrap();
        assert_eq!(capacity, huge);
        assert_eq!(used, 0);
    }

    #[test]
    fn apply_script_chart_delta_errors_on_invariant_violation() {
        let err = apply_script_chart_delta(10, 5, 0, 10, "script chart").unwrap_err();
        assert_eq!(err.0, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(err
            .1
             .0
            .message
            .contains("owned knowledge exceeds owned capacity"));
    }

    #[test]
    fn checked_capacity_totals_errors_on_negative_capacity() {
        let info = ScriptReferenceInfo {
            reference_hash: vec![0xAA; 32],
            hash_type: 1,
            lock_owned_capacity_sum: -1,
            ..Default::default()
        };
        let err = checked_capacity_totals(&info, "test").unwrap_err();
        assert_eq!(err.0, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(err.1 .0.message.contains("negative live capacity"));
    }

    #[test]
    fn checked_capacity_totals_errors_when_occupied_exceeds_capacity() {
        let info = ScriptReferenceInfo {
            reference_hash: vec![0xBB; 32],
            hash_type: 1,
            lock_owned_capacity_sum: 100,
            lock_owned_knowledge_sum: 101,
            ..Default::default()
        };
        let err = checked_capacity_totals(&info, "test").unwrap_err();
        assert_eq!(err.0, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(err
            .1
             .0
            .message
            .contains("live common knowledge size exceeds total"));
    }

    #[test]
    fn latest_complete_script_chart_date_from_tip_uses_ckb_day_boundary() {
        assert_eq!(
            latest_complete_script_chart_date_from_tip(1_705_536_000_000).unwrap(),
            20240117
        );
    }

    /// Lane L7: every window ends at the ONE last complete day — the whole history (it was
    /// `resolve_script_capacity_chart_bounds_extends_unbounded_chart_to_latest_complete_day`),
    /// a `from` alone (it was `…_preserves_from_only_flat_history`), a `days` span.
    #[test]
    fn a_script_chart_window_ends_at_the_last_complete_day() {
        let dates = |from, to| ScriptChartWindow::Dates { from, to };
        assert_eq!(
            resolve_script_chart_days(dates(None, None), Some(20240117)).unwrap(),
            Some((None, 20240117))
        );
        assert_eq!(
            resolve_script_chart_days(dates(Some(20240116), None), Some(20240117)).unwrap(),
            Some((Some(20240116), 20240117))
        );
        assert_eq!(
            resolve_script_chart_days(dates(None, Some(20240117)), Some(20240117)).unwrap(),
            Some((None, 20240117))
        );
        assert_eq!(
            resolve_script_chart_days(ScriptChartWindow::Days(30), Some(20240117)).unwrap(),
            Some((Some(20231219), 20240117))
        );
        assert_eq!(
            resolve_script_chart_days(ScriptChartWindow::Days(1), Some(20240301)).unwrap(),
            Some((Some(20240301), 20240301))
        );
        // across a leap day: 2024-02-29 is one of the 365
        assert_eq!(
            resolve_script_chart_days(ScriptChartWindow::Days(365), Some(20241231)).unwrap(),
            Some((Some(20240102), 20241231))
        );
    }

    /// Lane L7: a day not complete is refused, never clamped to the last complete one.
    #[test]
    fn a_script_chart_window_asking_a_day_not_complete_is_refused() {
        let dates = |from, to| ScriptChartWindow::Dates { from, to };
        for window in [
            dates(None, Some(20240118)),
            dates(Some(20240110), Some(20240118)),
            dates(Some(20240118), None),
            dates(Some(20240201), Some(20240202)),
        ] {
            let (status, body) = resolve_script_chart_days(window, Some(20240117)).unwrap_err();
            assert_eq!(status, StatusCode::BAD_REQUEST, "{window:?}");
            assert!(
                body.0
                    .message
                    .contains("after the last complete chain day 2024-01-17"),
                "{window:?}: {}",
                body.0.message
            );
        }
        // no indexed block: the whole history is nothing, a window cannot be answered yet
        assert_eq!(
            resolve_script_chart_days(dates(None, None), None).unwrap(),
            None
        );
        for window in [ScriptChartWindow::Days(30), dates(None, Some(20240101))] {
            let (status, body) = resolve_script_chart_days(window, None).unwrap_err();
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{window:?}");
            assert_eq!(body.0.error, "initializing", "{window:?}");
        }
    }

    #[test]
    fn a_script_chart_window_is_parsed_or_refused_with_why() {
        assert_eq!(
            parse_script_chart_window(Some("2024-01-02"), Some("20240105"), None).unwrap(),
            ScriptChartWindow::Dates {
                from: Some(20240102),
                to: Some(20240105)
            }
        );
        assert_eq!(
            parse_script_chart_window(None, None, Some("90")).unwrap(),
            ScriptChartWindow::Days(90)
        );
        assert_eq!(
            parse_script_chart_window(None, None, Some("50000")).unwrap(),
            ScriptChartWindow::Days(50_000)
        );
        for (from, to, days, says) in [
            (None, None, Some("0"), "Invalid days '0'"),
            (None, None, Some("50001"), "Invalid days '50001'"),
            (None, None, Some("-1"), "Invalid days '-1'"),
            (None, None, Some("1.5"), "Invalid days '1.5'"),
            (None, None, Some(""), "Invalid days ''"),
            (Some("2024-01-01"), None, Some("30"), "not both"),
            (None, Some("2024-01-01"), Some("30"), "not both"),
            (
                Some("2024-01-05"),
                Some("2024-01-04"),
                None,
                "from date is after to date",
            ),
            (Some("yesterday"), None, None, "Invalid from date"),
        ] {
            let (status, body) = parse_script_chart_window(from, to, days).unwrap_err();
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert!(
                body.0.message.contains(says),
                "{from:?} {to:?} {days:?}: {}",
                body.0.message
            );
        }
    }

    /// Code review 2026-12-04, S1: an answer's first day and peak are its history's, whatever day
    /// its window opens; a window that is not its history's last days is an internal error, never
    /// an answer.
    #[test]
    fn a_script_history_answer_states_its_history_s_first_day_and_peak() {
        use super::super::asset_calendar::{held_point, held_series};
        use super::super::statistics::StackedAreaChartResponse;
        use super::ScriptCapacityHistoryChartResponse;
        let history: Vec<(String, String)> = [
            ("2024-01-05", "1000"),
            ("2024-01-06", "1500"),
            ("2024-01-07", "1500"),
            ("2024-01-08", "1200"),
        ]
        .into_iter()
        .map(|(date, held)| (date.to_string(), held.to_string()))
        .collect();
        let chart = |days: &[(&str, i128)]| StackedAreaChartResponse {
            data: days
                .iter()
                .map(|(date, held)| held_point(date.to_string(), *held, 0, "test").unwrap())
                .collect(),
            series: held_series(),
            title: "test".to_string(),
            bands: None,
        };
        let peak = crate::response::ChartPeak {
            date: "2024-01-06".to_string(),
            value: "1500".to_string(),
        };
        for window in [
            &[("2024-01-08", 1200)][..],
            &[("2024-01-07", 1500), ("2024-01-08", 1200)][..],
            &[
                ("2024-01-05", 1000),
                ("2024-01-06", 1500),
                ("2024-01-07", 1500),
                ("2024-01-08", 1200),
            ][..],
        ] {
            let answer = ScriptCapacityHistoryChartResponse::new(chart(window), &history).unwrap();
            assert_eq!(answer.first_day.as_deref(), Some("2024-01-05"));
            assert_eq!(answer.history_peak.as_ref(), Some(&peak), "{window:?}");
        }
        let empty = ScriptCapacityHistoryChartResponse::new(chart(&[]), &[]).unwrap();
        assert_eq!((empty.first_day, empty.history_peak), (None, None));
        for window in [
            // not its last days, or not its days' holding, or more days than it has
            &[("2024-01-07", 1500)][..],
            &[("2024-01-08", 1500)][..],
            &[
                ("2024-01-04", 0),
                ("2024-01-05", 1000),
                ("2024-01-06", 1500),
                ("2024-01-07", 1500),
                ("2024-01-08", 1200),
            ][..],
            &[][..],
        ] {
            let (status, body) =
                ScriptCapacityHistoryChartResponse::new(chart(window), &history).unwrap_err();
            assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{window:?}");
            assert!(
                body.0
                    .message
                    .contains("are not the last of its history's 4 days"),
                "{window:?}: {}",
                body.0.message
            );
        }
    }

    #[test]
    fn list_params_deserializes_unused_query_schema_fields() {
        let uri: Uri = "/scripts?decoder_type=typeid&cursor=cursor-token&limit=25"
            .parse()
            .unwrap();
        let Query(params) = Query::<ListParams>::try_from_uri(&uri).unwrap();

        assert_eq!(params.cursor.as_deref(), Some("cursor-token"));
        assert_eq!(params.limit, 25);
    }

    #[test]
    fn code_cell_query_keeps_hash_type_field() {
        let uri: Uri = "/scripts/code-cell?code_hash=0x1234&hash_type=data"
            .parse()
            .unwrap();
        let Query(params) = Query::<CodeCellQuery>::try_from_uri(&uri).unwrap();

        assert_eq!(params.code_hash, "0x1234");
        assert_eq!(params.hash_type.as_deref(), Some("data"));

        let uri: Uri = "/scripts/code-cell?code_hash=0x1234".parse().unwrap();
        let Query(params) = Query::<CodeCellQuery>::try_from_uri(&uri).unwrap();
        assert_eq!(params.hash_type, None);
    }

    /// When the code cell has been consumed, the lookup by data hash the
    /// script resolution uses (`find_any_cell_by_data_hash`) must still find
    /// it via the preserved CF_CELL_BY_DATA_HASH index entry + consumed cell
    /// lookup. (It tested `resolve_code_cell`, a test-only copy of that path
    /// removed by the fix round of lane rd/api-lock-names, T N4.)
    #[test]
    fn a_consumed_code_cell_is_found_by_its_data_hash() {
        use ckbadger_store::{CkbadgerStore, LiveCellInfo, StoreBatch};
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());

        let tx_hash = vec![0xCB; 32];
        let output_index: i16 = 0;
        let block_num: i64 = 5;
        let data_hash = vec![0xEE; 32];

        // Write cell payload (append-only — never deleted).
        let outpoint_key = ckbadger_store::keys::encode_outpoint(&tx_hash, output_index);
        let cell_info = LiveCellInfo {
            capacity: 200_00000000,
            lock_code_hash: [0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![0x33; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 100,
            udt_amount: None,
            data_hash: None,
        };
        let payload = cell_info.encode().unwrap();
        store
            .put_cf(store.cf_cells(), &outpoint_key, &payload)
            .unwrap();

        // Write consumed cell metadata (not live — no CF_LIVE_CELLS entry).
        let mut batch = StoreBatch::new(&store);
        batch.put_consumed_cell(&tx_hash, output_index, &cell_info, block_num, 10, 1);
        batch.commit().unwrap();

        // Write CF_CELL_BY_DATA_HASH index entry (preserved on consumption).
        let mut batch = StoreBatch::new(&store);
        batch.put_cell_by_data_hash(
            &data_hash,
            block_num,
            &tx_hash,
            output_index,
            ckbadger_store::CodeCellPlace {
                tx_index: 0,
                timestamp_ms: 0,
            },
        );
        batch.commit().unwrap();

        let (resolved_tx, resolved_idx, _) = store
            .find_any_cell_by_data_hash(&data_hash, &store)
            .unwrap()
            .expect("the consumed code cell");
        assert_eq!(
            resolved_tx, tx_hash,
            "should resolve consumed code cell via data_hash index"
        );
        assert_eq!(resolved_idx, 0);
    }

    #[test]
    fn reference_own_stats_serves_the_reference_rows_own_numbers() {
        let info = ScriptReferenceInfo {
            reference_hash: vec![0xAA; 32],
            hash_type: 1,
            lock_cells_count: 4,
            type_cells_count: 3,
            lock_live_cells_count: 3,
            type_live_cells_count: 2,
            lock_owned_capacity_sum: 100_00000000,
            type_owned_capacity_sum: 50_00000000,
            lock_owned_knowledge_sum: 61_00000000,
            type_owned_knowledge_sum: 10_00000000,
            ..Default::default()
        };
        let (cells, live, owned_capacity, owned_knowledge) =
            reference_own_stats(Some(&info)).unwrap();
        assert_eq!(cells, 7);
        assert_eq!(live, 5);
        assert_eq!(owned_capacity, 150_00000000);
        assert_eq!(owned_knowledge, 71_00000000);
    }

    #[test]
    fn reference_own_stats_reports_zero_for_unindexed_reference() {
        // A pair with no usage row was never used; zero is the truth, not a
        // fallback into some other deployment's (or hash type's) numbers.
        assert_eq!(reference_own_stats(None).unwrap(), (0, 0, 0, 0));
    }

    #[test]
    fn reference_own_stats_rejects_invalid_reference_totals() {
        let info = ScriptReferenceInfo {
            reference_hash: vec![0xEE; 32],
            hash_type: 1,
            lock_owned_capacity_sum: 100,
            lock_owned_knowledge_sum: 101,
            ..Default::default()
        };
        let err = reference_own_stats(Some(&info)).unwrap_err();
        assert_eq!(err.0, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(err
            .1
             .0
            .message
            .contains("live common knowledge size exceeds total"));
    }
}
