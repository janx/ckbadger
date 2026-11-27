use axum::{
    extract::{Query, State},
    routing::get,
    Router,
};
use ckbadger_common::{hardforks_for_network, normalize_network};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use crate::consensus::{load_hardfork_features, HardforkFeature};
use crate::response::{ok, ApiError, ApiResult};
use crate::routes::scripts::first_code_cell_deployment;
use crate::utils::hash_type_to_string;
use crate::utils::script_resolution::{
    observed_type_id_references_from_versions, reference_form_member_version_with_lineage,
};
use crate::AppState;
use ckbadger_store::ReferenceCode;
use std::collections::{BTreeSet, HashMap, HashSet};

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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardforkTimelineResponse {
    pub network: String,
    pub tip_epoch: i64,
    pub tip_block: i64,
    /// Header timestamp (ms) of the genesis block — the clock
    /// `scriptDeployments[].timestampMs` uses; `null` while the store has no
    /// indexed header (R-10, the timeline's left end).
    pub genesis_timestamp_ms: Option<i64>,
    /// Header timestamp (ms) of the indexed tip block `tipBlock`; `null`
    /// while the store has no indexed header (R-10, the timeline's right end).
    pub tip_timestamp_ms: Option<i64>,
    pub events: Vec<HardforkEventResponse>,
    pub consensus_features: Vec<HardforkFeature>,
    pub script_deployments: Vec<ScriptDeploymentMarkerResponse>,
    /// One lane per reference `hash_type`, in VM order: `type`, `data1`,
    /// `data2`, `data` (CH-41).
    pub hash_type_lanes: Vec<HashTypeLaneResponse>,
}

/// The known script versions live cells use with one `hash_type`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HashTypeLaneResponse {
    pub hash_type: &'static str,
    /// Known versions (the registry's, with a family) that live cells use with
    /// this `hash_type` ([`live_use`]).
    pub known_versions: i64,
    /// Live cells whose lock or type uses one of those versions with this
    /// `hash_type` (a cell using it as both lock and type counts twice), exact
    /// decimal.
    pub live_references: String,
}

/// Each known version's hash types live cells use it with, by its binary.
type LiveHashTypes = HashMap<Vec<u8>, Vec<&'static str>>;

/// The lanes in VM order: `type` (resolved by type id), then the
/// data-hash forms by the CKB-VM version they run on.
const HASH_TYPE_LANES: [u8; 4] = [1, 2, 4, 0];

/// What live cells use of the known script versions, by hash type (polish lane
/// O: 204 of 284 known versions were "registered under no hash type, so no lane
/// holds them": the lanes read the registry's declared reference forms, not what
/// cells use). Every observed reference form with a live cell (its per-form
/// counter, `script_reference_info`) is resolved to the binary it runs now by
/// the one resolver ([`reference_form_member_version_with_lineage`]: a data form
/// its own hash where a code cell carries it, a type form its live code cell's
/// binary or its Type ID's canonical binding). A form that runs one known
/// version places that version in its hash type's lane and counts its live cells
/// there; a form that runs none (retired) or several (a generic type reference
/// whose live code cells hold several binaries) runs no one version and places
/// none. Each version's hash types are in [`HASH_TYPE_LANES`] order.
fn live_use(
    store: &ckbadger_store::CkbadgerStore,
    versions: &[(Vec<u8>, ckbadger_store::ScriptVersionInfo)],
) -> anyhow::Result<(LiveHashTypes, Vec<HashTypeLaneResponse>)> {
    let known: HashSet<&[u8]> = versions
        .iter()
        .filter(|(_, info)| info.family_id.is_some())
        .map(|(hash, _)| hash.as_slice())
        .collect();
    let observed_type_ids = observed_type_id_references_from_versions(versions);
    let mut used: HashMap<Vec<u8>, BTreeSet<u8>> = HashMap::new();
    let mut live_by_lane: HashMap<u8, i128> =
        HASH_TYPE_LANES.iter().map(|lane| (*lane, 0)).collect();
    for ((reference, hash_type), info) in store.list_script_reference_infos()? {
        anyhow::ensure!(
            info.lock_live_cells_count >= 0 && info.type_live_cells_count >= 0,
            "negative live reference counter: hash_type={hash_type} reference=0x{} lock={} type={}",
            hex::encode(&reference),
            info.lock_live_cells_count,
            info.type_live_cells_count
        );
        let live = i128::from(info.lock_live_cells_count)
            .checked_add(i128::from(info.type_live_cells_count))
            .ok_or_else(|| anyhow::anyhow!("live reference count overflow"))?;
        if live == 0 {
            continue;
        }
        anyhow::ensure!(
            HASH_TYPE_LANES.contains(&hash_type),
            "reference 0x{} is counted under hash_type {hash_type}, which no lane holds",
            hex::encode(&reference)
        );
        let ReferenceCode::One(version) = reference_form_member_version_with_lineage(
            store,
            hash_type,
            &reference,
            &|hash| known.contains(hash),
            Some(observed_type_ids.contains(&reference)),
        )?
        else {
            continue;
        };
        if !known.contains(version.as_slice()) {
            continue;
        }
        used.entry(version).or_default().insert(hash_type);
        let lane = live_by_lane
            .get_mut(&hash_type)
            .ok_or_else(|| anyhow::anyhow!("no lane for hash_type {hash_type}"))?;
        *lane = lane
            .checked_add(live)
            .ok_or_else(|| anyhow::anyhow!("live reference count overflow"))?;
    }
    let mut lanes = Vec::with_capacity(HASH_TYPE_LANES.len());
    for hash_type in HASH_TYPE_LANES {
        let known_versions = i64::try_from(
            used.values()
                .filter(|types| types.contains(&hash_type))
                .count(),
        )?;
        lanes.push(HashTypeLaneResponse {
            hash_type: lane_label(hash_type)?,
            known_versions,
            live_references: live_by_lane[&hash_type].to_string(),
        });
    }
    // every known version, a version no live cell uses with none
    let mut by_version = HashMap::with_capacity(known.len());
    for version in known {
        let types = used.get(version);
        let labels = HASH_TYPE_LANES
            .iter()
            .filter(|lane| types.is_some_and(|types| types.contains(lane)))
            .map(|lane| lane_label(*lane))
            .collect::<anyhow::Result<Vec<_>>>()?;
        by_version.insert(version.to_vec(), labels);
    }
    Ok((by_version, lanes))
}

/// A lane's hash type in its one wire word.
fn lane_label(hash_type: u8) -> anyhow::Result<&'static str> {
    hash_type_to_string(hash_type)
        .ok_or_else(|| anyhow::anyhow!("hash type lane {hash_type} has no label"))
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
    /// The hash types live cells use this version with ([`live_use`]), in lane
    /// order `type`, `data1`, `data2`, `data` — the lanes of `hashTypeLanes`
    /// this deployment belongs to; empty where no live cell uses it.
    pub live_hash_types: Vec<&'static str>,
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/hardforks", get(list_hardforks))
}

async fn list_hardforks(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HardforksQuery>,
) -> ApiResult<HardforkTimelineResponse> {
    let network_raw = query.network.as_deref().unwrap_or(&state.ckb_network);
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
    let evidence_state = state.clone();
    let network_owned = network.to_string();
    let hardforks_owned: Vec<_> = hardforks.to_vec();
    let result = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let tip = store.get_sync_tip_block()?;
        let (tip_block, tip_epoch) = tip
            .as_ref()
            .map_or((0i64, 0i64), |(num, header)| (*num, header.epoch_number));
        let (genesis_timestamp_ms, tip_timestamp_ms) = match &tip {
            None => (None, None),
            Some((number, header)) => {
                let genesis = store.get_block_header(0)?.ok_or_else(|| {
                    anyhow::anyhow!("store has indexed tip block {number} but no genesis header")
                })?;
                (Some(genesis.timestamp), Some(header.timestamp))
            }
        };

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

        let versions = store.list_script_versions()?;
        let (live_hash_types, hash_type_lanes) = live_use(&store, &versions)?;
        let mut script_deployments = Vec::new();
        for (version_hash, info) in versions {
            let Some(family_id) = info.family_id.as_deref() else {
                continue;
            };
            let family = store.get_script_family(family_id)?.ok_or_else(|| {
                anyhow::anyhow!(
                    "script version 0x{} points to missing family {}",
                    hex::encode(&version_hash),
                    family_id
                )
            })?;
            if family.family_id != family_id {
                anyhow::bail!(
                    "script version 0x{} family id mismatch: indexed={}, record={}",
                    hex::encode(&version_hash),
                    family_id,
                    family.family_id
                );
            }
            let Some(first) = first_code_cell_deployment(&evidence_state, &version_hash)? else {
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
            let live = live_hash_types.get(&version_hash).cloned().ok_or_else(|| {
                anyhow::anyhow!(
                    "known script version 0x{} has no live use read",
                    hex::encode(&version_hash)
                )
            })?;
            script_deployments.push(ScriptDeploymentMarkerResponse {
                family_name: family.name.clone(),
                version_name: info.name.unwrap_or(family.name),
                version_hash: format!("0x{}", hex::encode(version_hash)),
                code_cell_tx_hash: format!("0x{}", hex::encode(first.tx_hash)),
                tx_index: first.tx_index,
                code_cell_output_index: first.output_index,
                block_number: first.block_number,
                timestamp_ms: first.timestamp_ms,
                epoch_number,
                live_hash_types: live,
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
            network: network_owned,
            tip_epoch,
            tip_block,
            genesis_timestamp_ms,
            tip_timestamp_ms,
            events,
            consensus_features,
            script_deployments,
            hash_type_lanes,
        })
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?;

    ok(result)
}
