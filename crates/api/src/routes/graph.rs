use axum::{
    extract::{Path, Query, State},
    routing::get,
    Router,
};
use ckb_types::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

use crate::response::{ok, ApiError, ApiResult, ApiRouteError};
use crate::routes::proposal_window::{
    canonical_zone, resolve_block_proposals, ProposalCommitment, ZoneProposal,
};
use crate::routes::tx_lookup::{fetch_transaction_lookup, pending_transaction_resource_error};
use crate::utils::{parse_hash32, parse_output_index, validate_block_number};
use crate::AppState;
use tracing::instrument;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/graph/cell/{tx_hash}/{output_index}", get(get_cell_graph))
        .route("/graph/transaction/{hash}", get(get_tx_graph))
        .route("/graph/proposals/{block_number}", get(get_proposal_graph))
}

#[derive(Debug, Deserialize)]
pub struct GraphParams {
    #[serde(default = "default_depth")]
    depth: i32,
}

fn default_depth() -> i32 {
    2
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphNode {
    pub id: String,
    pub node_type: String,
    pub label: String,
    pub data: serde_json::Value,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphLink {
    pub source: String,
    pub target: String,
    pub link_type: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphResponse {
    pub nodes: Vec<GraphNode>,
    pub links: Vec<GraphLink>,
}

/// The node's copy of a transaction the index holds. Both graph handlers ask
/// only after the index found the transaction, so a hash that is not 32 bytes
/// or a transaction the node does not store is a broken invariant (an internal
/// error, as for every other node store caller), never an empty graph.
fn indexed_node_transaction(
    ckb_store: &ckb_store_reader::CkbChainReader,
    tx_hash: &[u8],
) -> Result<ckb_types::core::TransactionView, ApiRouteError> {
    let hash: [u8; 32] = tx_hash.try_into().map_err(|_| {
        ApiError::internal(format!(
            "indexed transaction hash 0x{} has {} bytes, expected 32",
            hex::encode(tx_hash),
            tx_hash.len()
        ))
    })?;
    ckb_store
        .get_transaction(&hash)
        .map_err(ApiError::node_store)?
        .ok_or_else(|| {
            ApiError::internal(format!(
                "transaction 0x{} is indexed but not in the node DB",
                hex::encode(hash)
            ))
        })
}

/// Get the inputs for a transaction by reading the raw CKB block data.
/// Returns Vec<(prev_tx_hash, prev_output_index)> for non-cellbase transactions.
fn get_tx_inputs_from_ckb_store(
    ckb_store: &ckb_store_reader::CkbChainReader,
    tx_hash: &[u8],
) -> Result<Vec<(Vec<u8>, i16)>, ApiRouteError> {
    let tx_view = indexed_node_transaction(ckb_store, tx_hash)?;

    let inputs = tx_view.inputs();
    let mut result = Vec::with_capacity(inputs.len());
    for i in 0..inputs.len() {
        let input = inputs.get(i).unwrap();
        let prev_outpoint = input.previous_output();
        let prev_tx_hash: [u8; 32] = prev_outpoint.tx_hash().unpack();
        let prev_index: u32 = prev_outpoint.index().unpack();
        // Skip null outpoints (cellbase inputs)
        if prev_tx_hash == [0u8; 32] {
            continue;
        }
        result.push((prev_tx_hash.to_vec(), prev_index as i16));
    }
    Ok(result)
}

/// Get the outputs for a transaction by reading the raw CKB block data.
/// Returns Vec<(output_index, capacity)>.
fn get_tx_outputs_from_ckb_store(
    ckb_store: &ckb_store_reader::CkbChainReader,
    tx_hash: &[u8],
) -> Result<Vec<(i16, i64)>, ApiRouteError> {
    let tx_view = indexed_node_transaction(ckb_store, tx_hash)?;

    let outputs = tx_view.outputs();
    let mut result = Vec::with_capacity(outputs.len());
    for i in 0..outputs.len() {
        let output = outputs.get(i).unwrap();
        let capacity: u64 = output.capacity().unpack();
        result.push((i as i16, capacity as i64));
    }
    Ok(result)
}

fn append_consumed_by_relation(
    nodes: &mut Vec<GraphNode>,
    links: &mut Vec<GraphLink>,
    cell_id: &str,
    consumed_by_tx: Option<&[u8]>,
    consumed_at_block: i64,
) {
    let Some(consumed_by_tx) = consumed_by_tx else {
        return;
    };

    let consumed_hash = format!("0x{}", hex::encode(consumed_by_tx));
    let consumed_tx_id = format!("tx-{}", consumed_hash);
    let block_number = if consumed_at_block > 0 {
        Some(consumed_at_block)
    } else {
        None
    };

    if !nodes.iter().any(|n| n.id == consumed_tx_id) {
        nodes.push(GraphNode {
            id: consumed_tx_id.clone(),
            node_type: "transaction".to_string(),
            label: format!(
                "TX ...{}",
                &consumed_hash[consumed_hash.len().saturating_sub(8)..]
            ),
            data: serde_json::json!({
                "hash": consumed_hash,
                "blockNumber": block_number,
            }),
        });
    }

    if !links
        .iter()
        .any(|l| l.source == cell_id && l.target == consumed_tx_id && l.link_type == "consumed_by")
    {
        links.push(GraphLink {
            source: cell_id.to_string(),
            target: consumed_tx_id,
            link_type: "consumed_by".to_string(),
        });
    }
}

#[instrument(skip(state), level = "debug")]
async fn get_cell_graph(
    State(state): State<Arc<AppState>>,
    Path((tx_hash, output_index)): Path<(String, i32)>,
    Query(params): Query<GraphParams>,
) -> ApiResult<GraphResponse> {
    let hash_bytes = parse_hash32(&tx_hash, "tx_hash")?;

    let mut nodes = Vec::new();
    let mut links = Vec::new();
    let depth = params.depth.clamp(1, 5);

    // Narrowed before it is echoed back: the old `as i16` wrapped, so a request
    // for output 65536 was answered with output 0's capacity and block while
    // still reporting `"outputIndex": 65536`.
    let output_idx = parse_output_index(output_index, "output index")?;

    let cell_id = format!("cell-{}-{}", tx_hash, output_index);

    // Look up the transaction to verify it exists
    let store = state.store.clone();
    let ao_store = state.append_only_store.clone();
    let hash_c = hash_bytes.clone();
    let (tx_info, live_cell, consumed_cell) =
        tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let tx_info = store.get_tx_location(&hash_c)?;
            let live_cell = store.get_cell(&hash_c, output_idx, &ao_store)?;
            let consumed_cell = match live_cell {
                Some(_) => None,
                None => match store.get_consumed_cell_info(&hash_c, output_idx, &ao_store)? {
                    Some(info) => {
                        let [consumer] = store
                            .consumer_tx_hashes(&[info.consumer_position()])?
                            .try_into()
                            .expect("one consumer position resolves to one hash");
                        Some((info, consumer))
                    }
                    None => None,
                },
            };
            Ok((tx_info, live_cell, consumed_cell))
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let block_number = match tx_info {
        Some((bn, _)) => bn,
        None => return Err(ApiError::not_found("Transaction not found")),
    };

    let (cell_info, status_str, consumed_by_tx, consumed_at_block): (
        ckbadger_store::PositionedCellInfo,
        &str,
        Option<Vec<u8>>,
        i64,
    ) = match (live_cell, consumed_cell) {
        (Some(info), _) => (info, "live", None, 0),
        (None, Some((info, consumer))) => (
            info.to_positioned_cell_info(),
            "dead",
            Some(consumer.to_vec()),
            info.consumed_at_block,
        ),
        (None, None) => return Err(ApiError::not_found("Cell not found")),
    };

    let capacity_str = cell_info.capacity.to_string();

    nodes.push(GraphNode {
        id: cell_id.clone(),
        node_type: "cell".to_string(),
        label: format!("{} CKB", parse_capacity(&capacity_str)?),
        data: serde_json::json!({
            "txHash": format!("0x{}", hex::encode(&hash_bytes)),
            "outputIndex": output_index,
            "capacity": capacity_str,
            "status": status_str,
            "createdAtBlock": cell_info.created_at_block,
            "consumedAtBlock": if consumed_at_block > 0 { Some(consumed_at_block) } else { None },
        }),
    });

    let created_tx_id = format!("tx-{}", tx_hash);
    nodes.push(GraphNode {
        id: created_tx_id.clone(),
        node_type: "transaction".to_string(),
        label: format!("TX ...{}", &tx_hash[tx_hash.len().saturating_sub(8)..]),
        data: serde_json::json!({
            "hash": tx_hash,
            "blockNumber": block_number,
        }),
    });

    links.push(GraphLink {
        source: created_tx_id.clone(),
        target: cell_id.clone(),
        link_type: "creates".to_string(),
    });

    // Get inputs of the creating transaction (depth > 1)
    if depth > 1 {
        if let Some(ref ckb_store) = state.ckb_store {
            let inputs = get_tx_inputs_from_ckb_store(ckb_store, &hash_bytes)?;

            if !inputs.is_empty() {
                let store = state.store.clone();
                let ao_store = state.append_only_store.clone();
                let inputs_c = inputs.clone();
                let (cell_map, consumed_map) =
                    tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
                        let outpoints: Vec<(&[u8], i16)> =
                            inputs_c.iter().map(|(h, i)| (h.as_slice(), *i)).collect();
                        let cell_map = store.get_cells_batch(&outpoints, &ao_store)?;
                        let consumed_map = store.get_consumed_cells_batch(&outpoints, &ao_store)?;
                        Ok((cell_map, consumed_map))
                    })
                    .await
                    .map_err(|e| ApiError::internal(e.to_string()))?
                    .map_err(|e| ApiError::internal(e.to_string()))?;

                for (prev_tx_hash, prev_idx) in &inputs {
                    let prev_cell_id = format!("cell-0x{}-{}", hex::encode(prev_tx_hash), prev_idx);

                    let label = cell_map
                        .get(&(prev_tx_hash.clone(), *prev_idx))
                        .or_else(|| consumed_map.get(&(prev_tx_hash.clone(), *prev_idx)))
                        .map(|c| {
                            parse_capacity(&c.capacity.to_string())
                                .map(|amount| format!("{amount} CKB"))
                        })
                        .transpose()?
                        .unwrap_or_else(|| "?".to_string());

                    nodes.push(GraphNode {
                        id: prev_cell_id.clone(),
                        node_type: "cell".to_string(),
                        label,
                        data: serde_json::json!({
                            "txHash": format!("0x{}", hex::encode(prev_tx_hash)),
                            "outputIndex": prev_idx,
                            "status": "dead",
                        }),
                    });

                    links.push(GraphLink {
                        source: prev_cell_id,
                        target: created_tx_id.clone(),
                        link_type: "consumed_by".to_string(),
                    });
                }
            }
        }
    }

    if status_str == "dead" {
        append_consumed_by_relation(
            &mut nodes,
            &mut links,
            &cell_id,
            consumed_by_tx.as_deref(),
            consumed_at_block,
        );
    }

    ok(GraphResponse { nodes, links })
}

#[instrument(skip(state), level = "debug")]
async fn get_tx_graph(
    State(state): State<Arc<AppState>>,
    Path(hash): Path<String>,
    Query(_params): Query<GraphParams>,
) -> ApiResult<GraphResponse> {
    let hash_bytes = parse_hash32(&hash, "transaction hash")?;

    let mut nodes = Vec::new();
    let mut links = Vec::new();

    // Look up transaction
    let store = state.store.clone();
    let hash_c = hash_bytes.clone();
    let tx_result = tokio::task::spawn_blocking(move || store.get_tx_by_hash(&hash_c))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let (block_number, _tx_idx, tx_entry) = match tx_result {
        Some(info) => info,
        None => {
            if let Some(tx_lookup) = fetch_transaction_lookup(&state.node_rpc, &hash)
                .await
                .map_err(ApiError::internal)?
            {
                if tx_lookup.is_pending_like() {
                    return Err(ApiError::bad_request(pending_transaction_resource_error(
                        &hash,
                        tx_lookup.status_str(),
                        "Graph data",
                    )));
                }
            }
            return Err(ApiError::not_found("Transaction not found"));
        }
    };

    let tx_id = format!("tx-{}", hash);

    nodes.push(GraphNode {
        id: tx_id.clone(),
        node_type: "transaction".to_string(),
        label: format!("TX ...{}", &hash[hash.len().saturating_sub(8)..]),
        data: serde_json::json!({
            "hash": hash,
            "blockNumber": block_number,
            "fee": tx_entry.fee.to_string(),
            "isCellbase": tx_entry.is_cellbase,
        }),
    });

    // Get inputs (unless cellbase)
    if !tx_entry.is_cellbase {
        if let Some(ref ckb_store) = state.ckb_store {
            let inputs = get_tx_inputs_from_ckb_store(ckb_store, &hash_bytes)?;

            if !inputs.is_empty() {
                // Batch lookup cells
                let store = state.store.clone();
                let ao_store = state.append_only_store.clone();
                let inputs_c = inputs.clone();
                let (live_map, consumed_map) =
                    tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
                        let outpoints: Vec<(&[u8], i16)> =
                            inputs_c.iter().map(|(h, i)| (h.as_slice(), *i)).collect();
                        let live_map = store.get_cells_batch(&outpoints, &ao_store)?;
                        let consumed_map = store.get_consumed_cells_batch(&outpoints, &ao_store)?;
                        Ok((live_map, consumed_map))
                    })
                    .await
                    .map_err(|e| ApiError::internal(e.to_string()))?
                    .map_err(|e| ApiError::internal(e.to_string()))?;

                for (prev_tx_hash, prev_idx) in inputs {
                    let prev_tx_hex = format!("0x{}", hex::encode(&prev_tx_hash));
                    let input_cell_id = format!("cell-{}-{}", prev_tx_hex, prev_idx);

                    let label = live_map
                        .get(&(prev_tx_hash.clone(), prev_idx))
                        .or_else(|| consumed_map.get(&(prev_tx_hash.clone(), prev_idx)))
                        .map(|c| {
                            parse_capacity(&c.capacity.to_string())
                                .map(|amount| format!("{amount} CKB"))
                        })
                        .transpose()?
                        .unwrap_or_else(|| "?".to_string());

                    nodes.push(GraphNode {
                        id: input_cell_id.clone(),
                        node_type: "cell".to_string(),
                        label,
                        data: serde_json::json!({
                            "txHash": prev_tx_hex,
                            "outputIndex": prev_idx,
                            "status": "dead",
                        }),
                    });

                    links.push(GraphLink {
                        source: input_cell_id,
                        target: tx_id.clone(),
                        link_type: "input".to_string(),
                    });
                }
            }
        }
    }

    // Get outputs from CKB store (most accurate) or from ckbadger-store cells
    if let Some(ref ckb_store) = state.ckb_store {
        let outputs = get_tx_outputs_from_ckb_store(ckb_store, &hash_bytes)?;

        if !outputs.is_empty() {
            // Batch check which outputs are live
            let store = state.store.clone();
            let ao_store = state.append_only_store.clone();
            let hash_c = hash_bytes.clone();
            let output_indices: Vec<i16> = outputs.iter().map(|(idx, _)| *idx).collect();
            let live_set = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
                let mut live = std::collections::HashSet::new();
                for idx in &output_indices {
                    if store.get_cell(&hash_c, *idx, &ao_store)?.is_some() {
                        live.insert(*idx);
                    }
                }
                Ok(live)
            })
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(|e| ApiError::internal(e.to_string()))?;

            for (output_index, capacity) in outputs {
                let output_cell_id = format!("cell-{}-{}", hash, output_index);
                let capacity_str = capacity.to_string();
                let is_live = live_set.contains(&output_index);

                nodes.push(GraphNode {
                    id: output_cell_id.clone(),
                    node_type: "cell".to_string(),
                    label: format!("{} CKB", parse_capacity(&capacity_str)?),
                    data: serde_json::json!({
                        "txHash": hash,
                        "outputIndex": output_index,
                        "capacity": capacity_str,
                        "status": if is_live { "live" } else { "dead" },
                    }),
                });

                links.push(GraphLink {
                    source: tx_id.clone(),
                    target: output_cell_id,
                    link_type: "output".to_string(),
                });
            }
        }
    } else {
        // Fallback: look up live cells created by this tx from the store.
        // This won't show consumed outputs.
        let store = state.store.clone();
        let ao_store = state.append_only_store.clone();
        let hash_c = hash_bytes.clone();
        let live_cells = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let iter = store.iterator_cf(
                store.cf_live_cells(),
                rocksdb::IteratorMode::From(&hash_c, rocksdb::Direction::Forward),
            );
            let mut results = Vec::new();
            for item in iter.flatten() {
                let (key, _) = item;
                if !live_cell_key_matches_tx_hash(&key, &hash_c) {
                    break;
                }
                let output_index = i16::from_be_bytes([key[32], key[33]]);
                if let Some(info) = store.get_live_cell_by_outpoint_key(&key, &ao_store)? {
                    results.push((output_index, info));
                }
            }
            Ok(results)
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;

        for (output_index, info) in live_cells {
            let output_cell_id = format!("cell-{}-{}", hash, output_index);
            let capacity_str = info.capacity.to_string();

            nodes.push(GraphNode {
                id: output_cell_id.clone(),
                node_type: "cell".to_string(),
                label: format!("{} CKB", parse_capacity(&capacity_str)?),
                data: serde_json::json!({
                    "txHash": hash,
                    "outputIndex": output_index,
                    "capacity": capacity_str,
                    "status": "live",
                }),
            });

            links.push(GraphLink {
                source: tx_id.clone(),
                target: output_cell_id,
                link_type: "output".to_string(),
            });
        }
    }

    ok(GraphResponse { nodes, links })
}

fn live_cell_key_matches_tx_hash(key: &[u8], tx_hash: &[u8]) -> bool {
    key.len() >= 34 && tx_hash.len() == 32 && &key[..32] == tx_hash
}

fn parse_capacity(
    capacity: &str,
) -> Result<String, (axum::http::StatusCode, axum::Json<ApiError>)> {
    let shannons = capacity.parse::<u64>().map_err(|error| {
        ApiError::internal(format!("invalid graph capacity {capacity:?}: {error}"))
    })?;
    let (divisor, suffix): (u128, &str) = if shannons >= 100_000_000_000_000 {
        (100_000_000_000_000, "M")
    } else if shannons >= 100_000_000_000 {
        (100_000_000_000, "K")
    } else {
        (100_000_000, "")
    };
    let rounded_hundredths = (u128::from(shannons) * 100 + divisor / 2) / divisor;
    Ok(format!(
        "{}.{:02}{suffix}",
        rounded_hundredths / 100,
        rounded_hundredths % 100
    ))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalGraphResponse {
    pub nodes: Vec<GraphNode>,
    pub links: Vec<GraphLink>,
    pub metadata: ProposalGraphMetadata,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalGraphMetadata {
    pub source_block: i64,
    pub total_proposals: i32,
    /// Proposals whose id names a transaction committed INSIDE this block's
    /// window (the graph's commit blocks, the ones it draws a "commits" link
    /// to); a copy committed outside it, on another block's proposal, has its
    /// node and no link, and is not counted. The block page's tally and the
    /// pipeline's chip state count a proposal whose id names any committed
    /// transaction (READ-Q2 Q2-8 a): #21,120,342 is "all committed" on its
    /// page and 2 of 6 here.
    pub committed_count: i32,
    pub commitment_window: ProposalCommitmentWindow,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalCommitmentWindow {
    pub close: i64,
    pub far: i64,
    pub earliest_commit_block: i64,
    pub latest_commit_block: i64,
}

#[instrument(skip(state), level = "debug")]
async fn get_proposal_graph(
    State(state): State<Arc<AppState>>,
    Path(block_number): Path<i64>,
) -> ApiResult<ProposalGraphResponse> {
    let block_number = validate_block_number(block_number, "block number")?;
    // Asked before the first store read: the consensus parameters' first load
    // asks the node with no view pinned (`crate::ask_node`). The outcome is
    // kept for where it is used: a block the store lacks is still a 404.
    let window = state
        .consensus()
        .await
        .map(|consensus| consensus.tx_proposal_window);
    let store = state.store.clone();
    let block_header = tokio::task::spawn_blocking(move || store.get_block_header(block_number))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Block not found"))?;

    let block_hash = block_header.hash;

    // NC-Max: a proposal commits `closest ..= farthest` blocks later, per the
    // chain's consensus window.
    let window = window?;
    let earliest_commit = block_number + window.closest();
    let latest_commit = block_number + window.farthest();

    // The block's proposal zone (own + embedded uncles') and what every
    // proposal committed: the one resolver the block page's rows, the proposal
    // fees and the pipeline read (READ-Q Q3; it was the window scan, first
    // match wins). Without the node reader the zone is unknown, and unknown is
    // not zero: the error the three other proposal routes answer (READ-Q2
    // Q2-4; POSTMORTEM API-012, API-013), where it answered no proposals.
    let node = state.ckb_store.clone().ok_or_else(|| {
        ApiError::internal(format!(
            "block {block_number} proposals graph reads the block's proposal zone from the \
             node DB; configure ckb_db_path so the API can open it"
        ))
    })?;
    let store = state.store.clone();
    let zones = state.proposal_zones.clone();
    let resolved: Vec<(ZoneProposal, Vec<ProposalCommitment>)> =
        tokio::task::spawn_blocking(move || -> Result<_, String> {
            let tip = store
                .get_sync_tip_block()
                .map_err(|e| format!("block {block_number} graph: sync tip read: {e}"))?
                .ok_or_else(|| {
                    format!("block {block_number} graph: indexed block exists without a tip")
                })?
                .0;
            let zone = canonical_zone(&node, &store, &zones, tip, block_number)?;
            let commitments = resolve_block_proposals(&store, window, block_number, &zone, |n| {
                canonical_zone(&node, &store, &zones, tip, n)
            })?;
            Ok(zone.iter().cloned().zip(commitments).collect())
        })
        .await
        .map_err(|e| ApiError::internal(format!("block {block_number} graph task: {e}")))?
        .map_err(ApiError::internal)?;

    let proposals_count = resolved.len() as i32;

    let mut nodes = Vec::new();
    let mut links = Vec::new();

    let source_block_id = format!("block-{}", block_number);
    nodes.push(GraphNode {
        id: source_block_id.clone(),
        node_type: "source_block".to_string(),
        label: format!("Block #{}", block_number),
        data: serde_json::json!({
            "blockNumber": block_number,
            "blockHash": format!("0x{}", hex::encode(&block_hash)),
            "proposalsCount": proposals_count,
            "role": "proposer"
        }),
    });

    let mut commit_blocks_seen: HashMap<i64, i32> = HashMap::new();
    let mut committed_count = 0;

    // One node a proposal whose id names a committed transaction, each such
    // transaction in its `commitments` (inside the window or outside it, and
    // the other block's proposal it was committed on, as the block page says);
    // a "commits" link to each commit block inside the window, the graph's.
    for (proposal, commitments) in &resolved {
        if commitments.is_empty() {
            continue;
        }
        let proposal_id_hex = format!("0x{}", hex::encode(&proposal.short_id));
        let proposal_node_id = format!("proposal-{}", proposal_id_hex);
        nodes.push(GraphNode {
            id: proposal_node_id.clone(),
            node_type: "proposal".to_string(),
            label: format!(
                "...{}",
                &proposal_id_hex[proposal_id_hex.len().saturating_sub(8)..]
            ),
            data: serde_json::json!({
                "proposalId": proposal_id_hex,
                "commitments": commitments.iter().map(|c| serde_json::json!({
                    "txHash": format!("0x{}", hex::encode(c.tx_hash)),
                    "commitBlock": c.block_number,
                    "distance": c.block_number - block_number,
                    "inWindow": c.in_window,
                    "committedOn": c.committed_on.as_ref().map(|hit| serde_json::json!({
                        "blockNumber": hit.block_number,
                        "uncle": hit.uncle.as_ref().map(|uncle| serde_json::json!({
                            "number": uncle.number,
                            "hash": format!("0x{}", hex::encode(uncle.hash)),
                        })),
                    })),
                })).collect::<Vec<_>>(),
                // Names the embedded uncle when the id came from its
                // proposal zone rather than the source block's own.
                // `null` for a directly proposed id.
                "proposedInUncle": proposal.uncle.as_ref().map(|uncle| {
                    serde_json::json!({
                        "blockNumber": uncle.number,
                        "blockHash": format!("0x{}", hex::encode(uncle.hash)),
                    })
                }),
            }),
        });

        links.push(GraphLink {
            source: source_block_id.clone(),
            target: proposal_node_id.clone(),
            link_type: "proposes".to_string(),
        });

        let mut in_window = false;
        for commitment in commitments.iter().filter(|c| c.in_window) {
            in_window = true;
            *commit_blocks_seen
                .entry(commitment.block_number)
                .or_insert(0) += 1;
            links.push(GraphLink {
                source: proposal_node_id.clone(),
                target: format!("commit-block-{}", commitment.block_number),
                link_type: "commits".to_string(),
            });
        }
        if in_window {
            committed_count += 1;
        }
    }

    for (commit_block, commit_count) in commit_blocks_seen {
        let distance = commit_block - block_number;
        let commit_block_id = format!("commit-block-{}", commit_block);

        let speed_category = if distance <= 4 {
            "fast"
        } else if distance <= 7 {
            "medium"
        } else {
            "slow"
        };

        nodes.push(GraphNode {
            id: commit_block_id,
            node_type: "commit_block".to_string(),
            label: format!("Block #{}", commit_block),
            data: serde_json::json!({
                "blockNumber": commit_block,
                "distance": distance,
                "committedCount": commit_count,
                "speedCategory": speed_category,
                "role": "committer"
            }),
        });
    }

    ok(ProposalGraphResponse {
        nodes,
        links,
        metadata: ProposalGraphMetadata {
            source_block: block_number,
            total_proposals: proposals_count,
            committed_count,
            commitment_window: ProposalCommitmentWindow {
                close: window.closest(),
                far: window.farthest(),
                earliest_commit_block: earliest_commit,
                latest_commit_block: latest_commit,
            },
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_capacity_small() {
        assert_eq!(parse_capacity("10000000000").unwrap(), "100.00");
    }

    #[test]
    fn test_parse_capacity_thousands() {
        // 100_000_000_000_000 shannon = 1_000_000 CKB = 1.00M
        assert_eq!(parse_capacity("100000000000000").unwrap(), "1.00M");
    }

    #[test]
    fn test_parse_capacity_millions() {
        assert_eq!(parse_capacity("100000000000000000").unwrap(), "1000.00M");
    }

    #[test]
    fn test_parse_capacity_zero() {
        assert_eq!(parse_capacity("0").unwrap(), "0.00");
    }

    #[test]
    fn malformed_capacity_must_not_be_labeled_zero() {
        assert!(parse_capacity("not a capacity").is_err());
    }

    #[test]
    fn test_live_cell_key_matches_tx_hash() {
        let tx_hash = vec![0x11; 32];
        let mut key = tx_hash.clone();
        key.extend_from_slice(&0_i16.to_be_bytes());
        assert!(live_cell_key_matches_tx_hash(&key, &tx_hash));
        assert!(!live_cell_key_matches_tx_hash(&key[..33], &tx_hash));
        assert!(!live_cell_key_matches_tx_hash(&key, &[0x22; 32]));
    }

    #[test]
    fn test_graph_response_serialization() {
        let resp = GraphResponse {
            nodes: vec![GraphNode {
                id: "tx-0xabc".to_string(),
                node_type: "transaction".to_string(),
                label: "TX ...abc".to_string(),
                data: serde_json::json!({"hash": "0xabc"}),
            }],
            links: vec![GraphLink {
                source: "tx-0xabc".to_string(),
                target: "cell-0xabc-0".to_string(),
                link_type: "output".to_string(),
            }],
        };

        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["nodes"][0]["nodeType"], "transaction");
        assert_eq!(json["links"][0]["linkType"], "output");
    }

    #[test]
    fn test_proposal_graph_metadata_serialization() {
        let metadata = ProposalGraphMetadata {
            source_block: 100,
            total_proposals: 10,
            committed_count: 8,
            commitment_window: ProposalCommitmentWindow {
                close: 2,
                far: 10,
                earliest_commit_block: 102,
                latest_commit_block: 110,
            },
        };

        let json = serde_json::to_value(&metadata).unwrap();
        assert_eq!(json["sourceBlock"], 100);
        assert_eq!(json["totalProposals"], 10);
        assert_eq!(json["committedCount"], 8);
        assert_eq!(json["commitmentWindow"]["close"], 2);
        assert_eq!(json["commitmentWindow"]["far"], 10);
    }

    #[test]
    fn test_append_consumed_by_relation_adds_tx_node_and_link() {
        let mut nodes = vec![GraphNode {
            id: "cell-0xabc-0".to_string(),
            node_type: "cell".to_string(),
            label: "100 CKB".to_string(),
            data: serde_json::json!({}),
        }];
        let mut links = Vec::new();
        let consumed_by_tx = [0x11u8; 32];

        append_consumed_by_relation(
            &mut nodes,
            &mut links,
            "cell-0xabc-0",
            Some(&consumed_by_tx),
            123,
        );

        assert_eq!(nodes.len(), 2);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].source, "cell-0xabc-0");
        assert_eq!(links[0].link_type, "consumed_by");
        assert_eq!(nodes[1].node_type, "transaction");
        assert!(nodes[1].data["hash"].as_str().unwrap().starts_with("0x"));
        assert_eq!(nodes[1].data["blockNumber"].as_i64(), Some(123));
    }

    #[test]
    fn test_append_consumed_by_relation_no_consumer_is_noop() {
        let mut nodes = vec![GraphNode {
            id: "cell-0xabc-0".to_string(),
            node_type: "cell".to_string(),
            label: "100 CKB".to_string(),
            data: serde_json::json!({}),
        }];
        let mut links = Vec::new();

        append_consumed_by_relation(&mut nodes, &mut links, "cell-0xabc-0", None, 0);

        assert_eq!(nodes.len(), 1);
        assert!(links.is_empty());
    }
}
