#![allow(clippy::type_complexity)]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{anyhow, bail, Context, Result};
#[cfg(test)]
use chrono::DateTime;
use chrono::Utc;
use dashmap::DashMap;
use rayon::prelude::*;
use tracing::{debug, info, warn};

use ckbadger_store::batch::StoreBatch;
use ckbadger_store::block_overlay::SharedBlockOverlay;
use ckbadger_store::types::{
    DailyActivityStats, DaoDailySnapshot, LiveCellSummary, MnftTypeIndex, ParticipantId,
    PositionedCellInfo, ScriptReferenceInfo, SporeTypeIndex, DOTCELL_SENTINEL_COLLECTION,
    SOLE_SPORES_SENTINEL_COLLECTION,
};
use ckbadger_store::CkbadgerStore;

use crate::db::writer::dotbit::resolve_dotbit_tx_activity;
use crate::db::writer::object_activity_acc::{
    BlockCollectionActivityCounts, ObjectCollectionActivityAccumulator,
};
use crate::db::writer::DaoSnapshotBoundary;
use crate::db::writer::LiveDaoBatch;
use crate::db::BatchWriter;
use crate::parser::{
    BitCellParser, BlockParser, CellParser, DaoParser, DidCkbParser, DotCellParser, DotbitParser,
    MnftParser, SporeParser, TransactionParser, UdtParser,
};

use crate::rpc::{BlockResponseWithCycles, CkbRpcClient};

use super::adaptive::*;
use super::checked_tx_count;
use super::dao_helpers::*;
use super::diagnostics::*;
use super::helpers::*;
use super::indexer::{
    persist_bulk_sync_completion_status, take_bulk_sync_completion_transition, Indexer,
    CACHE_INVALIDATION_INTERVAL,
};
use super::live_cell_summary::{
    CellSummaryContext, LiveCellSummaryCounter, LiveCellSummaryProjection,
};
use super::nft_helpers::*;
use super::sync_mode::*;
use super::token_helpers::*;
use super::types::{
    BatchWriteMetrics, CachedUdtCellInfo, DotbitTxActivityData, EntityDailyChanges,
    InputScriptHashes, TokenDailyChanges, TxData, UndatedEntityKey, UndatedScriptKey,
    UnresolvedLocalProbeSummary, UnresolvedRpcProbeSummary,
};
use super::undo::*;
use crate::db::writer::entity_stats::SharedEntityStatsOverlay;

/// Marks an invariant failure that occurred while constructing the atomic
/// domain batch, before either store commit can run. Retrying or rolling back
/// cannot change this deterministic result.
#[derive(Debug, thiserror::Error)]
#[error("pre-commit invariant failed in {component}: {source}")]
pub(crate) struct PreCommitInvariantError {
    component: &'static str,
    #[source]
    source: anyhow::Error,
}

impl PreCommitInvariantError {
    pub(crate) fn new(component: &'static str, source: anyhow::Error) -> Self {
        Self { component, source }
    }
}

/// A `.cell` name cell the live writer indexes: output index, decoded name,
/// records from the witness at that output's own index.
type LiveDotCellNameCell = (
    usize,
    crate::parser::DotCellNameData,
    Vec<crate::parser::dotcell::DotCellRecord>,
);

/// The `.cell` name cells a transaction creates, for the live writer.
///
/// A failure here is a deterministic property of committed chain data that
/// the strict decoder rejects (spec §Fail Fast: layout version, records hash,
/// own-index witness, UTF-8 label). Bulk build stops on the same block, so
/// live must stop the same way — a pre-commit invariant, never the
/// cleanup-and-retry path that would re-fetch and re-reject the block forever.
fn live_dotcell_name_cells(
    tx: &crate::rpc::TransactionView,
    block_number: i64,
) -> Result<Vec<LiveDotCellNameCell>> {
    DotCellParser::parse_name_cells_with_output_indices(tx).map_err(|source| {
        anyhow::Error::new(PreCommitInvariantError::new(
            "dotcell name cell",
            anyhow!("block={block_number}, {source:#}"),
        ))
    })
}

pub(super) fn collect_missing_input_outpoints<T>(
    all_input_outpoints: &[(Vec<u8>, i16)],
    input_cell_info: &HashMap<(Vec<u8>, i16), PositionedCellInfo>,
    same_batch_cells: &HashMap<(Vec<u8>, i16), T>,
) -> Vec<(Vec<u8>, i16)> {
    let mut seen = HashSet::new();
    all_input_outpoints
        .iter()
        .filter_map(|(tx_hash, output_index)| {
            let key = (tx_hash.clone(), *output_index);
            if input_cell_info.contains_key(&key) || same_batch_cells.contains_key(&key) {
                None
            } else if seen.insert(key.clone()) {
                Some(key)
            } else {
                None
            }
        })
        .collect()
}

fn ensure_pipeline_bulk_path_disabled(
    bulk_sync_mode: bool,
    first_block: i64,
    last_block: i64,
    chain_tip: u64,
) -> Result<()> {
    if bulk_sync_mode {
        bail!(
            "pipeline bulk path is disabled after bulk-build cutover: range {}-{} chain_tip={} \
             bulk-only writer/prefetch logic must not run; startup bulk sync must run through bulk build engine first",
            first_block,
            last_block,
            chain_tip
        );
    }
    Ok(())
}

fn resolve_live_dotbit_account_id_for_consume(
    key: &(Vec<u8>, i16),
    input_cell_info: &HashMap<(Vec<u8>, i16), PositionedCellInfo>,
    batch_cell_infos: &HashMap<(Vec<u8>, i16), PositionedCellInfo>,
    dotbit_map: &HashMap<(Vec<u8>, i16), Vec<u8>>,
) -> Option<Vec<u8>> {
    match input_cell_info
        .get(key)
        .or_else(|| batch_cell_infos.get(key))
    {
        // The id the cell was indexed under at creation is the one source: it
        // already applied the parser's id rule, so the type args never stand
        // in for it.
        Some(info) => info
            .type_code_hash
            .as_ref()
            .zip(info.type_hash_type)
            .filter(|(tc, hash_type)| DotbitParser::is_account_cell_type_script(*tc, *hash_type))
            .and_then(|_| dotbit_map.get(key).cloned()),
        None => dotbit_map.get(key).cloned(),
    }
}

/// Resolve consumed data_size and used_capacity from input cell info maps.
/// Fails fast if any input is unresolved — at this point all inputs should be resolved.
fn resolve_consumed_stats(
    tx_slice: &[TxData],
    input_cell_info: &HashMap<(Vec<u8>, i16), PositionedCellInfo>,
    batch_cell_infos: &HashMap<(Vec<u8>, i16), PositionedCellInfo>,
    block_number: i64,
) -> Result<(i64, i128)> {
    let mut data_size_consumed: i64 = 0;
    let mut used_capacity_consumed: i128 = 0;
    for tx in tx_slice.iter().filter(|tx| !tx.is_cellbase) {
        for input in &tx.inputs {
            let key = (
                input.previous_tx_hash.to_vec(),
                parsed_input_outpoint_index_i16(input.previous_output_index, "stats")?,
            );
            let info = input_cell_info
                .get(&key)
                .or_else(|| batch_cell_infos.get(&key))
                .ok_or_else(|| {
                    anyhow!(
                        "unresolved input cell info for stats accumulation: block={}, tx_hash=0x{}, idx={}",
                        block_number,
                        short_tx_hash(&key.0),
                        key.1
                    )
                })?;
            data_size_consumed += i64::from(info.data_size);
            used_capacity_consumed += i128::from(info.occupied_capacity());
        }
    }
    Ok((data_size_consumed, used_capacity_consumed))
}

fn parsed_cell_summary_projection(
    cell: &crate::parser::cell::ParsedCell,
    context: CellSummaryContext<'_>,
) -> Result<LiveCellSummaryProjection> {
    let has_type_script = cell.type_script_hash.is_some();
    let has_type_code_hash = cell.type_code_hash.is_some();
    let is_dao = cell
        .type_code_hash
        .as_deref()
        .zip(cell.type_hash_type)
        .is_some_and(|(hash, hash_type)| DaoParser::is_dao_code_hash(hash, hash_type));
    LiveCellSummaryProjection::from_parts(
        has_type_script,
        has_type_code_hash,
        is_dao,
        cell.data_size,
        context,
    )
}

fn positioned_cell_summary_projection(
    cell: &PositionedCellInfo,
    context: CellSummaryContext<'_>,
) -> Result<LiveCellSummaryProjection> {
    // The payload stores the type script's fields, not its hash: the script
    // is present iff its hash type and args are, which must agree with the
    // code hash.
    let has_type_script = cell.type_hash_type.is_some() && cell.type_args.is_some();
    let has_type_code_hash = cell.type_code_hash.is_some();
    let is_dao = cell
        .type_code_hash
        .as_ref()
        .zip(cell.type_hash_type)
        .is_some_and(|(hash, hash_type)| DaoParser::is_dao_code_hash(hash.as_slice(), hash_type));
    LiveCellSummaryProjection::from_parts(
        has_type_script,
        has_type_code_hash,
        is_dao,
        cell.data_size,
        context,
    )
}

/// One block's own contribution to `sync_status`: its tip and the
/// transactions, cells created and cells consumed it adds to the totals.
struct BlockSyncCounts {
    number: i64,
    hash: Vec<u8>,
    transactions: i64,
    cells_created: i64,
    cells_consumed: i64,
}

/// Build exact block-end summary snapshots from the same already-resolved
/// inputs and parsed outputs used by the canonical live writer.
///
/// The only RocksDB reads are the previous current/history point records. Cell
/// payloads are never re-read and no live-cell scan is possible on this path.
fn prepare_live_cell_summary_snapshots(
    store: &CkbadgerStore,
    all_parsed_blocks: &[crate::parser::block::ParsedBlock],
    all_tx_data: &[TxData],
    input_cell_info: &HashMap<(Vec<u8>, i16), PositionedCellInfo>,
    batch_cell_infos: &HashMap<(Vec<u8>, i16), PositionedCellInfo>,
) -> Result<Vec<LiveCellSummary>> {
    let first = all_parsed_blocks
        .first()
        .ok_or_else(|| anyhow!("cannot prepare live-cell summaries for an empty block batch"))?;
    let status = store.get_sync_status()?;
    let current = store.get_live_cell_summary()?;

    let mut counter = if first.number == 0 {
        if current.is_some() || !status.tip_block_hash.is_empty() {
            bail!(
                "cannot initialize live-cell summary at genesis over existing canonical state: current_summary_block={:?} sync_tip_block={} sync_tip_hash=0x{}",
                current.map(|summary| summary.tip_block_number),
                status.tip_block_number,
                hex::encode(&status.tip_block_hash),
            );
        }
        LiveCellSummaryCounter::default()
    } else {
        let expected_previous = first.number.checked_sub(1).ok_or_else(|| {
            anyhow!(
                "live-cell summary previous block underflow: first_block={}",
                first.number
            )
        })?;
        let current = current.ok_or_else(|| {
            anyhow!(
                "missing current live-cell summary before live batch: first_block={} expected_previous_block={}; purge and re-sync from genesis",
                first.number,
                expected_previous,
            )
        })?;
        current.validate_against_sync_totals(
            status.total_cells_created,
            status.total_cells_consumed,
        )?;
        if current.tip_block_number != expected_previous
            || status.tip_block_number != expected_previous
        {
            bail!(
                "live-cell summary tip does not precede live batch: first_block={} expected_previous_block={} summary_block={} sync_status_block={}",
                first.number,
                expected_previous,
                current.tip_block_number,
                status.tip_block_number,
            );
        }
        if current.tip_block_hash.as_slice() != first.parent_hash.as_slice()
            || status.tip_block_hash.as_slice() != current.tip_block_hash.as_slice()
        {
            bail!(
                "live-cell summary canonical hash mismatch before live batch: first_block={} expected_parent=0x{} summary_hash=0x{} sync_status_hash=0x{}",
                first.number,
                hex::encode(&first.parent_hash),
                hex::encode(current.tip_block_hash),
                hex::encode(&status.tip_block_hash),
            );
        }
        LiveCellSummaryCounter::from_summary(&current)?
    };

    let mut snapshots = Vec::with_capacity(all_parsed_blocks.len());
    let mut tx_offset = 0usize;
    let mut previous_block: Option<&crate::parser::block::ParsedBlock> = None;
    let mut created_delta = 0i64;
    let mut consumed_delta = 0i64;

    for block in all_parsed_blocks {
        if let Some(previous) = previous_block {
            let expected_number = previous.number.checked_add(1).ok_or_else(|| {
                anyhow!(
                    "live-cell summary block sequence overflow after block {}",
                    previous.number
                )
            })?;
            if block.number != expected_number || block.parent_hash != previous.hash {
                bail!(
                    "non-canonical live-cell summary block sequence: previous_block={} previous_hash=0x{} expected_block={} actual_block={} actual_parent=0x{}",
                    previous.number,
                    hex::encode(&previous.hash),
                    expected_number,
                    block.number,
                    hex::encode(&block.parent_hash),
                );
            }
        }
        let tx_count = checked_tx_count(block.transactions_count, block.number)?;
        let tx_end = tx_offset.checked_add(tx_count).ok_or_else(|| {
            anyhow!(
                "live-cell summary tx range overflow: block={} offset={} tx_count={}",
                block.number,
                tx_offset,
                tx_count,
            )
        })?;
        let txs = all_tx_data.get(tx_offset..tx_end).ok_or_else(|| {
            anyhow!(
                "live-cell summary tx range out of bounds: block={} offset={} end={} all_txs={}",
                block.number,
                tx_offset,
                tx_end,
                all_tx_data.len(),
            )
        })?;
        tx_offset = tx_end;

        for tx in txs {
            if tx.block_number != block.number {
                bail!(
                    "live-cell summary tx/block mismatch: expected_block={} tx_block={} tx=0x{} tx_index={}",
                    block.number,
                    tx.block_number,
                    hex::encode(tx.hash),
                    tx.tx_index,
                );
            }
            // Inputs are spent before outputs are born, matching CKB state
            // transition order and correctly cancelling same-batch cells.
            if !tx.is_cellbase {
                for input in &tx.inputs {
                    let output_index = parsed_input_outpoint_index_i16(
                        input.previous_output_index,
                        "live_cell_summary",
                    )?;
                    let key = (input.previous_tx_hash.to_vec(), output_index);
                    let cell = input_cell_info
                        .get(&key)
                        .or_else(|| batch_cell_infos.get(&key))
                        .ok_or_else(|| {
                            anyhow!(
                                "unresolved input while updating live-cell summary: block={} tx=0x{} previous_outpoint=0x{}:{}",
                                block.number,
                                hex::encode(tx.hash),
                                hex::encode(input.previous_tx_hash),
                                output_index,
                            )
                        })?;
                    let context = CellSummaryContext::new(
                        "spend",
                        block.number,
                        &input.previous_tx_hash,
                        i64::from(output_index),
                    );
                    let projection = positioned_cell_summary_projection(cell, context)?;
                    counter = counter.after_spend(projection, context)?;
                    consumed_delta = consumed_delta.checked_add(1).ok_or_else(|| {
                        anyhow!(
                            "live-cell summary consumed delta overflow: block={} tx=0x{}",
                            block.number,
                            hex::encode(tx.hash),
                        )
                    })?;
                }
            }
            for (output_index, cell) in tx.cells.iter().enumerate() {
                let output_index_i64 = i64::try_from(output_index).map_err(|_| {
                    anyhow!(
                        "live-cell summary output index exceeds i64: block={} tx=0x{} output_index={}",
                        block.number,
                        hex::encode(tx.hash),
                        output_index,
                    )
                })?;
                let context =
                    CellSummaryContext::new("birth", block.number, &tx.hash, output_index_i64);
                let projection = parsed_cell_summary_projection(cell, context)?;
                counter = counter.after_birth(projection, context)?;
                created_delta = created_delta.checked_add(1).ok_or_else(|| {
                    anyhow!(
                        "live-cell summary created delta overflow: block={} tx=0x{}",
                        block.number,
                        hex::encode(tx.hash),
                    )
                })?;
            }
        }

        snapshots.push(counter.snapshot(block.number, &block.hash)?);
        previous_block = Some(block);
    }

    if tx_offset != all_tx_data.len() {
        bail!(
            "live-cell summary did not consume all parsed transactions: consumed_txs={} all_txs={}",
            tx_offset,
            all_tx_data.len(),
        );
    }
    let expected_created = status
        .total_cells_created
        .checked_add(created_delta)
        .ok_or_else(|| anyhow!("live-cell summary total created overflow"))?;
    let expected_consumed = status
        .total_cells_consumed
        .checked_add(consumed_delta)
        .ok_or_else(|| anyhow!("live-cell summary total consumed overflow"))?;
    snapshots
        .last()
        .expect("non-empty parsed blocks checked above")
        .validate_against_sync_totals(expected_created, expected_consumed)?;
    Ok(snapshots)
}

struct ActivityInputIndexes<'a> {
    cell_info: &'a HashMap<(Vec<u8>, i16), PositionedCellInfo>,
    batch_cell_info: &'a HashMap<(Vec<u8>, i16), PositionedCellInfo>,
    /// Lock / type script hashes of every input cell, derived once by the
    /// parser's pass 3 (the `cells` payload does not store them); the activity
    /// views borrow them from here.
    script_hashes: &'a InputScriptHashes,
    dao_withdraw_outpoints: &'a HashSet<(Vec<u8>, i16)>,
    dao_compensations: &'a HashMap<(Vec<u8>, i16), i64>,
    dotbit_ids: &'a HashMap<(Vec<u8>, i16), Vec<u8>>,
    /// Consumed `.bit` AccountCells the consume pass found recorded as never
    /// indexed: their data named no account (the DAS root AccountCell, data
    /// too short to name one).
    dotbit_unindexed: &'a HashSet<(Vec<u8>, i16)>,
    bit_cell_identity_ids: &'a HashMap<(Vec<u8>, i16), Vec<u8>>,
    /// The `.cell` name each consumed name cell carried, captured by the
    /// consume path. An input reaches the activity builder without its data.
    dotcell_inputs: &'a HashMap<(Vec<u8>, i16), crate::parser::DotCellNameData>,
    /// The DAS ActionData action of each transaction that carries one.
    das_actions: &'a HashMap<[u8; 32], String>,
}

/// One transaction as the live activity builder sees it: inputs resolved
/// through the batch's indexes, outputs straight from the parsed cells.
fn build_live_activity_tx_view<'a>(
    tx_data: &'a TxData,
    block_number: i64,
    block_hash: &'a [u8],
    timestamp_ms: i64,
    indexes: ActivityInputIndexes<'a>,
) -> Result<crate::db::writer::activities::TxView<'a>> {
    let dotbit_action = indexes.das_actions.get(&tx_data.hash).map(String::as_str);
    let inputs = build_activity_input_views(tx_data, block_number, indexes)?;
    let outputs = tx_data
        .cells
        .iter()
        .map(|cell| crate::db::writer::activities::OutputCellView {
            capacity: cell.capacity,
            lock_code_hash: &cell.lock_code_hash,
            lock_hash_type: cell.lock_hash_type,
            lock_args: &cell.lock_args,
            lock_script_hash: &cell.lock_script_hash,
            type_code_hash: cell.type_code_hash.as_deref(),
            type_hash_type: cell.type_hash_type,
            type_args: cell.type_args.as_deref(),
            type_script_hash: cell.type_script_hash.as_deref(),
            data_hash: &cell.data_hash,
            data_size: cell.data_size,
            data: &cell.data,
        })
        .collect();
    Ok(crate::db::writer::activities::TxView {
        tx_hash: &tx_data.hash,
        block_hash,
        tx_index: tx_data.tx_index,
        block_number,
        timestamp: timestamp_ms,
        is_cellbase: tx_data.is_cellbase,
        dotbit_action,
        inputs,
        outputs,
    })
}

fn build_activity_input_views<'a>(
    tx_data: &'a TxData,
    block_number: i64,
    indexes: ActivityInputIndexes<'a>,
) -> Result<Vec<crate::db::writer::activities::InputCellView<'a>>> {
    if tx_data.is_cellbase {
        return Ok(Vec::new());
    }

    tx_data
        .inputs
        .iter()
        .enumerate()
        .map(|(input_index, input)| {
            let previous_output_index =
                i16::try_from(input.previous_output_index).map_err(|_| {
                    anyhow!(
                        "input previous output index out of i16 range while building activities: block={}, tx_hash=0x{}, tx_index={}, input_index={}, previous_output_index={}",
                        block_number,
                        hex::encode(tx_data.hash),
                        tx_data.tx_index,
                        input_index,
                        input.previous_output_index
                    )
                })?;
            let key = (input.previous_tx_hash.to_vec(), previous_output_index);
            let info = indexes
                .cell_info
                .get(&key)
                .or_else(|| indexes.batch_cell_info.get(&key))
                .ok_or_else(|| {
                    anyhow!(
                        "missing input cell info while building activities: block={}, tx_hash=0x{}, tx_index={}, input_index={}, prev_outpoint=0x{}:{}",
                        block_number,
                        hex::encode(tx_data.hash),
                        tx_data.tx_index,
                        input_index,
                        hex::encode(input.previous_tx_hash),
                        previous_output_index
                    )
                })?;
            let (lock_script_hash, type_script_hash) =
                indexes.script_hashes.get(&key).ok_or_else(|| {
                    anyhow!(
                        "input cell has info but no derived script hashes while building activities: block={}, tx_hash=0x{}, input_index={}, prev_outpoint=0x{}:{}",
                        block_number,
                        hex::encode(tx_data.hash),
                        input_index,
                        hex::encode(input.previous_tx_hash),
                        previous_output_index
                    )
                })?;
            let is_dao_withdraw_request = indexes.dao_withdraw_outpoints.contains(&key);
            let dao_compensation = if is_dao_withdraw_request {
                indexes.dao_compensations.get(&key).copied()
            } else {
                None
            };
            // An input reaches the builder without its data. A consumed `.bit`
            // AccountCell hands over the account id it was indexed under
            // (`CF_DOTBIT_OUTPOINT`, resolved by the consume pass), or nothing
            // when its creation recorded it as never an account. Having neither
            // is a lost index row and stops the batch.
            let consumed_is_account_cell = info
                .type_code_hash
                .as_ref()
                .zip(info.type_hash_type)
                .is_some_and(|(hash, hash_type)| DotbitParser::is_account_cell_type_script(hash.as_slice(), hash_type));
            let data: &[u8] = match (consumed_is_account_cell, indexes.dotbit_ids.get(&key)) {
                (true, Some(account_id)) => account_id.as_slice(),
                (true, None) if indexes.dotbit_unindexed.contains(&key) => &[],
                (true, None) => bail!(
                    "consumed .bit AccountCell has neither an indexed account id nor an unindexed-outpoint marker while building activities: block={}, tx_hash=0x{}, tx_index={}, input_index={}, prev_outpoint=0x{}:{}",
                    block_number,
                    hex::encode(tx_data.hash),
                    tx_data.tx_index,
                    input_index,
                    hex::encode(input.previous_tx_hash),
                    previous_output_index
                ),
                (false, Some(_)) => bail!(
                    "a .bit account id was resolved for a consumed cell that is not a .bit AccountCell: block={}, tx_hash=0x{}, tx_index={}, input_index={}, prev_outpoint=0x{}:{}",
                    block_number,
                    hex::encode(tx_data.hash),
                    tx_data.tx_index,
                    input_index,
                    hex::encode(input.previous_tx_hash),
                    previous_output_index
                ),
                (false, None) => &[],
            };

            Ok(crate::db::writer::activities::InputCellView {
                previous_tx_hash: input.previous_tx_hash.as_slice(),
                previous_output_index: u32::try_from(input.previous_output_index).map_err(
                    |_| {
                        anyhow!(
                            "negative input previous output index while building activities: block={}, tx_hash=0x{}, tx_index={}, input_index={}, previous_output_index={}",
                            block_number,
                            hex::encode(tx_data.hash),
                            tx_data.tx_index,
                            input_index,
                            input.previous_output_index
                        )
                    },
                )?,
                lock_script_hash: lock_script_hash.as_slice(),
                lock_code_hash: &info.lock_code_hash,
                lock_hash_type: info.lock_hash_type,
                lock_args: &info.lock_args,
                capacity: info.capacity,
                occupied_capacity: info.occupied_capacity(),
                type_code_hash: info.type_code_hash.as_ref().map(|hash| hash.as_slice()),
                type_hash_type: info.type_hash_type,
                type_script_hash: type_script_hash.as_ref().map(|hash| hash.as_slice()),
                type_args: info.type_args.as_deref(),
                udt_amount: info.udt_amount,
                bit_cell_identity_id: indexes
                    .bit_cell_identity_ids
                    .get(&key)
                    .map(Vec::as_slice),
                dotcell: indexes.dotcell_inputs.get(&key),
                data_size: info.data_size,
                data,
                is_dao_withdraw_request,
                dao_compensation,
            })
        })
        .collect()
}

/// Every live DAO cell is exactly one lifecycle entry: a deposit (status 0)
/// or a withdraw request (status 1). The cell layer counts live DAO-typed
/// cells in the live-cell summary from created/consumed cells alone; the
/// lifecycle counts them from `dao_deposits`. Before the batch commits, the
/// post-batch lifecycle count (committed status-0/1 rows plus this batch's
/// net change) must equal the post-batch summary's DAO class.
///
/// A lost transition — a completion that never moved its deposit to
/// status 2 (POSTMORTEM DAO-032), a deposit never recorded, a rollback that
/// restored one side only — breaks this equality at the first batch that
/// commits it, instead of surfacing weeks later as wrong `/dao/statistics`.
fn ensure_dao_lifecycle_matches_live_dao_cells(
    store: &CkbadgerStore,
    live_dao: &LiveDaoBatch,
    summary: &LiveCellSummary,
) -> Result<()> {
    let deposits = store.count_dao_deposits_by_status(0)?;
    let requests = store.count_dao_deposits_by_status(1)?;
    let lifecycle = i128::from(deposits) + i128::from(requests) + live_dao.live_dao_cell_delta();
    if lifecycle != i128::from(summary.dao) {
        bail!(
            "DAO lifecycle disagrees with the live DAO cells at block {} (0x{}): status-0/1 entries after this batch={} (committed deposits={}, committed requests={}, batch delta={}), live DAO-typed cells={}; a DAO transition was lost or duplicated — fix the writer, then purge and re-sync from genesis",
            summary.tip_block_number,
            hex::encode(summary.tip_block_hash),
            lifecycle,
            deposits,
            requests,
            live_dao.live_dao_cell_delta(),
            summary.dao,
        );
    }
    Ok(())
}

/// Correct fees for DAO withdrawal-completion (phase-2) txs on the live-sync
/// write path, BEFORE `insert_transactions_batch` serializes `TxIndexEntry`.
///
/// The parser stage cannot compute the real miner fee for these txs because
/// DAO compensation (interest) is unknown at parse time: it writes a fee=0
/// placeholder when outputs exceed raw inputs, or an undercounted fee when
/// extra plain inputs keep raw inputs >= outputs. The correction criterion is
/// therefore "does this tx consume a withdraw-request outpoint" — never the
/// current fee value. For every such tx the fee is unconditionally recomputed
/// as `(raw inputs + compensation) - outputs`, mirroring the bulk path
/// (`bulk_build::resolved_tx_fee`). Phase-1 (withdraw request) txs consume
/// deposit outpoints, not withdraw-request outpoints, so their parser fee
/// stands untouched.
fn correct_dao_withdrawal_fees(
    all_tx_data: &mut [TxData],
    dao_withdraw_outpoints: &HashSet<(Vec<u8>, i16)>,
    dao_compensations: &HashMap<(Vec<u8>, i16), i64>,
) -> Result<()> {
    if dao_withdraw_outpoints.is_empty() {
        return Ok(());
    }
    for tx_data in all_tx_data.iter_mut() {
        if tx_data.is_cellbase {
            continue;
        }
        let mut consumes_withdraw_request = false;
        let mut total_compensation: i64 = 0;
        for input in &tx_data.inputs {
            let key = (
                input.previous_tx_hash.to_vec(),
                parsed_input_outpoint_index_i16(input.previous_output_index, "dao_fee_correct")?,
            );
            if !dao_withdraw_outpoints.contains(&key) {
                continue;
            }
            consumes_withdraw_request = true;
            let comp = dao_compensations.get(&key).ok_or_else(|| {
                anyhow!(
                    "missing pre-computed DAO compensation for consumed withdraw-request outpoint: tx=0x{} block={} outpoint=0x{}:{}",
                    hex::encode(tx_data.hash),
                    tx_data.block_number,
                    hex::encode(input.previous_tx_hash),
                    input.previous_output_index
                )
            })?;
            total_compensation = total_compensation.checked_add(*comp).ok_or_else(|| {
                anyhow!(
                    "DAO compensation overflow in fee correction: tx=0x{} block={}",
                    hex::encode(tx_data.hash),
                    tx_data.block_number
                )
            })?;
        }
        if !consumes_withdraw_request {
            continue;
        }
        let effective_input = tx_data
            .total_input_capacity
            .checked_add(total_compensation)
            .ok_or_else(|| {
                anyhow!(
                    "effective input overflow in DAO fee correction: tx=0x{} block={}",
                    hex::encode(tx_data.hash),
                    tx_data.block_number
                )
            })?;
        let fee = effective_input
            .checked_sub(tx_data.total_output_capacity)
            .ok_or_else(|| {
                anyhow!(
                    "fee subtraction overflow in DAO fee correction: tx=0x{} block={} effective_input={} outputs={}",
                    hex::encode(tx_data.hash),
                    tx_data.block_number,
                    effective_input,
                    tx_data.total_output_capacity
                )
            })?;
        if fee < 0 {
            bail!(
                "negative fee after DAO compensation in fee correction: tx=0x{} block={} raw_inputs={} compensation={} outputs={}",
                hex::encode(tx_data.hash),
                tx_data.block_number,
                tx_data.total_input_capacity,
                total_compensation,
                tx_data.total_output_capacity
            );
        }
        tx_data.fee = fee;
    }
    Ok(())
}

fn should_consume_grouped_mnft_token(
    last_batch_output_tx_index: Option<usize>,
    consume_tx_index: usize,
) -> bool {
    match last_batch_output_tx_index {
        Some(last_output_tx_index) => last_output_tx_index < consume_tx_index,
        None => true,
    }
}

/// A transaction's UDT outputs with their output indexes: an output is a
/// UDT by its type pair alone (`UdtParser::parse_udt_cell`, THE pair rule).
/// The store fallback that read a token row's standard as a hint is gone
/// (resync fix round 2, B: a token row exists only for a UDT pair, so the
/// hint could never change the answer, and a label's standard is no
/// indexer decision's input).
fn parse_udt_outputs(
    tx: &crate::rpc::TransactionView,
) -> Result<Vec<(i16, crate::parser::ParsedUdtCell)>> {
    if tx.outputs.len() != tx.outputs_data.len() {
        bail!(
            "transaction outputs mismatch while parsing UDT outputs: tx_hash={}, outputs={}, outputs_data={}",
            tx.hash,
            tx.outputs.len(),
            tx.outputs_data.len()
        );
    }
    let mut parsed = Vec::new();
    for (output_index, (output, data_hex)) in
        tx.outputs.iter().zip(tx.outputs_data.iter()).enumerate()
    {
        if let Some(cell) = UdtParser::parse_udt_cell(output, data_hex) {
            let output_index_i16 =
                checked_usize_to_i16(output_index, "UDT output index while parsing outputs")
                    .map_err(|e| anyhow!("{}: tx_hash={}", e, tx.hash))?;
            parsed.push((output_index_i16, cell));
        }
    }
    Ok(parsed)
}

type UdtInputInfo = (Vec<u8>, Vec<u8>, i16, Vec<u8>, Vec<u8>, u128, String);

fn cached_to_udt_input_info(cached: &CachedUdtCellInfo) -> UdtInputInfo {
    (
        cached.type_script_hash.clone(),
        cached.type_code_hash.clone(),
        cached.type_hash_type,
        cached.type_args.clone(),
        cached.lock_script_hash.clone(),
        cached.amount,
        cached.standard.clone(),
    )
}

/// The live token writer's refusal of a consumed cell whose amount is lost
/// ([`LostUdtAmountAt`](crate::parser::udt::LostUdtAmountAt)), with the
/// transaction that spends the cell put first in its place. The writer reads
/// the batch's consumed cells by their out points and knows no consumer; the
/// UDT stage does. `consumer_of` answers, for the refused cell's out point,
/// "block=…, tx_hash=0x…, tx_index=…, input_index=…". Any other error passes
/// through as it is.
fn lost_amount_with_its_consumer(
    error: anyhow::Error,
    consumer_of: impl FnOnce(&[u8], i64) -> Option<String>,
) -> anyhow::Error {
    // Every out point the writer is asked for is an input of one of the
    // batch's transactions, so "no consumer" is no state of a correct build;
    // the refusal stands, and says that its consumer was not found.
    const NO_CONSUMER: &str =
        "live UDT stage: the refused cell is an input of no transaction of the batch";
    // The writer's other refusal of a consumed cell, a lost token row
    // (`LostTokenRowAt`), is placed the same way.
    let error = match error.downcast::<crate::db::writer::udt::LostTokenRowAt>() {
        Ok(lost) => {
            // A lost-row refusal that names no cell is the writer's own
            // (a token that moves without its row): placed already, by the
            // token and the transaction that moves it, and handed back as it
            // is. This arm stays although the stage sends only its reader's
            // errors here, which always name their cell: one fact has one
            // type (`LostTokenRowAt`), that type's cell is optional because
            // the writer's own step knows none, and for an error that names
            // no cell this function's contract is to pass it through. It
            // computes nothing a second way, and it is reached by its test
            // (`a_lost_row_refusal_that_names_no_cell_passes_the_consumer_placement_as_it_is`).
            let Some((tx_hash, output_index)) = lost.out_point() else {
                return anyhow::Error::new(lost);
            };
            return match consumer_of(tx_hash, output_index) {
                Some(consumer) => anyhow::Error::new(lost.with_place_before(&consumer)),
                None => anyhow::Error::new(lost).context(NO_CONSUMER),
            };
        }
        Err(other) => other,
    };
    let lost = match error.downcast::<crate::parser::udt::LostUdtAmountAt>() {
        Ok(lost) => lost,
        Err(other) => return other,
    };
    let (tx_hash, output_index) = lost.out_point();
    match consumer_of(tx_hash, output_index) {
        Some(consumer) => anyhow::Error::new(lost.with_place_before(&consumer)),
        None => anyhow::Error::new(lost).context(NO_CONSUMER),
    }
}

/// Resolve input UDT cells from cache first, then DB for misses.
/// Cache hits are safe during bulk sync: cells are consumed sequentially and same-batch outputs
/// are guaranteed valid. Cache is populated from both output parsing and DB results.
fn resolve_input_udt_info_from_live_cells(
    writer: &BatchWriter,
    udt_cache: &DashMap<([u8; 32], i16), CachedUdtCellInfo>,
    all_input_outpoints_udt: &[(Vec<u8>, i16)],
    input_script_hashes: &InputScriptHashes,
) -> Result<HashMap<(Vec<u8>, i16), UdtInputInfo>> {
    if all_input_outpoints_udt.is_empty() {
        return Ok(HashMap::new());
    }

    let unique_outpoints: Vec<(Vec<u8>, i16)> = {
        let mut seen = HashSet::new();
        all_input_outpoints_udt
            .iter()
            .filter_map(|x| {
                if seen.insert(x.clone()) {
                    Some(x.clone())
                } else {
                    None
                }
            })
            .collect()
    };

    if unique_outpoints.is_empty() {
        return Ok(HashMap::new());
    }

    // Check cache first, collect misses for DB lookup
    let mut result = HashMap::with_capacity(unique_outpoints.len());
    let mut cache_misses = Vec::new();

    for (tx_hash, idx) in &unique_outpoints {
        let key = tx_hash_key32(tx_hash, "resolve_input_udt cache lookup")?;
        if let Some(cached) = udt_cache.get(&(key, *idx)) {
            result.insert((tx_hash.clone(), *idx), cached_to_udt_input_info(&cached));
        } else {
            cache_misses.push((tx_hash.clone(), *idx));
        }
    }

    // Only send cache misses to DB
    if !cache_misses.is_empty() {
        let outpoint_refs: Vec<(&[u8], i16)> = cache_misses
            .iter()
            .map(|(h, i)| (h.as_slice(), *i))
            .collect();
        let db_results = writer.get_udt_cells_info_batch(&outpoint_refs, input_script_hashes)?;

        for ((tx_hash, idx), info) in &db_results {
            let key = tx_hash_key32(
                tx_hash,
                "resolve_input_udt_info_from_live_cells cache insert",
            )?;
            udt_cache.insert(
                (key, *idx),
                CachedUdtCellInfo {
                    type_script_hash: info.0.clone(),
                    type_code_hash: info.1.clone(),
                    type_hash_type: info.2,
                    type_args: info.3.clone(),
                    lock_script_hash: info.4.clone(),
                    amount: info.5,
                    standard: info.6.clone(),
                },
            );
        }

        result.extend(db_results);
    }

    if udt_cache.len() > UDT_CELL_CACHE_CAPACITY * 2 {
        udt_cache.clear();
    }

    Ok(result)
}

pub(super) fn classify_unresolved_local_probe(
    writer: &BatchWriter,
    unresolved_outpoints: &[(Vec<u8>, i16)],
    sample_limit: usize,
) -> UnresolvedLocalProbeSummary {
    let mut summary = UnresolvedLocalProbeSummary::default();
    let sampled = unresolved_outpoints.iter().take(sample_limit);
    let store = writer.store();
    let cells_store = writer.append_only_store();

    for (tx_hash, output_index) in sampled {
        summary.sampled += 1;
        let outpoint_label = format!("0x{}:{}", short_tx_hash(tx_hash), output_index);

        let live_exists = match store.get_cell(tx_hash, *output_index, cells_store) {
            Ok(Some(_)) => true,
            Ok(None) => false,
            Err(_) => {
                summary.store_errors += 1;
                summary
                    .sample_details
                    .push(format!("{}=live_read_error", outpoint_label));
                continue;
            }
        };
        if live_exists {
            summary.live_hits += 1;
            summary
                .sample_details
                .push(format!("{}=live_cell_exists", outpoint_label));
            continue;
        }

        let consumed_exists = match store.get_consumed_cell(tx_hash, *output_index, cells_store) {
            Ok(Some(_)) => true,
            Ok(None) => false,
            Err(_) => {
                summary.store_errors += 1;
                summary
                    .sample_details
                    .push(format!("{}=consumed_read_error", outpoint_label));
                continue;
            }
        };
        if consumed_exists {
            summary.consumed_hits += 1;
            summary
                .sample_details
                .push(format!("{}=consumed_cell_exists", outpoint_label));
            continue;
        }

        match store.get_tx_location(tx_hash) {
            Ok(Some((block_num, tx_idx))) => {
                summary.tx_location_hits += 1;
                summary.sample_details.push(format!(
                    "{}=tx_location_exists({}:{})",
                    outpoint_label, block_num, tx_idx
                ));
            }
            Ok(None) => {
                summary.missing_everywhere += 1;
                summary
                    .sample_details
                    .push(format!("{}=tx_location_missing", outpoint_label));
            }
            Err(_) => {
                summary.store_errors += 1;
                summary
                    .sample_details
                    .push(format!("{}=tx_location_read_error", outpoint_label));
            }
        }
    }

    summary
}

pub(super) async fn collect_unresolved_rpc_probe(
    rpc: &CkbRpcClient,
    unresolved_outpoints: &[(Vec<u8>, i16)],
    sample_limit: usize,
) -> UnresolvedRpcProbeSummary {
    let mut summary = UnresolvedRpcProbeSummary::default();
    let mut seen = HashSet::new();
    let mut sampled_hashes: Vec<Vec<u8>> = Vec::new();
    for (tx_hash, _) in unresolved_outpoints {
        if seen.insert(tx_hash.clone()) {
            sampled_hashes.push(tx_hash.clone());
        }
        if sampled_hashes.len() >= sample_limit {
            break;
        }
    }

    for tx_hash in sampled_hashes {
        summary.sampled_tx_hashes += 1;
        let tx_hash_hex = format!("0x{}", hex::encode(&tx_hash));
        let tx_hash_short = short_tx_hash(&tx_hash);
        match rpc.get_transaction(&tx_hash_hex).await {
            Ok(Some(tx_with_status)) => {
                let status = tx_with_status.tx_status.status.to_lowercase();
                let block_number = tx_with_status
                    .tx_status
                    .block_number
                    .unwrap_or_else(|| "none".to_string());
                match status.as_str() {
                    "committed" => summary.committed += 1,
                    "pending" => summary.pending += 1,
                    "proposed" => summary.proposed += 1,
                    "rejected" => summary.rejected += 1,
                    _ => summary.unknown_status += 1,
                }
                summary
                    .sample_details
                    .push(format!("0x{}={}#{}", tx_hash_short, status, block_number));
            }
            Ok(None) => {
                summary.rpc_null += 1;
                summary
                    .sample_details
                    .push(format!("0x{}=rpc_null", tx_hash_short));
            }
            Err(_) => {
                summary.rpc_errors += 1;
                summary
                    .sample_details
                    .push(format!("0x{}=rpc_error", tx_hash_short));
            }
        }
    }

    summary
}

pub(super) fn should_abort_unresolved_retry_on_epoch_change(
    batch_epoch: u64,
    current_epoch: u64,
) -> bool {
    batch_epoch != current_epoch
}

/// How many blocks behind the committed tip keep their `EntityStats` undo
/// entries.
///
/// Must exceed `DEEP_FORK_DEPTH` (36) by a wide margin: a shallow fork is
/// detected only once the indexer catches up, and one commit can span thousands
/// of blocks, so the floor can jump by a whole batch at a time. 1000 blocks is
/// ~2.7 hours of mainnet chain and costs one undo entry per touched
/// (block, entity-stats key).
pub const ENTITY_STATS_UNDO_RETAIN_BLOCKS: i64 = 1_000;

/// Run one bounded hourly-retention step for each per-entity hourly family that
/// has a retention policy, staging deletions and state into `batch`.
///
/// Spore hourly buckets (`SPORE_HOURLY`) have no retention policy today and are
/// deliberately not touched: inventing one would delete data no contract
/// promises to expire. Identity collections (the `.bit` sentinels under
/// `OBJECT_HOURLY`) are excluded for the same reason — only mNFT classes
/// expire, which `stage_hourly_retention_step` decides from each collection's
/// aggregate.
///
/// `docs/STORE_SCHEMA.md` does not document this yet; writing the
/// `sync_meta` → `hourly_retention_state` section, and the note that
/// `SPORE_HOURLY` never expires, is Phase 7 of
/// `docs/superpowers/plans/2026-09-23-sync-correctness-and-performance-fix.md`.
///
/// Bulk build is refused here rather than only at the call site: bulk has no
/// reorg workflow and no undo entries, so it has nothing to protect the
/// deletions against, and a maintenance write inside a bulk batch would break
/// `BULK_SYNC.md`'s "bulk runs no maintenance" rule wherever it were called
/// from.
pub fn stage_hourly_retention(
    writer: &BatchWriter,
    batch: &mut StoreBatch,
    committed_tip: i64,
    now_ms: i64,
) -> Result<()> {
    use ckbadger_store::types::HourlyRetentionFamily;

    if writer.store().is_bulk_sync_mode() {
        return Ok(());
    }
    if BatchWriter::hourly_retention_undo_window_block(committed_tip).is_none() {
        debug!(
            committed_tip,
            "Hourly retention skipped: the chain is still inside the entity-stats undo window, \
             so no block bounds the cutoff"
        );
        return Ok(());
    }

    for family in [HourlyRetentionFamily::Token, HourlyRetentionFamily::Mnft] {
        let existing = writer.store().get_hourly_retention_state(family)?;
        // A round that needs several steps sweeps with the cutoff it started
        // with: each step covers its own key range, so a later step using a
        // later cutoff would make the completed round claim deletions the
        // earlier steps never made.
        let cutoff_hour = match existing.as_ref() {
            Some(state) if state.cursor.is_some() => {
                state.round_in_progress_cutoff_hour.ok_or_else(|| {
                    anyhow!(
                        "{} hourly retention round has a cursor but no pinned cutoff",
                        family.as_str()
                    )
                })?
            }
            _ => {
                let already_executed = existing
                    .as_ref()
                    .map(|state| state.executed_cutoff_hour)
                    .unwrap_or(i64::MIN);
                writer.hourly_retention_cutoff_hour(now_ms, committed_tip, already_executed)?
            }
        };
        let result = writer.stage_hourly_retention_step(batch, family, cutoff_hour, now_ms)?;
        if result.deleted > 0 || result.completed {
            debug!(
                family = family.as_str(),
                cutoff_hour,
                deleted = result.deleted,
                scanned = result.scanned,
                completed = result.completed,
                "Hourly retention step staged"
            );
        }
    }
    Ok(())
}

/// The tip a live batch builds on: the last block already durable in the
/// store, i.e. the block before the batch's first block.
///
/// Retention maintenance must bound itself by this tip, never by the batch's
/// own last block: the batch's headers and undo entries are not committed
/// while it is being staged, so a batch longer than the undo window would read
/// a header that is not there yet (and call it store corruption), and would
/// promise a coverage floor the batch's own undo entries sit below. The
/// store's sync tip must agree; if it does not, the batch boundary is wrong.
pub(super) fn committed_tip_before_batch(store: &CkbadgerStore, first_block: i64) -> Result<i64> {
    let committed_tip = first_block
        .checked_sub(1)
        .ok_or_else(|| anyhow!("live batch first block underflow: first_block={first_block}"))?;
    let (store_tip, store_tip_hash) = store.get_sync_tip()?;
    let consistent = match store_tip_hash {
        // An empty store: only a batch that starts at genesis builds on it.
        None => first_block == 0,
        Some(_) => store_tip == committed_tip,
    };
    if !consistent {
        bail!(
            "live batch does not build on the committed tip: first_block={}, expected committed tip {}, store sync tip {} (hash {})",
            first_block,
            committed_tip,
            store_tip,
            if store_tip_hash.is_some() { "present" } else { "absent" }
        );
    }
    Ok(committed_tip)
}

/// The periodic task's request for one hourly-retention step, held by one
/// batch. Reading it does not consume it: the request is cleared only by
/// `served`, after the batch that staged the step has committed. A batch that
/// fails leaves it armed for the retry.
pub(super) struct HourlyRetentionRequest<'a> {
    flag: &'a AtomicBool,
    armed: bool,
}

impl<'a> HourlyRetentionRequest<'a> {
    pub(super) fn read(flag: &'a AtomicBool, maintenance_allowed: bool) -> Self {
        Self {
            flag,
            armed: maintenance_allowed && flag.load(Ordering::Relaxed),
        }
    }

    pub(super) fn is_armed(&self) -> bool {
        self.armed
    }

    /// The batch that staged the step is durable: the request is served.
    pub(super) fn served(self) {
        if self.armed {
            self.flag.store(false, Ordering::Relaxed);
        }
    }
}

/// Stage the coverage-floor advance and the matching undo deletions (every
/// undo-log row of the blocks that fall behind the new floor, one range
/// delete).
///
/// Returns the blocks whose undo-log rows were staged for deletion, `None`
/// when the floor does not move.
pub fn stage_entity_stats_undo_retention(
    store: &CkbadgerStore,
    batch: &mut StoreBatch,
    committed_tip: i64,
) -> Result<Option<std::ops::RangeInclusive<i64>>> {
    let existing = store.get_entity_stats_undo_contract()?;
    let current_floor = existing
        .as_ref()
        .map(|contract| contract.coverage_floor_block)
        .unwrap_or(-1);
    let target_floor = committed_tip - ENTITY_STATS_UNDO_RETAIN_BLOCKS;

    if existing.is_some() && target_floor <= current_floor {
        // Nothing to prune and nothing to promise that is not already
        // promised. The floor never moves backwards: a shorter chain after a
        // rollback does not resurrect entries this store already deleted.
        return Ok(None);
    }

    let effective_floor = target_floor.max(current_floor);
    store.prune_journal_below(batch, current_floor, effective_floor)?;
    let pruned = (effective_floor > current_floor).then(|| current_floor + 1..=effective_floor);
    batch.put_entity_stats_undo_contract(&ckbadger_store::types::EntityStatsUndoContract {
        version: ckbadger_store::types::ENTITY_STATS_UNDO_CONTRACT_VERSION,
        coverage_floor_block: effective_floor,
        updated_at_block: committed_tip,
    });
    Ok(pruned)
}

pub(super) fn load_optional_index_from_store<T, F>(
    cache: &mut HashMap<Vec<u8>, Option<T>>,
    type_script_hash: &[u8],
    index_name: &str,
    load: F,
) -> Result<Option<T>>
where
    T: Clone,
    F: FnOnce() -> Result<Option<T>>,
{
    if let Some(cached) = cache.get(type_script_hash) {
        return Ok(cached.clone());
    }

    let loaded = load().with_context(|| {
        format!(
            "failed to load {} index: type_script_hash=0x{}",
            index_name,
            hex::encode(type_script_hash)
        )
    })?;
    cache.insert(type_script_hash.to_vec(), loaded.clone());
    Ok(loaded)
}

pub(super) fn load_latest_dao_daily_snapshot(
    store: &CkbadgerStore,
) -> Result<Option<DaoDailySnapshot>> {
    store
        .get_latest_dao_daily_snapshot()
        .context("failed to get latest dao daily snapshot while building cumulative snapshot")
}

/// The batch's completed DAO snapshot dates. Chain time never regresses, so
/// every date before the newest date in this batch is closed.
fn completed_dao_snapshot_boundaries(stats: &BatchStats) -> Result<Vec<DaoSnapshotBoundary>> {
    let mut dates = stats.dao_snapshot_dates.iter().copied().collect::<Vec<_>>();
    dates.sort_unstable();
    dates.pop();

    dates
        .into_iter()
        .map(|date| {
            let end_block = stats
                .dao_block_numbers_by_date
                .get(&date)
                .and_then(|blocks| blocks.iter().max())
                .copied()
                .ok_or_else(|| {
                    anyhow!("missing end block for completed DAO snapshot date {}", date)
                })?;
            Ok(DaoSnapshotBoundary { date, end_block })
        })
        .collect()
}

fn collect_committed_proposal_ids(txs: &[TxData]) -> Vec<String> {
    let mut ids = HashSet::new();
    for tx in txs {
        if tx.is_cellbase {
            continue;
        }
        // CKB proposal id is the first 10 bytes (20 hex chars) of tx hash.
        ids.insert(hex::encode(&tx.hash[..10]));
    }

    let mut collected: Vec<String> = ids.into_iter().collect();
    collected.sort();
    collected
}

pub(super) use super::types::ScriptReferenceUsageChanges;
pub(super) fn parse_blocks_parallel(
    blocks: &[BlockResponseWithCycles],
) -> Result<(
    Vec<crate::parser::block::ParsedBlock>,
    Vec<TxData>,
    Vec<(Vec<u8>, i16)>,
)> {
    let parsed_results_raw: Vec<Result<(usize, crate::parser::block::ParsedBlock, Vec<TxData>)>> =
        blocks
            .par_iter()
            .enumerate()
            .map(|(block_idx, block_response)| -> Result<_> {
                let block = &block_response.block;
                let parsed = BlockParser::parse(block)?;
                let tx_data_for_block_raw: Vec<Result<TxData>> = block
                    .transactions
                    .par_iter()
                    .enumerate()
                    .map(|(tx_index, tx)| -> Result<_> {
                        let parsed_tx = TransactionParser::parse(tx).map_err(|e| {
                            anyhow!(
                                "failed to parse tx metadata for tx {} in block {}: {}",
                                tx.hash,
                                parsed.number,
                                e
                            )
                        })?;
                        let inputs = TransactionParser::parse_inputs(tx).map_err(|e| {
                            anyhow!(
                                "failed to parse tx inputs for tx {} in block {}: {}",
                                tx.hash,
                                parsed.number,
                                e
                            )
                        })?;
                        let cells = CellParser::parse_outputs(tx).map_err(|e| {
                            anyhow!(
                                "failed to parse tx outputs for tx {} in block {}: {}",
                                tx.hash,
                                parsed.number,
                                e
                            )
                        })?;
                        let witnesses: Vec<String> = tx.witnesses.clone();
                        let total_output_capacity: i64 = cells.iter().map(|c| c.capacity).sum();
                        // Compute output-side semantic tags; input-side tags are
                        // OR-ed in later by write_parsed_batch after prefetch.
                        let mut output_semantic_tags: u16 = 0;
                        for cell in &cells {
                            output_semantic_tags |=
                                super::pipeline::classify_bulk_cell_semantic_tag(cell).to_bit();
                        }
                        let cycles = if tx_index == 0 {
                            None
                        } else {
                            parse_tx_cycles(
                                block_response
                                    .cycles
                                    .as_ref()
                                    .and_then(|c| c.get(tx_index - 1)),
                                &tx.hash,
                                parsed.number,
                            )?
                        };
                        let tx_index_i32 = i32::try_from(tx_index).map_err(|_| {
                            anyhow!(
                                "tx index exceeds i32 range in parse_blocks_parallel: tx_hash=0x{}, block={}, tx_index={}",
                                hex::encode(parsed_tx.hash),
                                parsed.number,
                                tx_index
                            )
                        })?;
                        Ok(TxData {
                            hash: parsed_tx.hash,
                            block_number: parsed.number,
                            tx_index: tx_index_i32,
                            inputs_count: i16::try_from(parsed_tx.inputs_count).map_err(|_| {
                                anyhow!(
                                    "tx inputs count exceeds i16 range: tx_hash=0x{}, block={}, inputs_count={}",
                                    hex::encode(parsed_tx.hash),
                                    parsed.number,
                                    parsed_tx.inputs_count
                                )
                            })?,
                            outputs_count: i16::try_from(parsed_tx.outputs_count).map_err(|_| {
                                anyhow!(
                                    "tx outputs count exceeds i16 range: tx_hash=0x{}, block={}, outputs_count={}",
                                    hex::encode(parsed_tx.hash),
                                    parsed.number,
                                    parsed_tx.outputs_count
                                )
                            })?,
                            is_cellbase: parsed_tx.is_cellbase,
                            inputs,
                            cells,
                            witnesses,
                            total_input_capacity: 0,
                            total_output_capacity,
                            fee: 0,
                            tx_size: parsed_tx.tx_size,
                            cycles,
                            timestamp: parsed.timestamp,
                            semantic_tags: output_semantic_tags,
                        })
                    })
                    .collect();
                let mut tx_data_for_block = Vec::with_capacity(tx_data_for_block_raw.len());
                for tx_data in tx_data_for_block_raw {
                    tx_data_for_block.push(tx_data?);
                }
                tx_data_for_block.sort_by_key(|td| td.tx_index);
                Ok((block_idx, parsed, tx_data_for_block))
            })
            .collect();
    let mut parsed_results: Vec<(usize, crate::parser::block::ParsedBlock, Vec<TxData>)> =
        Vec::with_capacity(parsed_results_raw.len());
    for parsed in parsed_results_raw {
        parsed_results.push(parsed?);
    }
    parsed_results.sort_by_key(|(idx, _, _)| *idx);

    let mut all_parsed_blocks = Vec::with_capacity(parsed_results.len());
    let mut all_tx_data = Vec::new();
    let mut all_input_outpoints = Vec::new();
    for (_, parsed, tx_data_list) in parsed_results {
        for tx_data in &tx_data_list {
            if !tx_data.is_cellbase {
                for input in &tx_data.inputs {
                    let previous_output_index =
                        i16::try_from(input.previous_output_index).map_err(|_| {
                            anyhow!(
                                "input previous_output_index exceeds i16 range while collecting outpoints: tx_hash=0x{}, block={}, previous_output_index={}",
                                hex::encode(tx_data.hash),
                                tx_data.block_number,
                                input.previous_output_index
                            )
                        })?;
                    all_input_outpoints
                        .push((input.previous_tx_hash.to_vec(), previous_output_index));
                }
            }
        }
        all_tx_data.extend(tx_data_list);
        all_parsed_blocks.push(parsed);
    }
    Ok((all_parsed_blocks, all_tx_data, all_input_outpoints))
}

impl Indexer {
    pub(crate) async fn maybe_invalidate_chart_caches(&self, current_block: u64) {
        if !self.cache_invalidator.is_enabled() {
            return;
        }
        let blocks_remaining = self.progress.blocks_remaining();
        if !should_invalidate_chart_caches_for_lag(blocks_remaining) {
            return;
        }
        let mut last_invalidation = self.last_cache_invalidation.lock().await;
        if current_block >= *last_invalidation + CACHE_INVALIDATION_INTERVAL {
            self.cache_invalidator.invalidate_chart_caches().await;
            *last_invalidation = current_block;
        }
    }

    // === check_bulk_sync_completion, task submission ===

    pub(crate) async fn check_bulk_sync_completion(&self) {
        let currently_bulk = self.is_bulk_sync_active();

        if take_bulk_sync_completion_transition(&self.was_bulk_sync_active, currently_bulk) {
            let stats = self.writer.store().memory_stats();
            let current = self.progress.current();
            let chain_tip = self.progress.target();
            let sst_gb = stats
                .sst_files_size
                .map(|value| value as f64 / (1024.0 * 1024.0 * 1024.0));

            // `current` is the last block actually written; it is what the
            // entity-stats coverage floor must record.
            let handoff_tip = i64::try_from(current).unwrap_or(i64::MAX);
            if let Err(e) = persist_bulk_sync_completion_status(
                self.writer.store().as_ref(),
                chain_tip,
                handoff_tip,
            ) {
                warn!(
                    error = %e,
                    chain_tip,
                    "Failed to persist bulk sync completion marker in sync status"
                );
            }

            let elapsed = match self.writer.store().get_sync_status() {
                Ok(status) => status.bulk_sync_total_seconds(),
                Err(error) => {
                    warn!(error = %error, "Cannot read bulk sync completion duration");
                    None
                }
            };
            let avg_bps = Self::bulk_completion_blocks_per_second(current, elapsed);
            info!(
                blocks_synced = current,
                elapsed_secs = ?elapsed,
                avg_bps = ?avg_bps,
                sst_size_gb = ?sst_gb,
                "Bulk sync completed"
            );
            self.finalize_bulk_sync_perf_completed();

            self.cache_invalidator.invalidate_chart_caches().await;

            // Compaction mode transition is now handled by ensure_compaction_mode()
            // which runs after every batch and includes a drain guard.
        }
    }

    fn bulk_completion_blocks_per_second(current: u64, elapsed: Option<i64>) -> Option<f64> {
        elapsed
            .filter(|&seconds| seconds > 0)
            .map(|seconds| current as f64 / seconds as f64)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn write_parsed_batch(
        &self,
        blocks: &[BlockResponseWithCycles],
        all_parsed_blocks: &[crate::parser::block::ParsedBlock],
        mut all_tx_data: Vec<TxData>,
        input_cell_info: HashMap<(Vec<u8>, i16), PositionedCellInfo>,
        batch_cell_infos: HashMap<(Vec<u8>, i16), PositionedCellInfo>,
        input_script_hashes: InputScriptHashes,
        address_balance_changes: super::types::AddressBalanceChanges,
        script_reference_usage_changes: ScriptReferenceUsageChanges,
        script_daily_changes: EntityDailyChanges<UndatedScriptKey>,
        token_daily_changes: TokenDailyChanges<UndatedEntityKey>,
        spore_type_index_changes: super::types::BlockIndexChanges<SporeTypeIndex>,
        spore_daily_changes: EntityDailyChanges<UndatedEntityKey>,
        cluster_daily_changes: EntityDailyChanges<UndatedEntityKey>,
        object_type_index_changes: super::types::BlockIndexChanges<MnftTypeIndex>,
        object_daily_changes: EntityDailyChanges<UndatedEntityKey>,
        chain_tip: u64,
    ) -> Result<BatchWriteMetrics> {
        if all_parsed_blocks.is_empty() {
            return Ok(BatchWriteMetrics::default());
        }

        // Safe: early return on empty guarantees .first()/.last() are Some.
        let first_block = all_parsed_blocks.first().unwrap().number;
        let last_block = all_parsed_blocks.last().unwrap().number;
        let mut previous_chain_time = if first_block > 0 {
            Some(self.writer
                .store()
                .get_block_header(first_block - 1)?
                .ok_or_else(|| anyhow!("missing parent header for live batch: first_block={first_block}, parent={}", first_block - 1))?
                .chain_time_ms)
        } else {
            None
        };
        let parent_chain_time_ms = previous_chain_time;
        let mut chain_times_ms = Vec::with_capacity(all_parsed_blocks.len());
        let mut chain_time_by_block = HashMap::with_capacity(all_parsed_blocks.len());
        for parsed in all_parsed_blocks {
            let raw_time = parsed.timestamp.timestamp_millis();
            if raw_time < 0 {
                anyhow::bail!(
                    "negative header timestamp: block={} timestamp_ms={raw_time}",
                    parsed.number
                );
            }
            let chain_time = previous_chain_time.map_or(raw_time, |prior| prior.max(raw_time));
            chain_times_ms.push(chain_time);
            if chain_time_by_block
                .insert(parsed.number, chain_time)
                .is_some()
            {
                anyhow::bail!(
                    "duplicate block number in live batch: block={}",
                    parsed.number
                );
            }
            previous_chain_time = Some(chain_time);
        }
        let end_block = u64::try_from(last_block).map_err(|_| {
            anyhow!(
                "negative last_block in write_parsed_batch: last_block={}",
                last_block
            )
        })?;
        let bulk_sync_mode = is_effective_bulk_sync_batch(
            chain_tip,
            end_block,
            self.config.bulk_sync_threshold,
            self.bulk_sync_allowed.load(Ordering::SeqCst),
        );
        ensure_pipeline_bulk_path_disabled(bulk_sync_mode, first_block, last_block, chain_tip)?;

        let mut all_input_outpoints: Vec<(Vec<u8>, i16)> = Vec::new();
        for tx in all_tx_data.iter().filter(|tx| !tx.is_cellbase) {
            for input in &tx.inputs {
                all_input_outpoints.push((
                    input.previous_tx_hash.to_vec(),
                    parsed_input_outpoint_index_i16(input.previous_output_index, "sync_indexer")?,
                ));
            }
        }
        let unresolved_outpoints = collect_missing_input_outpoints(
            &all_input_outpoints,
            &input_cell_info,
            &batch_cell_infos,
        );
        if !unresolved_outpoints.is_empty() {
            return Err(anyhow::anyhow!(
                "pipeline batch {}-{} has {} unresolved input cells (sample: {})",
                first_block,
                last_block,
                unresolved_outpoints.len(),
                format_outpoint_sample(&unresolved_outpoints, 5)
            ));
        }

        let live_cell_summary_snapshots = prepare_live_cell_summary_snapshots(
            self.writer.store(),
            all_parsed_blocks,
            &all_tx_data,
            &input_cell_info,
            &batch_cell_infos,
        )
        .with_context(|| {
            format!(
                "failed to prepare live-cell summary snapshots for blocks {}-{}",
                first_block, last_block
            )
        })?;

        let t_precompute = Instant::now();

        // Build reference vectors from pre-computed data (Passes 1-3 done in parser)
        // OR-in input-side semantic tags now that input cells are resolved.
        for tx_data in all_tx_data.iter_mut() {
            if tx_data.is_cellbase {
                continue;
            }
            for input in &tx_data.inputs {
                let key = (
                    input.previous_tx_hash.to_vec(),
                    parsed_input_outpoint_index_i16(
                        input.previous_output_index,
                        "semantic_tags_input",
                    )?,
                );
                if let Some(info) = input_cell_info
                    .get(&key)
                    .or_else(|| batch_cell_infos.get(&key))
                {
                    tx_data.semantic_tags |=
                        super::pipeline::classify_live_cell_semantic_tag(&info.cell).to_bit();
                }
            }
        }

        // DAO lifecycle resolution + phase-2 fee correction.
        //
        // This MUST run before `insert_transactions_batch` below stages
        // `TxIndexEntry`: the parser writes a placeholder fee for txs that
        // consume a withdraw-request outpoint (DAO compensation is unknown at
        // parse time), and this is the single point on the live path where
        // the real fee is computed (mirroring bulk_build::resolved_tx_fee).
        //
        // Every DAO transition of the batch is resolved here ONCE, in chain
        // order, against committed state shadowed by the batch's own earlier
        // transitions. A batch spans many blocks, so a withdraw request and
        // the completion spending it can both be inside it (they only can
        // never share a block). The fee correction, the activity views, the
        // daily DAO deltas and the staged lifecycle rows all read this one
        // resolution (POSTMORTEM DAO-032).
        let batch_dao_ars: HashMap<i64, i64> = all_parsed_blocks
            .iter()
            .map(|parsed| {
                Ok((
                    parsed.number,
                    extract_ar_i64_from_dao(&parsed.dao, parsed.number)?,
                ))
            })
            .collect::<Result<_>>()?;
        // A resolution failure is a deterministic property of the chain and
        // the committed lifecycle: retrying the batch cannot change it.
        let live_dao = LiveDaoBatch::resolve(
            self.writer.store(),
            &all_tx_data,
            &batch_dao_ars,
            &chain_time_by_block,
            |key| {
                input_cell_info
                    .get(key)
                    .or_else(|| batch_cell_infos.get(key))
            },
        )
        .map_err(|source| {
            PreCommitInvariantError::new(
                "DAO lifecycle",
                source.context(format!("live batch {}-{}", first_block, last_block)),
            )
        })?;
        // DAO withdraw-request outpoints and their claimed compensation, for
        // fee correction and activity classification (no per-input DB reads).
        let dao_withdraw_outpoints = live_dao.withdraw_request_outpoints();
        let dao_compensations = live_dao.compensations().clone();
        correct_dao_withdrawal_fees(
            &mut all_tx_data,
            &dao_withdraw_outpoints,
            &dao_compensations,
        )?;

        let mut all_cells: Vec<(
            &[u8],
            i16,
            &crate::parser::cell::ParsedCell,
            crate::db::CreatedAt,
        )> = Vec::new();
        // (previous tx hash, output index, created at block, consuming tx hash,
        // consuming block, consuming tx index)
        let mut all_consumptions: Vec<(&[u8], i16, i64, &[u8], i64, i32)> = Vec::new();
        let txs_for_batch: Vec<&TxData> = all_tx_data.iter().collect();

        for tx_data in &all_tx_data {
            for (output_index, cell) in tx_data.cells.iter().enumerate() {
                let output_index_i16 =
                    checked_usize_to_i16(output_index, "pipeline sync output index for all_cells")
                        .map_err(|e| {
                            anyhow!(
                                "{}: tx_hash=0x{}, block={}",
                                e,
                                hex::encode(tx_data.hash),
                                tx_data.block_number
                            )
                        })?;
                all_cells.push((
                    tx_data.hash.as_slice(),
                    output_index_i16,
                    cell,
                    crate::db::CreatedAt {
                        block_number: tx_data.block_number,
                        tx_index: tx_data.tx_index,
                        timestamp_ms: tx_data.timestamp.timestamp_millis(),
                    },
                ));
            }

            if !tx_data.is_cellbase {
                for input in &tx_data.inputs {
                    let key = (
                        input.previous_tx_hash.to_vec(),
                        parsed_input_outpoint_index_i16(
                            input.previous_output_index,
                            "sync_indexer",
                        )?,
                    );
                    let info = input_cell_info
                        .get(&key)
                        .or_else(|| batch_cell_infos.get(&key));
                    let info = info.ok_or_else(|| {
                        anyhow::anyhow!(
                            "missing input cell info for consumption: tx=0x{}, input_prev_tx=0x{}, output_index={}, block={}",
                            hex::encode(tx_data.hash),
                            hex::encode(input.previous_tx_hash),
                            input.previous_output_index,
                            tx_data.block_number
                        )
                    })?;
                    all_consumptions.push((
                        input.previous_tx_hash.as_slice(),
                        parsed_input_outpoint_index_i16(
                            input.previous_output_index,
                            "sync_indexer",
                        )?,
                        info.created_at_block,
                        tx_data.hash.as_slice(),
                        tx_data.block_number,
                        tx_data.tx_index,
                    ));
                }
            }
        }

        // Collect unique code_hashes for batch-level detector pre-filtering.
        // This allows entire detectors to be skipped when none of their
        // protocol scripts appear anywhere in the batch.
        let mut batch_lock_code_hashes: HashSet<[u8; 32]> = HashSet::new();
        let mut batch_type_code_hashes: HashSet<[u8; 32]> = HashSet::new();

        // Collect from output cells
        for tx_data in &all_tx_data {
            for cell in &tx_data.cells {
                if cell.lock_code_hash.len() == 32 {
                    let mut h = [0u8; 32];
                    h.copy_from_slice(&cell.lock_code_hash);
                    batch_lock_code_hashes.insert(h);
                }
                if let Some(ref tc) = cell.type_code_hash {
                    if tc.len() == 32 {
                        let mut h = [0u8; 32];
                        h.copy_from_slice(tc);
                        batch_type_code_hashes.insert(h);
                    }
                }
            }
        }

        // Collect from resolved input cells (DB-fetched and same-batch)
        for info in input_cell_info.values().chain(batch_cell_infos.values()) {
            if info.lock_code_hash.len() == 32 {
                let mut h = [0u8; 32];
                h.copy_from_slice(&info.lock_code_hash);
                batch_lock_code_hashes.insert(h);
            }
            if let Some(ref tc) = info.type_code_hash {
                if tc.len() == 32 {
                    let mut h = [0u8; 32];
                    h.copy_from_slice(tc);
                    batch_type_code_hashes.insert(h);
                }
            }
        }

        let block_refs: Vec<&crate::parser::block::ParsedBlock> =
            all_parsed_blocks.iter().collect();
        // Pass 4: Proposals (iterates all_parsed_blocks, spawns background cache task)
        let mut batch_proposals: Vec<(Vec<u8>, i64, i16)> = Vec::new();
        let is_bulk = self.is_bulk_sync_active();
        let mut last_proposal_block: i64 = 0;
        for parsed_block in all_parsed_blocks {
            if !parsed_block.proposals.is_empty() {
                for (proposal_index, proposal_id) in parsed_block.proposals.iter().enumerate() {
                    if !is_bulk {
                        let proposal_index_i16 = checked_usize_to_i16(
                            proposal_index,
                            "pipeline proposal index while populating proposal cache batch",
                        )
                        .map_err(|e| {
                            anyhow!(
                                "{}: block_number={}, proposal_count={}",
                                e,
                                parsed_block.number,
                                parsed_block.proposals.len()
                            )
                        })?;
                        batch_proposals.push((
                            proposal_id.clone(),
                            parsed_block.number,
                            proposal_index_i16,
                        ));
                    }
                }
                if !is_bulk {
                    last_proposal_block = parsed_block.number;
                }
            }
        }
        let precompute_ms = t_precompute.elapsed().as_secs_f64() * 1000.0;

        let mut batch_new_addresses = 0i64;

        let t_write = Instant::now();
        self.perf.mark_writer_phase();
        // Commit-window split (P3.2). Assigned exactly once, in the finalize
        // block below; declared without a value so a missing assignment is a
        // compile error rather than a silent zero.
        let commit_prepare_ms: f64;
        let script_rollup_ms: f64;
        let append_only_commit_synced_ms: f64;
        let domain_commit_ms: f64;
        let commit_phase_total_ms: f64;
        let tracker_state_bytes: usize;
        let mut batch_stats;
        // ONE block overlay for the batch: every write to a `Journal`-class
        // domain CF, from any of the batch's sub-batches, goes through it, is
        // journaled per block (`UndoSeqScope::Journal`) and staged once, just
        // before the commit (store refactor lane B).
        let block_overlay = SharedBlockOverlay::new(self.writer.store())?;
        let mut data_batch = StoreBatch::journaled(self.writer.store(), &block_overlay, 0);
        // Live sync: serial writes in a single batch.
        if !txs_for_batch.is_empty() {
            self.writer
                .insert_transactions_batch(&txs_for_batch, &mut data_batch)?;
        }
        // Cell payloads go into the append-only store. Build the batch now
        // but defer its commit until just before the domain batch commit so
        // that a crash between the two commits is as narrow as possible.
        let mut cells_batch = StoreBatch::new(&self.append_only_store);
        if !all_cells.is_empty() {
            self.writer.insert_cells_batch(
                &all_cells,
                &batch_cell_infos,
                &mut data_batch,
                &mut cells_batch,
                false,
            )?;
        }
        if !all_consumptions.is_empty() {
            self.writer.consume_cells_batch_preloaded(
                &all_consumptions,
                &input_cell_info,
                &batch_cell_infos,
                &input_script_hashes,
                &mut data_batch,
                false,
            )?;
        }

        // Parallel DB reads for address balances and script reference usage
        let lock_hash_keys: Vec<&Vec<u8>> = address_balance_changes.keys();
        let reference_keys: Vec<(Vec<u8>, u8)> = if !script_reference_usage_changes.is_empty() {
            let mut seen = std::collections::HashSet::new();
            script_reference_usage_changes
                .keys()
                .into_iter()
                .filter_map(|(reference_hash, hash_type, _is_type)| {
                    let key = (reference_hash.clone(), *hash_type);
                    seen.insert(key.clone()).then_some(key)
                })
                .collect()
        } else {
            vec![]
        };
        let need_balances = !lock_hash_keys.is_empty();
        let need_script_references = !reference_keys.is_empty();
        let mut updated_script_references: Vec<(i64, HashMap<(Vec<u8>, u8), ScriptReferenceInfo>)> =
            Vec::new();
        let mut domain_analytics_batch =
            StoreBatch::journaled(self.writer.store(), &block_overlay, 1);
        let mut append_history_batch =
            StoreBatch::journaled(self.writer.store(), &block_overlay, 2);

        if need_balances || need_script_references {
            let writer = &self.writer;
            let (existing_balances, existing_script_references) = std::thread::scope(|s| {
                let bal = if need_balances {
                    Some(s.spawn(|| writer.read_address_balances(&lock_hash_keys)))
                } else {
                    None
                };
                let refs = if need_script_references {
                    Some(s.spawn(|| writer.read_script_reference_info(&reference_keys)))
                } else {
                    None
                };
                (
                    bal.map(|h| h.join().unwrap()),
                    refs.map(|h| h.join().unwrap()),
                )
            });
            if let Some(existing) = existing_balances {
                let existing = existing?;
                batch_new_addresses = count_new_addresses(&address_balance_changes, &existing)?;
                self.writer.apply_address_balance_changes(
                    existing,
                    &address_balance_changes,
                    &mut data_batch,
                )?;
            }
            if let Some(existing) = existing_script_references {
                updated_script_references = self.writer.apply_script_reference_usage_changes(
                    existing?,
                    &script_reference_usage_changes,
                    &mut domain_analytics_batch,
                )?;
            }
        }
        // ONE overlay for the batch. Every entity daily/hourly mutation goes
        // through it, so each key is read once, carries one undo pre-image per
        // block that moves it, and is written exactly once in `stage_final`.
        let entity_stats = SharedEntityStatsOverlay::sharing(&block_overlay);
        let chain_day_key = |block: i64| -> Result<u32> {
            let chain_time = *chain_time_by_block.get(&block).ok_or_else(|| {
                anyhow!("entity daily delta references block outside live batch: block={block}")
            })?;
            ckbadger_common::stats_bucket::stats_date_key(chain_time)?
                .parse::<u32>()
                .map_err(|e| anyhow!("invalid canonical stats day for block={block}: {e}"))
        };
        let script_daily_changes =
            script_daily_changes.remap_keys(|block, (code, hash_type, is_type)| {
                Ok((code, hash_type, is_type, chain_day_key(block)?))
            })?;
        // Folded with the batch's mint / burn transfer records in Group B and
        // applied after it (below), so a token day's supply facts are the
        // records the writer persists.
        let mut token_daily_changes =
            token_daily_changes.remap_keys(|block, id| Ok((id, chain_day_key(block)?)))?;
        let spore_daily_changes =
            spore_daily_changes.remap_keys(|block, id| Ok((id, chain_day_key(block)?)))?;
        let cluster_daily_changes =
            cluster_daily_changes.remap_keys(|block, id| Ok((id, chain_day_key(block)?)))?;
        let object_daily_changes =
            object_daily_changes.remap_keys(|block, id| Ok((id, chain_day_key(block)?)))?;
        entity_stats.with(|overlay| {
            self.writer
                .update_script_daily_deltas_batch(&script_daily_changes, overlay)
        })?;
        for (block, changes) in &spore_type_index_changes {
            self.writer
                .update_spore_type_index_batch(changes, &mut data_batch.at(*block))?;
        }
        entity_stats.with(|overlay| {
            self.writer
                .update_spore_daily_deltas_batch(&spore_daily_changes, overlay)
        })?;
        // Each object type-index row at the block whose output carried it.
        for (block, changes) in &object_type_index_changes {
            self.writer
                .update_object_type_index_batch(changes, &mut data_batch.at(*block))?;
        }
        entity_stats.with(|overlay| -> Result<()> {
            self.writer
                .update_object_daily_deltas_batch(&object_daily_changes, overlay)?;
            self.writer
                .update_cluster_daily_deltas_batch(&cluster_daily_changes, overlay)
        })?;

        // Group A: DAO lifecycle — stage exactly what `live_dao` resolved,
        // each transition in its own block's scope.
        live_dao.stage(&mut data_batch)?;
        // Post-batch DAO lifecycle view of everything this batch stages, used to
        // materialize completed-day snapshots exactly before the atomic commit.
        let staged_dao_entries = live_dao.staged_entries();
        let staged_dao_completions = live_dao.staged_completions()?;

        // Group B: UDT processing
        {
            struct UdtTxContext {
                tx_hash: Vec<u8>,
                block_number: i64,
                output_udts: Vec<crate::parser::ParsedUdtCell>,
                input_outpoints: Vec<(Vec<u8>, i16)>,
            }
            let mut udt_tx_contexts: Vec<UdtTxContext> = Vec::new();
            let mut all_input_outpoints_udt: Vec<(Vec<u8>, i16)> = Vec::new();
            let mut batch_udt_cells: HashMap<(Vec<u8>, i16), crate::parser::ParsedUdtCell> =
                HashMap::new();
            struct TxInfoForUdt {
                tx_hash: Vec<u8>,
                block_number: i64,
                /// The transaction's index in its block.
                tx_index: usize,
                output_udts: Vec<crate::parser::ParsedUdtCell>,
                input_outpoints: Vec<(Vec<u8>, i16)>,
            }
            let mut all_tx_infos_for_udt: Vec<TxInfoForUdt> = Vec::new();

            let mut block_tx_idx = 0usize;
            for (block_idx, block_response) in blocks.iter().enumerate() {
                // Staging a 5,000-block batch takes minutes; the watchdog must
                // see the writer moving through it, not just at the phase
                // boundaries around it.
                self.perf.mark_writer_phase();
                let parsed = &all_parsed_blocks[block_idx];
                let tx_count_for_block =
                    checked_tx_count(parsed.transactions_count, parsed.number)?;
                let tx_slice = &all_tx_data[block_tx_idx..block_tx_idx + tx_count_for_block];
                block_tx_idx += tx_count_for_block;
                for (tx_idx, tx_data) in tx_slice.iter().enumerate() {
                    // A cellbase creates no token cell, so this stage reads
                    // none (the bulk token owner reads every transaction: the
                    // one line on which the two paths differ, and no chain a
                    // node serves shows it). The rule this leans on is the
                    // node's: ckb v0.119.0, `verification/src/block_verifier.rs`,
                    // `CellbaseVerifier::verify`: after genesis a cellbase has
                    // at most one output, no output of it may have a type
                    // script (`CellbaseError::InvalidTypeScript`) and its
                    // output data must be empty (`InvalidOutputData`).
                    // Genesis is exempt from the verifier, and a chain spec
                    // builds its cells with a lock alone or a TYPE_ID type
                    // script (`ckb-chain-spec`, `build_cellbase_transaction`),
                    // never under a UDT pair. No fixture a node could serve
                    // holds the shape, so no parity test can pin it: the
                    // assumption is written here, where it is used.
                    if tx_data.is_cellbase {
                        continue;
                    }
                    let tx = &block_response.block.transactions[tx_idx];
                    let mut output_udts: Vec<crate::parser::ParsedUdtCell> = Vec::new();
                    for (output_index, udt_cell) in parse_udt_outputs(tx)? {
                        batch_udt_cells
                            .insert((tx_data.hash.to_vec(), output_index), udt_cell.clone());
                        self.udt_cell_cache.insert(
                            (tx_data.hash, output_index),
                            CachedUdtCellInfo {
                                type_script_hash: udt_cell.type_script_hash.clone(),
                                type_code_hash: udt_cell.type_code_hash.clone(),
                                type_hash_type: udt_cell.type_hash_type,
                                type_args: udt_cell.type_args.clone(),
                                lock_script_hash: udt_cell.lock_script_hash.clone(),
                                amount: udt_cell.amount,
                                standard: udt_cell.standard.as_str().to_string(),
                            },
                        );
                        output_udts.push(udt_cell);
                    }
                    let input_outpoints: Vec<(Vec<u8>, i16)> = tx_data
                        .inputs
                        .iter()
                        .map(|i| {
                            let previous_output_index =
                                i16::try_from(i.previous_output_index).map_err(|_| {
                                    anyhow!(
                                        "UDT input previous_output_index exceeds i16 range: tx_hash=0x{}, block={}, previous_output_index={}",
                                        hex::encode(tx_data.hash),
                                        parsed.number,
                                        i.previous_output_index
                                    )
                                })?;
                            Ok((i.previous_tx_hash.to_vec(), previous_output_index))
                        })
                        .collect::<Result<_>>()?;
                    all_input_outpoints_udt.extend(input_outpoints.iter().cloned());
                    all_tx_infos_for_udt.push(TxInfoForUdt {
                        tx_hash: tx_data.hash.to_vec(),
                        block_number: parsed.number,
                        tx_index: tx_idx,
                        output_udts,
                        input_outpoints,
                    });
                }
            }

            let mut input_udt_info: HashMap<
                (Vec<u8>, i16),
                (Vec<u8>, Vec<u8>, i16, Vec<u8>, Vec<u8>, u128, String),
            > = HashMap::new();
            if !all_input_outpoints_udt.is_empty() {
                // A consumed token cell whose stored amount is lost: the
                // writer's refusal gains the transaction that spends the
                // cell, and on this path is the rebuild-required stop
                // (`lost_stored_udt_amount`).
                input_udt_info = resolve_input_udt_info_from_live_cells(
                    &self.writer,
                    &self.udt_cell_cache,
                    &all_input_outpoints_udt,
                    &input_script_hashes,
                )
                .map_err(|error| {
                    crate::db::writer::lost_stored_udt_amount(lost_amount_with_its_consumer(
                        error,
                        |lost_tx_hash, lost_index| {
                            all_tx_infos_for_udt.iter().find_map(|tx| {
                                let input_index =
                                    tx.input_outpoints.iter().position(|(tx_hash, index)| {
                                        tx_hash.as_slice() == lost_tx_hash
                                            && i64::from(*index) == lost_index
                                    })?;
                                Some(format!(
                                    "block={}, tx_hash=0x{}, tx_index={}, input_index={input_index}",
                                    tx.block_number,
                                    hex::encode(&tx.tx_hash),
                                    tx.tx_index
                                ))
                            })
                        },
                    ))
                })?;
            }

            for tx_info in all_tx_infos_for_udt {
                let has_udt_outputs = !tx_info.output_udts.is_empty();
                let has_udt_inputs = tx_info.input_outpoints.iter().any(|(tx_hash, idx)| {
                    input_udt_info.contains_key(&(tx_hash.clone(), *idx))
                        || batch_udt_cells.contains_key(&(tx_hash.clone(), *idx))
                });
                if has_udt_outputs || has_udt_inputs {
                    udt_tx_contexts.push(UdtTxContext {
                        tx_hash: tx_info.tx_hash,
                        block_number: tx_info.block_number,
                        output_udts: tx_info.output_udts,
                        input_outpoints: tx_info.input_outpoints,
                    });
                }
            }

            // A max-supply claim (an Omnilock supply-info cell, a Unique
            // Cell an xUDT extension binds, an xUDT extension's own cap) is a
            // chain fact of the block that makes it, whether or not the batch
            // moves a UDT: read in every batch, as bulk build reads it in
            // every transaction. (It was read inside the UDT stage only, so a
            // claim in a batch with no UDT movement was dropped.)
            let max_supply_observations = collect_token_max_supply_observations(&all_tx_data);
            // A binding of a token's on-chain metadata is a chain fact of the
            // block that makes it too, and it needs neither a token cell
            // that carries an amount nor a claim: a Unique Cell beside a
            // cell of the token too short for an amount binds. Every binding
            // needs an output under the Unique Cell's pair, so that is the
            // third opener of this stage (`creates_a_unique_cell`: it cannot
            // miss a binding). (The stage was entered for the first two
            // only, so a binding in a batch with neither was not looked for
            // and never reached the token's stored row.)
            let creates_a_unique_cell = creates_a_unique_cell(&all_tx_data);
            if !udt_tx_contexts.is_empty()
                || !max_supply_observations.is_empty()
                || creates_a_unique_cell
            {
                // Types carried by inputs created before this batch, projected
                // from the prefetched input view this write already resolved —
                // no second resolution path. Every input of every non-cellbase
                // tx is either in `input_cell_info` or in this batch's own
                // outputs, or else `resolve_consumed_stats` aborts the whole
                // write before any commit, so the union the co-occurrence rule
                // sees is exactly the bulk reducer's resolved-input set. Using
                // `input_udt_info` here would be narrower than bulk: it drops
                // owner-mode (amount-less) and not-yet-registered typed inputs,
                // which must still veto a "mint" classification.
                // The payload stores no type script hashes: each typed input's
                // was derived once by pass 3.
                let persisted_input_types: OutpointTypeHashes<'_> = input_cell_info
                    .keys()
                    .map(|key| {
                        let (_, type_script_hash) =
                            input_script_hashes.get(key).ok_or_else(|| {
                                anyhow!(
                                "persisted input has no derived script hashes: outpoint=0x{}:{}",
                                hex::encode(&key.0),
                                key.1
                            )
                            })?;
                        Ok(type_script_hash.as_ref().map(|type_script_hash| {
                            (
                                (key.0.as_slice(), i32::from(key.1)),
                                type_script_hash.as_slice(),
                            )
                        }))
                    })
                    .filter_map(Result::transpose)
                    .collect::<Result<_>>()?;
                let onchain_token_info =
                    collect_token_onchain_info(&all_tx_data, &persisted_input_types);
                let mut all_transfers: Vec<(crate::parser::ParsedUdtTransfer, Vec<u8>, i64)> =
                    Vec::new();
                // The holders' changes, from the same cells the transfers are
                // netted from: every amount cell a transaction creates and
                // every one it consumes, folded per block and (token, lock)
                // (`TokenHolderChanges`). The writer's holder step applies
                // them, as the bulk sync's token owner applies its cells.
                let mut holder_changes = crate::db::writer::udt::TokenHolderChanges::new();
                for ctx in &udt_tx_contexts {
                    let mut input_udts: Vec<crate::parser::ParsedUdtCell> = Vec::new();
                    for (tx_hash, idx) in &ctx.input_outpoints {
                        if let Some((tsh, tch, tht, ta, lsh, am, std)) =
                            input_udt_info.get(&(tx_hash.clone(), *idx))
                        {
                            input_udts.push(crate::parser::ParsedUdtCell {
                                type_script_hash: tsh.clone(),
                                type_code_hash: tch.clone(),
                                type_hash_type: *tht,
                                type_args: ta.clone(),
                                lock_script_hash: lsh.clone(),
                                amount: *am,
                                standard: crate::parser::UdtStandard::parse(std),
                            });
                        } else if let Some(udt_cell) = batch_udt_cells.get(&(tx_hash.clone(), *idx))
                        {
                            input_udts.push(udt_cell.clone());
                        }
                    }
                    for cell in &input_udts {
                        crate::db::writer::udt::fold_holder_cell(
                            &mut holder_changes,
                            ctx.block_number,
                            cell,
                            false,
                        );
                    }
                    for cell in &ctx.output_udts {
                        crate::db::writer::udt::fold_holder_cell(
                            &mut holder_changes,
                            ctx.block_number,
                            cell,
                            true,
                        );
                    }
                    for transfer in crate::parser::UdtParser::build_transfers_from_cells(
                        &input_udts,
                        &ctx.output_udts,
                    ) {
                        all_transfers.push((transfer, ctx.tx_hash.clone(), ctx.block_number));
                    }
                }
                // The token days' transfer-transaction counts and supply
                // facts are the records persisted below, one fold per
                // (transaction, token) in transaction order.
                let mut tx_records: Vec<(
                    (Vec<u8>, Vec<u8>, i64),
                    Vec<ckbadger_store::TokenTransferFact>,
                )> = Vec::new();
                let mut tx_record_index: HashMap<(Vec<u8>, Vec<u8>), usize> = HashMap::new();
                for (transfer, tx_hash, block_number) in &all_transfers {
                    let record = (transfer.is_mint, transfer.is_burn, transfer.amount.clone());
                    let id = (tx_hash.clone(), transfer.type_script_hash.clone());
                    match tx_record_index.get(&id) {
                        Some(&index) => tx_records[index].1.push(record),
                        None => {
                            tx_record_index.insert(id, tx_records.len());
                            tx_records.push((
                                (
                                    tx_hash.clone(),
                                    transfer.type_script_hash.clone(),
                                    *block_number,
                                ),
                                vec![record],
                            ));
                        }
                    }
                }
                for ((tx_hash, type_hash, block_number), records) in &tx_records {
                    token_daily_changes
                        .add_transfer_tx(
                            *block_number,
                            &(type_hash.clone(), chain_day_key(*block_number)?),
                            records,
                        )
                        .with_context(|| {
                            format!(
                                "token daily transfers: type_hash=0x{} tx=0x{}",
                                hex::encode(type_hash),
                                hex::encode(tx_hash)
                            )
                        })?;
                }

                // What gives a token its row: its first cell that carries an
                // amount, zero included (`TokenFirstCell`). Every such cell
                // the batch creates is an `output_udts` entry
                // (`UdtParser::parse_udt_cell`), read here in the chain's
                // order. "Every" leans on the consensus rule named at this
                // stage's cellbase skip above: a cellbase output has no type
                // script, so the outputs the stage does not read hold no
                // such cell.
                let token_first_cells = crate::db::writer::udt::token_first_cells(
                    udt_tx_contexts.iter().flat_map(|ctx| {
                        ctx.output_udts
                            .iter()
                            .map(move |cell| (ctx.block_number, cell))
                    }),
                );
                // The token rows. The writer's one loop walks every token the
                // batch says something about, so EACH of the four things a
                // batch can say of a token opens the writer:
                // - a transfer of it (`all_transfers`);
                // - its first cell that carries an amount (`token_first_cells`);
                // - a max-supply claim (`max_supply_observations`);
                // - on-chain metadata bound to it (`onchain_token_info`).
                // (The fourth was missing here when the loop was made one: a
                // binding in a batch with no transfer, first cell or claim
                // was collected above and then not written.) These four are
                // every opener: the stage itself is entered for a token cell
                // with an amount (a transfer or a first cell), a claim, or a
                // Unique Cell output (which every binding needs), and each of
                // those reaches this call through one of the four. Each row
                // is written in the scope of the block that changes it.
                if !all_transfers.is_empty()
                    || !token_first_cells.is_empty()
                    || !max_supply_observations.is_empty()
                    || !onchain_token_info.is_empty()
                {
                    let transfer_refs: Vec<_> = all_transfers
                        .iter()
                        .map(|(t, h, b)| (t, h.as_slice(), *b))
                        .collect();
                    let block_timestamps: HashMap<i64, i64> = all_parsed_blocks
                        .iter()
                        .map(|p| (p.number, p.timestamp.timestamp_millis()))
                        .collect();
                    let block_chain_times_ms: HashMap<i64, i64> = all_parsed_blocks
                        .iter()
                        .zip(&chain_times_ms)
                        .map(|(p, &chain_time_ms)| (p.number, chain_time_ms))
                        .collect();
                    let mut udt_state = self.writer.new_udt_batch_state(entity_stats.clone());
                    self.writer
                        .process_udt_transfers_batch_with_state(
                            &transfer_refs,
                            &token_first_cells,
                            &holder_changes,
                            &max_supply_observations,
                            &onchain_token_info,
                            &block_timestamps,
                            &block_chain_times_ms,
                            &mut data_batch,
                            &mut udt_state,
                        )
                        // the writer's own meeting with a lost token row is the
                        // rebuild-required stop, as its reader's is
                        .map_err(crate::db::writer::lost_stored_udt_amount)?;
                }
            }
        }
        entity_stats.with(|overlay| {
            self.writer
                .update_token_daily_deltas_batch(&token_daily_changes, overlay)
        })?;

        let mut object_activity_batch =
            StoreBatch::journaled(self.writer.store(), &block_overlay, 3);
        // `(collection id, block)` of every object collection activity row,
        // for the derived per-collection row count.
        let mut derive_collection_activity_rows: Vec<(Vec<u8>, i64)> = Vec::new();
        // `.bit Cell` identity transitions, for the derived account index.
        // DOB decode outcomes this batch applies; served once it commits.
        let mut dob_outcomes_applied = 0usize;
        let mut derive_identity_transitions: Vec<crate::db::writer::IdentityTransition> =
            Vec::new();
        let mut identity_activity_batch =
            StoreBatch::journaled(self.writer.store(), &block_overlay, 4);
        // Every collection activity row this batch writes, folded per block
        // and (collection, UTC+8 day of its block's chain time): staged into
        // `collection_activity_daily` block by block, beside the rows, before
        // the commit.
        let mut collection_daily = ckbadger_store::CollectionActivityDailyBlockDeltas::new();
        let collection_day_of_block = |block: i64| -> Result<u32> {
            let chain_time = chain_time_by_block.get(&block).ok_or_else(|| {
                anyhow!("collection activity row of block {block} outside this batch")
            })?;
            ckbadger_store::keys::stats_day_yyyymmdd(*chain_time)
        };

        // Activity writes (live sync)
        #[allow(unused_mut)]
        let mut protocol_detectors: Vec<
            Box<dyn crate::db::writer::activities::ProtocolDetector>,
        > = crate::db::writer::activities::production_detectors(self.config.is_mainnet())
            .into_iter()
            .filter(|d| d.might_apply_batch(&batch_lock_code_hashes, &batch_type_code_hashes))
            .collect();
        #[cfg(test)]
        protocol_detectors
            .extend(crate::db::writer::activities::test_detector_override::extra_detectors());
        let mut activity_batch = StoreBatch::journaled(self.writer.store(), &block_overlay, 5);
        // Standalone protocol-named participations counted per block and
        // 20-byte prefix, staged block by block after the loop.
        let mut prefix_tx_counts: BTreeMap<i64, BTreeMap<[u8; 20], i64>> = BTreeMap::new();

        // DAS ActionData actions of every non-cellbase tx in the batch, parsed
        // once from its witnesses: the `.bit` collection feed below and the
        // activity builder's `dotbit:*` actions both read them from here.
        let mut das_action_cache: HashMap<[u8; 32], String> = HashMap::new();
        // Dotbit account IDs resolved during consume, needed later by activity builder.
        let mut resolved_dotbit_ids: HashMap<(Vec<u8>, i16), Vec<u8>> = HashMap::new();
        // Consumed AccountCells whose creation recorded them as never an account.
        let mut resolved_dotbit_unindexed: HashSet<(Vec<u8>, i16)> = HashSet::new();
        // `.bit Cell` identity IDs resolved from the outpoint index. Legacy
        // testnet cells have empty type args, so the activity builder must use
        // the parser result retained by the identity write path.
        let mut resolved_bit_cell_ids: HashMap<(Vec<u8>, i16), Vec<u8>> = HashMap::new();
        // The `.cell` name each consumed name cell carried before it was spent.
        let mut resolved_dotcell_inputs: HashMap<(Vec<u8>, i16), crate::parser::DotCellNameData> =
            HashMap::new();

        // Group C: Object/Spore processing
        //
        // IMPORTANT: Within each transaction, inputs (consumes) MUST be
        // processed BEFORE outputs (inserts).  This matches the bulk-build
        // engine ordering (apply_input → apply_output) and ensures that
        // spore/mNFT transfers leave is_live=true after the output re-creates
        // the entity.  The previous outputs-first ordering caused transferred
        // entities to be left as is_live=false (the consume ran after the
        // insert), which then triggered "already consumed" errors when the
        // entity was next consumed in a later batch.
        {
            let mut batch_mnft_token_outpoints: HashMap<(Vec<u8>, i16), Vec<u8>> = HashMap::new();
            let mut batch_mnft_last_output_tx_index: HashMap<Vec<u8>, usize> = HashMap::new();
            let mut batch_dotbit_outpoints: HashMap<(Vec<u8>, i16), Vec<u8>> = HashMap::new();
            let mut batch_dotbit_unindexed_outpoints: HashSet<(Vec<u8>, i16)> = HashSet::new();
            let mut batch_dotbit_latest_create_order: HashMap<Vec<u8>, u64> = HashMap::new();
            let mut spore_state = self.writer.new_spore_batch_state(entity_stats.clone());
            let mut dotbit_state = self.writer.new_dotbit_batch_state(entity_stats.clone());
            let mut mnft_state = self.writer.new_mnft_batch_state(entity_stats.clone());

            // --- Pre-pass: collect all input outpoints for batch DB lookup ---
            let bulk_sync_active = self.is_bulk_sync_active();
            let mut all_prev_tx_hashes: Vec<Vec<u8>> = Vec::new();
            let mut all_prev_indices: Vec<i16> = Vec::new();
            // For each flat input index, record (block_idx, tx_idx_in_block, dotbit_consume_order, tx_global_index).
            let mut input_meta: Vec<(usize, usize, u64, usize)> = Vec::new();
            {
                let mut pre_block_tx_idx = 0usize;
                for (block_idx, block_response) in blocks.iter().enumerate() {
                    let parsed = &all_parsed_blocks[block_idx];
                    let tx_count_for_block =
                        checked_tx_count(parsed.transactions_count, parsed.number)?;
                    let tx_slice =
                        &all_tx_data[pre_block_tx_idx..pre_block_tx_idx + tx_count_for_block];
                    for (tx_idx, tx_data) in tx_slice.iter().enumerate() {
                        if tx_data.is_cellbase || tx_data.inputs.is_empty() {
                            continue;
                        }
                        let tx_global_index = pre_block_tx_idx + tx_idx;
                        let dotbit_consume_order = dotbit_consume_event_order(tx_global_index)?;
                        let tx = &block_response.block.transactions[tx_idx];
                        for input in &tx.inputs {
                            let prev_tx_hash =
                                crate::rpc::parse_hex_to_bytes(&input.previous_output.tx_hash);
                            let prev_index = parse_outpoint_index_i16(
                                &input.previous_output.index,
                                "input.previous_output.index",
                            )
                            .map_err(|e| {
                                anyhow!(
                                    "invalid input index while prefetching outpoints at block {}, tx 0x{}: {}",
                                    parsed.number,
                                    hex::encode(tx_data.hash),
                                    e
                                )
                            })?;
                            all_prev_tx_hashes.push(prev_tx_hash);
                            all_prev_indices.push(prev_index);
                            input_meta.push((
                                block_idx,
                                tx_idx,
                                dotbit_consume_order,
                                tx_global_index,
                            ));
                        }
                    }
                    pre_block_tx_idx += tx_count_for_block;
                }
            }

            // --- Batch DB lookups (efficient: one query per entity type) ---
            let dotbit_results = if !all_prev_tx_hashes.is_empty() {
                self.writer.get_dotbit_account_ids_by_outpoints_batch(
                    &all_prev_tx_hashes,
                    &all_prev_indices,
                )?
            } else {
                Vec::new()
            };
            let spore_db_results = if !all_prev_tx_hashes.is_empty() && !bulk_sync_active {
                self.writer
                    .get_spore_ids_by_outpoints_batch(&all_prev_tx_hashes, &all_prev_indices)?
            } else {
                Vec::new()
            };
            let mnft_db_results = if !all_prev_tx_hashes.is_empty() && !bulk_sync_active {
                self.writer
                    .get_mnft_token_ids_by_outpoints_batch(&all_prev_tx_hashes, &all_prev_indices)?
            } else {
                Vec::new()
            };

            // Build base maps from DB results (immutable for the batch).
            let mut spore_map: HashMap<(Vec<u8>, i16), Vec<u8>> = spore_db_results
                .into_iter()
                .map(|(h, i, id)| ((h, i), id))
                .collect();
            let mut mnft_map: HashMap<(Vec<u8>, i16), Vec<u8>> = mnft_db_results
                .into_iter()
                .map(|(h, i, id)| ((h, i), id))
                .collect();
            let mut dotbit_map: HashMap<(Vec<u8>, i16), Vec<u8>> = dotbit_results
                .into_iter()
                .map(|(h, i, id)| ((h, i), id))
                .collect();

            // Group flat input indices by (block_idx, tx_idx) for per-tx access.
            let mut inputs_by_tx: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
            for (flat_idx, &(block_idx, tx_idx, _, _)) in input_meta.iter().enumerate() {
                inputs_by_tx
                    .entry((block_idx, tx_idx))
                    .or_default()
                    .push(flat_idx);
            }

            // --- Main pass: per-tx with inputs-before-outputs ---
            // A cluster aggregate's capacity moves with its spores' cells, block
            // by block, interleaved with the same block's protocol writes so the
            // aggregate key is journaled in ascending block order.
            let cluster_capacity_by_block: HashMap<
                i64,
                &crate::sync::types::EntityDailyBlockMap<(Vec<u8>, u32)>,
            > = cluster_daily_changes
                .by_block()
                .iter()
                .map(|(block, changes)| (*block, changes))
                .collect();
            // The first UTC+8 hour whose activity address rows are kept (the
            // last prune's, or the bulk handoff hour): every block of this
            // batch lands at or after it (finding 11). Read once per batch;
            // this batch's own prune never moves it past a block above the
            // coverage floor.
            let activity_addr_row_floor = self.writer.store().get_activity_addr_row_floor()?;
            let mut block_tx_idx = 0usize;
            for (block_idx, block_response) in blocks.iter().enumerate() {
                // Protocol state for one block: the longest stretch of the
                // staging body. Beat the heartbeat per block here too.
                self.perf.mark_writer_phase();
                let parsed = &all_parsed_blocks[block_idx];
                // Every protocol write of this block belongs to it.
                let mut data_batch = data_batch.at(parsed.number);
                // The block's object / identity lifecycle events and `.bit`
                // transactions, resolved into collection activity rows at the
                // end of the block.
                let mut object_activity_acc = ObjectCollectionActivityAccumulator::new();
                let mut identity_activity_acc = ObjectCollectionActivityAccumulator::new();
                let mut dotbit_tx_activity_data: HashMap<[u8; 32], DotbitTxActivityData> =
                    HashMap::new();
                let tx_count_for_block =
                    checked_tx_count(parsed.transactions_count, parsed.number)?;
                let tx_slice = &all_tx_data[block_tx_idx..block_tx_idx + tx_count_for_block];
                let ts_ms = parsed.timestamp.timestamp_millis();
                let stats_time_ms = chain_times_ms[block_idx];
                for (tx_idx, tx_data) in tx_slice.iter().enumerate() {
                    let tx_global_index = block_tx_idx + tx_idx;
                    let tx = &block_response.block.transactions[tx_idx];

                    // Parse DAS action early — needed by both input and output processing.
                    if !tx_data.is_cellbase {
                        if let Some(action) = DotbitParser::parse_das_action(&tx.witnesses) {
                            das_action_cache.insert(tx_data.hash, action);
                        }
                    }

                    // ===== INPUTS FIRST (consumes) =====
                    if let Some(flat_indices) = inputs_by_tx.get(&(block_idx, tx_idx)) {
                        for &flat_idx in flat_indices {
                            let key = (
                                all_prev_tx_hashes[flat_idx].clone(),
                                all_prev_indices[flat_idx],
                            );
                            let (_, _, dotbit_consume_order, consume_tx_global_index) =
                                input_meta[flat_idx];

                            // Augment maps with in-batch cache (outpoints from earlier txs).
                            if !bulk_sync_active && !spore_map.contains_key(&key) {
                                if let Some(spore_id) =
                                    spore_state.get_cached_spore_id_by_outpoint(&key.0, key.1)
                                {
                                    spore_map.insert(key.clone(), spore_id);
                                }
                            }
                            if !bulk_sync_active && !mnft_map.contains_key(&key) {
                                if let Some(token_id) = batch_mnft_token_outpoints.get(&key) {
                                    mnft_map.insert(key.clone(), token_id.clone());
                                }
                            }
                            if !dotbit_map.contains_key(&key) {
                                if let Some(account_id) = batch_dotbit_outpoints.get(&key) {
                                    dotbit_map.insert(key.clone(), account_id.clone());
                                }
                            }

                            if !bulk_sync_active {
                                let consumed_type_code_hash = input_cell_info
                                    .get(&key)
                                    .or_else(|| batch_cell_infos.get(&key))
                                    .and_then(|info| info.type_code_hash.zip(info.type_hash_type));
                                let consumed_is_dotcell = consumed_type_code_hash
                                    .as_ref()
                                    .is_some_and(|(hash, hash_type)| {
                                        DotCellParser::is_account_type_script(hash, *hash_type)
                                    });

                                // `.cell` consumption. It shares the outpoint
                                // reverse index with spores but NOT the spore
                                // consume path: a `.cell` name's ownership is in
                                // its data, and its collection feed comes from
                                // the state diff, not from a create/consume pair.
                                if consumed_is_dotcell {
                                    let name_id = spore_map.get(&key).ok_or_else(|| {
                                        anyhow!(
                                            "dotcell outpoint-id mapping missing for consumed name cell: block={}, tx=0x{}, prev_outpoint=0x{}:{}",
                                            parsed.number,
                                            hex::encode(tx_data.hash),
                                            hex::encode(&key.0),
                                            key.1
                                        )
                                    })?;
                                    let name_id: [u8; 20] =
                                        name_id.as_slice().try_into().map_err(|_| {
                                            anyhow!(
                                                "dotcell name id must be 20 bytes, got {}: block={}, tx=0x{}, prev_outpoint=0x{}:{}",
                                                name_id.len(),
                                                parsed.number,
                                                hex::encode(tx_data.hash),
                                                hex::encode(&key.0),
                                                key.1
                                            )
                                        })?;
                                    if let Some(previous) = self.writer.consume_dotcell_name(
                                        &name_id,
                                        &mut data_batch,
                                        &mut spore_state,
                                    )? {
                                        resolved_dotcell_inputs.insert(key.clone(), previous);
                                    }
                                }
                                // Spore consumption
                                else if let Some(spore_id) = spore_map.get(&key) {
                                    let identity_collection_id = consumed_type_code_hash
                                        .as_ref()
                                        .and_then(|(type_code_hash, hash_type)| {
                                            if BitCellParser::is_type_script(
                                                type_code_hash,
                                                *hash_type,
                                            ) {
                                                Some(BIT_CELL_SENTINEL_COLLECTION.as_slice())
                                            } else if DidCkbParser::is_type_script(
                                                type_code_hash,
                                                *hash_type,
                                            ) {
                                                Some(DID_CKB_SENTINEL_COLLECTION.as_slice())
                                            } else {
                                                None
                                            }
                                        });
                                    let object_collection_id = self.writer.consume_spore(
                                        spore_id,
                                        parsed.number,
                                        &tx_data.hash,
                                        &mut data_batch,
                                        &mut spore_state,
                                    )?;
                                    if let Some(collection_id) = identity_collection_id {
                                        if collection_id == BIT_CELL_SENTINEL_COLLECTION {
                                            resolved_bit_cell_ids
                                                .insert(key.clone(), spore_id.clone());
                                        }
                                        identity_activity_acc.record(
                                            collection_id,
                                            &tx_data.hash,
                                            spore_id,
                                            &parsed.hash,
                                            parsed.number,
                                            checked_usize_to_i32(tx_idx, "tx_idx")?,
                                            ts_ms,
                                            false,
                                        );
                                    } else if let Some(coll_id) = object_collection_id {
                                        object_activity_acc.record(
                                            &coll_id,
                                            &tx_data.hash,
                                            spore_id,
                                            &parsed.hash,
                                            parsed.number,
                                            checked_usize_to_i32(tx_idx, "tx_idx")?,
                                            ts_ms,
                                            false,
                                        );
                                    }
                                } else if let Some((tch, tht)) = consumed_type_code_hash.as_ref() {
                                    if SporeParser::is_spore_nft_type_script(tch, *tht)
                                        || DidCkbParser::is_type_script(tch, *tht)
                                        || BitCellParser::is_type_script(tch, *tht)
                                    {
                                        bail!(
                                            "spore outpoint-id mapping missing for consumed spore cell: block={}, tx=0x{}, prev_outpoint=0x{}:{}",
                                            parsed.number,
                                            hex::encode(tx_data.hash),
                                            hex::encode(&key.0),
                                            key.1
                                        );
                                    }
                                }

                                // mNFT consumption
                                if let Some(token_id) = mnft_map.get(&key) {
                                    let should_consume = should_consume_grouped_mnft_token(
                                        batch_mnft_last_output_tx_index.get(token_id).copied(),
                                        consume_tx_global_index,
                                    );
                                    if should_consume {
                                        if let Some(coll_id) =
                                            self.writer.consume_mnft_token_with_state(
                                                token_id,
                                                parsed.number,
                                                &tx_data.hash,
                                                &mut data_batch,
                                                &mut mnft_state,
                                            )?
                                        {
                                            object_activity_acc.record(
                                                &coll_id,
                                                &tx_data.hash,
                                                token_id,
                                                &parsed.hash,
                                                parsed.number,
                                                checked_usize_to_i32(tx_idx, "tx_idx")?,
                                                ts_ms,
                                                false,
                                            );
                                        }
                                    }
                                } else if let Some(info) = input_cell_info
                                    .get(&key)
                                    .or_else(|| batch_cell_infos.get(&key))
                                {
                                    if let Some((tch, tht)) =
                                        info.type_code_hash.as_ref().zip(info.type_hash_type)
                                    {
                                        if MnftParser::is_token_type_script(tch, tht) {
                                            bail!(
                                                "mNFT outpoint-id mapping missing for consumed mNFT cell: block={}, tx=0x{}, prev_outpoint=0x{}:{}",
                                                parsed.number,
                                                hex::encode(tx_data.hash),
                                                hex::encode(&key.0),
                                                key.1
                                            );
                                        }
                                    }
                                }
                            }

                            // DotBit consumption (runs in all sync modes)
                            let dotbit_account_id = resolve_live_dotbit_account_id_for_consume(
                                &key,
                                &input_cell_info,
                                &batch_cell_infos,
                                &dotbit_map,
                            );
                            if let Some(ref id) = dotbit_account_id {
                                resolved_dotbit_ids.insert(key.clone(), id.clone());
                            } else if input_cell_info
                                .get(&key)
                                .or_else(|| batch_cell_infos.get(&key))
                                .and_then(|info| {
                                    info.type_code_hash.as_ref().zip(info.type_hash_type)
                                })
                                .is_some_and(|(hash, hash_type)| {
                                    DotbitParser::is_account_cell_type_script(hash, hash_type)
                                })
                            {
                                // An AccountCell without an indexed id must have been
                                // recorded as never an account when it was created.
                                let recorded_unindexed = batch_dotbit_unindexed_outpoints
                                    .contains(&key)
                                    || self
                                        .writer
                                        .store()
                                        .is_dotbit_unindexed_outpoint(&key.0, key.1)?;
                                if !recorded_unindexed {
                                    bail!(
                                        "consumed .bit AccountCell has no indexed account id and no unindexed-outpoint marker: block={}, tx=0x{}, prev_outpoint=0x{}:{}; its creation wrote neither CF_DOTBIT_OUTPOINT nor the marker — fix the writer, then purge and re-sync from genesis",
                                        parsed.number,
                                        hex::encode(tx_data.hash),
                                        hex::encode(&key.0),
                                        key.1
                                    );
                                }
                                resolved_dotbit_unindexed.insert(key.clone());
                            }
                            if let Some(account_id) = dotbit_account_id.as_ref() {
                                let latest_create_order =
                                    batch_dotbit_latest_create_order.get(account_id).copied();
                                if should_consume_dotbit_account(
                                    latest_create_order,
                                    dotbit_consume_order,
                                ) && self
                                    .writer
                                    .consume_dotbit_account_with_state(
                                        account_id,
                                        // The consumed AccountCell's own
                                        // lock: pass 3 derived the script
                                        // hashes of every input it resolved
                                        // (and fails the batch at an input
                                        // it cannot resolve), so no chain
                                        // shape lacks them here.
                                        &input_script_hashes
                                            .get(&key)
                                            .ok_or_else(|| {
                                                anyhow!(
                                                    "consumed .bit AccountCell has no derived script hashes: block={}, tx=0x{}, prev_outpoint=0x{}:{}",
                                                    parsed.number,
                                                    hex::encode(tx_data.hash),
                                                    hex::encode(&key.0),
                                                    key.1
                                                )
                                            })?
                                            .0,
                                        parsed.number,
                                        &tx_data.hash,
                                        &mut data_batch,
                                        &mut dotbit_state,
                                    )?
                                    .is_some()
                                {
                                    let tx_key: [u8; 32] = tx_data.hash.as_slice()[..32]
                                        .try_into()
                                        .expect("tx_hash must be 32 bytes");
                                    let activity = dotbit_tx_activity_data
                                        .entry(tx_key)
                                        .or_insert_with(|| DotbitTxActivityData {
                                            das_action: das_action_cache.get(&tx_key).cloned(),
                                            created_account_ids: HashSet::new(),
                                            consumed_account_ids: HashSet::new(),
                                            block_number: parsed.number,
                                            block_hash: parsed.hash.clone(),
                                            tx_idx: checked_usize_to_i32(tx_idx, "tx_idx")
                                                .expect("tx_idx overflow"),
                                            timestamp_ms: ts_ms,
                                        });
                                    activity.consumed_account_ids.insert(account_id.clone());
                                }
                            }
                        }
                    }

                    // ===== OUTPUTS SECOND (inserts) =====
                    let dotbit_create_order = dotbit_create_event_order(tx_global_index)?;

                    for cluster in SporeParser::parse_clusters(tx) {
                        self.writer.insert_spore_cluster(
                            &cluster,
                            parsed.number,
                            &tx_data.hash,
                            &mut data_batch,
                            &mut spore_state,
                        )?;
                    }
                    for (output_index, ref spore) in
                        SporeParser::parse_spores_with_output_indices(tx)
                    {
                        let output_index_i16 = checked_usize_to_i16(
                            output_index,
                            "spore output index while processing grouped blocks",
                        )
                        .map_err(|e| {
                            anyhow!(
                                "{}: block={}, tx_hash=0x{}",
                                e,
                                parsed.number,
                                hex::encode(tx_data.hash)
                            )
                        })?;
                        self.writer.insert_spore_cell(
                            spore,
                            &tx_data.hash,
                            output_index_i16,
                            parsed.number,
                            stats_time_ms,
                            &mut data_batch,
                            &mut spore_state,
                        )?;
                        let cid = spore
                            .cluster_id
                            .as_deref()
                            .unwrap_or(&SOLE_SPORES_SENTINEL_COLLECTION);
                        object_activity_acc.record(
                            cid,
                            &tx_data.hash,
                            &spore.spore_id,
                            &parsed.hash,
                            parsed.number,
                            checked_usize_to_i32(tx_idx, "tx_idx")?,
                            ts_ms,
                            true,
                        );
                    }
                    for (output_index, ref did) in
                        DidCkbParser::parse_did_cells_with_output_indices(tx)
                    {
                        let output_index_i16 = checked_usize_to_i16(
                            output_index,
                            "did:ckb output index while processing grouped blocks",
                        )
                        .map_err(|e| {
                            anyhow!(
                                "{}: block={}, tx_hash=0x{}",
                                e,
                                parsed.number,
                                hex::encode(tx_data.hash)
                            )
                        })?;
                        self.writer.insert_did_ckb_cell(
                            did,
                            &tx_data.hash,
                            output_index_i16,
                            parsed.number,
                            &mut data_batch,
                            &mut spore_state,
                        )?;
                        identity_activity_acc.record(
                            &DID_CKB_SENTINEL_COLLECTION,
                            &tx_data.hash,
                            &did.did_id,
                            &parsed.hash,
                            parsed.number,
                            checked_usize_to_i32(tx_idx, "tx_idx")?,
                            ts_ms,
                            true,
                        );
                    }
                    for bit_cell_output in BitCellParser::parse_cells(tx)? {
                        self.writer.insert_bit_cell(
                            &bit_cell_output.cell,
                            &tx_data.hash,
                            bit_cell_output.output_index,
                            parsed.number,
                            &mut data_batch,
                            &mut spore_state,
                        )?;
                        identity_activity_acc.record(
                            &BIT_CELL_SENTINEL_COLLECTION,
                            &tx_data.hash,
                            &bit_cell_output.cell.identity_id,
                            &parsed.hash,
                            parsed.number,
                            checked_usize_to_i32(tx_idx, "tx_idx")?,
                            ts_ms,
                            true,
                        );
                    }
                    // `.cell` names. The collection feed is NOT accumulated
                    // here: `identity_activity_acc` reads a create/consume pair
                    // as a Transfer, while a `.cell` transaction's meaning comes
                    // from the state diff (`DotCellDetector`). The feed entry is
                    // derived from the written protocol actions below.
                    for (output_index, name, records) in live_dotcell_name_cells(tx, parsed.number)?
                    {
                        let output_index_i16 = checked_usize_to_i16(
                            output_index,
                            "dotcell output index while processing grouped blocks",
                        )
                        .map_err(|e| {
                            anyhow!(
                                "{}: block={}, tx_hash=0x{}",
                                e,
                                parsed.number,
                                hex::encode(tx_data.hash)
                            )
                        })?;
                        let type_script = tx.outputs[output_index]
                            .type_
                            .as_ref()
                            .ok_or_else(|| {
                                anyhow!(
                                    "dotcell output has no type script: block={}, tx_hash=0x{}, output_index={}",
                                    parsed.number,
                                    hex::encode(tx_data.hash),
                                    output_index
                                )
                            })?;
                        let namespace_args: [u8; 20] =
                            crate::rpc::parse_hex_to_bytes(&type_script.args)
                                .try_into()
                                .map_err(
                                |args: Vec<u8>| {
                                    anyhow!(
                                        "dotcell namespace args must be 20 bytes, got {}: block={}, tx_hash=0x{}, output_index={}",
                                        args.len(),
                                        parsed.number,
                                        hex::encode(tx_data.hash),
                                        output_index
                                    )
                                },
                            )?;
                        self.writer.insert_dotcell_name(
                            &name,
                            &records,
                            &namespace_args,
                            &tx_data.hash,
                            output_index_i16,
                            parsed.number,
                            ts_ms,
                            &mut data_batch,
                            &mut spore_state,
                        )?;
                    }
                    for (output_index, issuer) in MnftParser::parse_issuers_with_output_indices(tx)
                    {
                        let output_index_i16 = i16::try_from(output_index).map_err(|_| {
                            anyhow!(
                                "mNFT issuer output index exceeds i16 range: block={}, tx_hash=0x{}, output_index={}",
                                parsed.number,
                                hex::encode(tx_data.hash),
                                output_index
                            )
                        })?;
                        self.writer.insert_mnft_issuer(
                            &issuer,
                            &tx_data.hash,
                            output_index_i16,
                            parsed.number,
                            &mut data_batch,
                            &mut mnft_state,
                        )?;
                    }
                    for (output_index, class) in MnftParser::parse_classes_with_output_indices(tx) {
                        let output_index = i16::try_from(output_index).map_err(|_| {
                            anyhow!(
                                "mNFT class output index exceeds i16 range: block={}, tx_hash=0x{}, output_index={}",
                                parsed.number,
                                hex::encode(tx_data.hash),
                                output_index
                            )
                        })?;
                        self.writer.insert_mnft_class_with_state(
                            &class,
                            &tx_data.hash,
                            output_index,
                            parsed.number,
                            &mut data_batch,
                            &mut mnft_state,
                        )?;
                    }
                    for (output_index, token) in MnftParser::parse_tokens_with_output_indices(tx) {
                        let output_index = i16::try_from(output_index).map_err(|_| {
                            anyhow!(
                                "mNFT token output index exceeds i16 range: block={}, tx_hash=0x{}, output_index={}",
                                parsed.number,
                                hex::encode(tx_data.hash),
                                output_index
                            )
                        })?;
                        self.writer.insert_mnft_token_with_state(
                            &token,
                            &tx_data.hash,
                            output_index,
                            parsed.number,
                            stats_time_ms,
                            &mut data_batch,
                            &mut mnft_state,
                        )?;
                        batch_mnft_token_outpoints.insert(
                            (tx_data.hash.to_vec(), output_index),
                            token.token_id.clone(),
                        );
                        batch_mnft_last_output_tx_index
                            .insert(token.token_id.clone(), tx_global_index);
                        object_activity_acc.record(
                            &token.class_id,
                            &tx_data.hash,
                            &token.token_id,
                            &parsed.hash,
                            parsed.number,
                            checked_usize_to_i32(tx_idx, "tx_idx")?,
                            ts_ms,
                            true,
                        );
                    }
                    let crate::parser::dotbit::DotbitAccountOutputs {
                        accounts: dotbit_accounts,
                        unindexed_output_indices: dotbit_unindexed_output_indices,
                    } = DotbitParser::parse_account_outputs(tx)?;
                    for output_index in dotbit_unindexed_output_indices {
                        self.writer.insert_dotbit_unindexed_outpoint(
                            &tx_data.hash,
                            output_index,
                            &mut data_batch,
                        )?;
                        batch_dotbit_unindexed_outpoints
                            .insert((tx_data.hash.to_vec(), output_index));
                    }
                    if !dotbit_accounts.is_empty() {
                        let das_action = das_action_cache.get(&tx_data.hash).cloned();
                        let mut created_ids = HashSet::new();
                        for account in &dotbit_accounts {
                            self.writer.insert_dotbit_account_with_action(
                                account,
                                &tx_data.hash,
                                parsed.number,
                                stats_time_ms,
                                &mut data_batch,
                                &mut dotbit_state,
                            )?;
                            batch_dotbit_outpoints.insert(
                                (tx_data.hash.to_vec(), account.output_index),
                                account.account.account_id.clone(),
                            );
                            let account_id = account.account.account_id.clone();
                            batch_dotbit_latest_create_order
                                .entry(account_id.clone())
                                .and_modify(|current| {
                                    if dotbit_create_order > *current {
                                        *current = dotbit_create_order;
                                    }
                                })
                                .or_insert(dotbit_create_order);
                            created_ids.insert(account_id);
                        }
                        // The consume path may already have started this
                        // transaction's entry with the accounts it spent: the
                        // feed row needs both sets, so add to it, never
                        // replace it.
                        let tx_idx_i32 = checked_usize_to_i32(tx_idx, "tx_idx")?;
                        dotbit_tx_activity_data
                            .entry(tx_data.hash)
                            .or_insert_with(|| DotbitTxActivityData {
                                das_action,
                                created_account_ids: HashSet::new(),
                                consumed_account_ids: HashSet::new(),
                                block_number: parsed.number,
                                block_hash: parsed.hash.clone(),
                                tx_idx: tx_idx_i32,
                                timestamp_ms: ts_ms,
                            })
                            .created_account_ids
                            .extend(created_ids);
                    }
                }
                if let Some(changes) = cluster_capacity_by_block.get(&parsed.number) {
                    self.writer.apply_cluster_capacity_deltas(
                        changes,
                        &mut data_batch,
                        &mut spore_state,
                    )?;
                }

                // The block's collection activity rows, in its scope, counted
                // per collection for the aggregates' activity counts.
                let mut block_activity_counts = BlockCollectionActivityCounts::new(parsed.number);
                {
                    let mut object_activity_batch = object_activity_batch.at(parsed.number);
                    let mut identity_activity_batch = identity_activity_batch.at(parsed.number);
                    // .bit collection activities, written directly (no accumulator).
                    for (tx_hash, activity) in &dotbit_tx_activity_data {
                        let inserted = resolve_dotbit_tx_activity(
                            activity.das_action.as_deref(),
                            &activity.created_account_ids,
                            &activity.consumed_account_ids,
                            tx_hash,
                            &activity.block_hash,
                            activity.block_number,
                            activity.tx_idx,
                            activity.timestamp_ms,
                            collection_day_of_block(activity.block_number)?,
                            &mut identity_activity_batch,
                            &mut collection_daily,
                        )?;
                        if inserted {
                            block_activity_counts.add_identity_row(
                                &DOTBIT_SENTINEL_COLLECTION,
                                activity.block_number,
                            )?;
                        }
                    }
                    for (collection_id, block_number, _tx_idx, _block_hash, _tx_hash) in
                        object_activity_acc.flush(
                            &mut object_activity_batch,
                            &mut collection_daily,
                            &collection_day_of_block,
                        )?
                    {
                        block_activity_counts.add_object_row(&collection_id, block_number)?;
                        derive_collection_activity_rows.push((collection_id, block_number));
                    }
                    for (collection_id, block_number, _tx_idx, _block_hash, _tx_hash) in
                        identity_activity_acc.flush_identity(
                            &mut identity_activity_batch,
                            &mut collection_daily,
                            &collection_day_of_block,
                        )?
                    {
                        block_activity_counts.add_identity_row(&collection_id, block_number)?;
                    }
                }

                // The block's activity pass, right after its protocol writes
                // (it reads what they resolved). Every write belongs to the
                // block: its addr_txs / addr_txs_by_prefix rows, its TxActions
                // rows and their bucket index rows, its `.cell` collection
                // feed rows, the Fiber channel lifecycle its transactions
                // carry and its activity bucket stats.
                let mut append_history_batch = append_history_batch.at(parsed.number);
                let mut activity_batch = activity_batch.at(parsed.number);
                let mut identity_activity_batch = identity_activity_batch.at(parsed.number);
                // This block's activity counts and unique `Lock` participants,
                // applied to its UTC+8 day and hour buckets once its
                // transactions are done. Activity hour keys are UTC+8 (unlike
                // the chain-level hourly stats, whose keys are UTC).
                let block_chain_time =
                    *chain_time_by_block.get(&parsed.number).ok_or_else(|| {
                        anyhow!(
                            "missing chain time for activity stats: block={}",
                            parsed.number
                        )
                    })?;
                let activity_date =
                    ckbadger_common::stats_bucket::stats_date_key(block_chain_time)?;
                let activity_hour =
                    ckbadger_common::stats_bucket::stats_hour_utc8_key(block_chain_time)?;
                let mut block_activity = DailyActivityStats::default();
                let mut block_activity_addrs: BTreeSet<[u8; 32]> = BTreeSet::new();

                let tx_views: Vec<crate::db::writer::activities::TxView<'_>> = tx_slice
                    .iter()
                    .map(|td| {
                        build_live_activity_tx_view(
                            td,
                            parsed.number,
                            &parsed.hash,
                            parsed.timestamp.timestamp_millis(),
                            ActivityInputIndexes {
                                cell_info: &input_cell_info,
                                batch_cell_info: &batch_cell_infos,
                                script_hashes: &input_script_hashes,
                                dao_withdraw_outpoints: &dao_withdraw_outpoints,
                                dao_compensations: &dao_compensations,
                                dotbit_ids: &resolved_dotbit_ids,
                                dotbit_unindexed: &resolved_dotbit_unindexed,
                                bit_cell_identity_ids: &resolved_bit_cell_ids,
                                dotcell_inputs: &resolved_dotcell_inputs,
                                das_actions: &das_action_cache,
                            },
                        )
                    })
                    .collect::<Result<Vec<_>>>()?;

                // The shared builder (and its detectors) on the live path:
                // a consumed UDT cell whose stored amount is lost is the
                // rebuild-required stop here (`lost_stored_udt_amount`).
                let built_list = crate::db::writer::activities::build_tx_actions_for_block_with_io(
                    &tx_views,
                    &protocol_detectors,
                )
                .map_err(crate::db::writer::lost_stored_udt_amount)?;

                for built in &built_list {
                    // The transaction's one classification: its bucket row
                    // and its activity kind both take this value.
                    let classified = ckbadger_store::ClassifiedTxActions::classify(&built.actions);
                    let tx_actions = classified.actions();
                    // addr_txs rows follow the participants — the ONE derivation,
                    // shared with bulk build and the tx-pool mirror. Cellbase is
                    // included: it has participants (its output locks) even though
                    // it gets no CF_TX_ACTIONS row.
                    for (id, value) in crate::db::writer::participant_rows::addr_tx_rows(
                        tx_actions,
                        &built.participant_io,
                    )? {
                        match id {
                            ParticipantId::Lock(hash) => put_addr_tx(
                                &mut append_history_batch,
                                &hash,
                                tx_actions.block_number,
                                tx_actions.tx_index,
                                &value,
                            ),
                            ParticipantId::LockPrefix(prefix) => put_addr_tx_by_prefix(
                                &mut append_history_batch,
                                &prefix,
                                tx_actions.block_number,
                                tx_actions.tx_index,
                                &value,
                            ),
                        }
                    }
                    for prefix in crate::db::writer::participant_rows::standalone_prefixes(
                        tx_actions,
                        &built.participant_io,
                    ) {
                        let count = prefix_tx_counts
                            .entry(parsed.number)
                            .or_default()
                            .entry(prefix)
                            .or_insert(0);
                        *count = count.checked_add(1).ok_or_else(|| {
                            anyhow!(
                                "addr_prefix_stats batch count overflow: prefix=0x{} block={}",
                                hex::encode(prefix),
                                parsed.number
                            )
                        })?;
                    }

                    // The `.cell` collection feed is derived from the
                    // `dotcell:*` actions already in this tx's `TxActions`, by
                    // the same function bulk build uses — one meaning of a
                    // `.cell` transaction, not two.
                    if let Some(entry) =
                        crate::db::writer::dotcell_detector::build_dotcell_tx_activity_entry(
                            &tx_actions.protocol_actions,
                            &tx_actions.tx_hash,
                            &tx_actions.block_hash,
                            tx_actions.timestamp,
                        )?
                    {
                        identity_activity_batch.put_identity_collection_activity(
                            &DOTCELL_SENTINEL_COLLECTION,
                            tx_actions.block_number,
                            tx_actions.tx_index,
                            &entry,
                        );
                        collection_daily.add_row(
                            tx_actions.block_number,
                            &DOTCELL_SENTINEL_COLLECTION,
                            collection_day_of_block(tx_actions.block_number)?,
                            &entry.actions,
                        )?;
                        block_activity_counts.add_identity_row(
                            &DOTCELL_SENTINEL_COLLECTION,
                            tx_actions.block_number,
                        )?;
                    }

                    // Accumulate this block's activity stats.
                    if tx_actions.block_number != parsed.number {
                        bail!(
                            "activity action outside its block: action block={} tx_index={} parsed block={}",
                            tx_actions.block_number,
                            tx_actions.tx_index,
                            parsed.number
                        );
                    }
                    BatchWriter::accumulate_tx_activity_stats(classified, &mut block_activity)?;

                    // Unique address counts (exclude coinbase)
                    if !tx_actions.is_cellbase {
                        for participant in &tx_actions.participants {
                            // Unique-address counts are `Lock` participants only:
                            // see `rebuild_cutoff_addr_sets` for why a named
                            // prefix must not be counted as its own address.
                            if let ParticipantId::Lock(hash) = participant.id {
                                block_activity_addrs.insert(hash);
                            }
                        }
                    }

                    // Skip cellbase from CF_TX_ACTIONS — matches bulk build behavior.
                    // API filters them at read time (activity_ops.rs), and activity stats
                    // accumulation uses the in-memory tx_actions_list above.
                    if tx_actions.is_cellbase {
                        continue;
                    }

                    put_tx_actions(&mut activity_batch, tx_actions.block_number, classified);

                    // Process Fiber channel lifecycle events
                    crate::db::writer::fiber::process_fiber_channel_events(
                        &mut activity_batch,
                        tx_actions,
                    )
                    .map_err(|source| PreCommitInvariantError::new("fiber lifecycle", source))?;
                }

                // The block's activity stats, in its scope: each bucket row
                // on top of the row the previous block left.
                if !built_list.is_empty() {
                    for (kind, bucket) in [
                        (
                            ckbadger_store::keys::ActivityBucketKind::Daily,
                            &activity_date,
                        ),
                        (
                            ckbadger_store::keys::ActivityBucketKind::Hourly,
                            &activity_hour,
                        ),
                    ] {
                        self.writer.update_activity_bucket_stats(
                            kind,
                            bucket,
                            &block_activity,
                            &block_activity_addrs,
                            activity_addr_row_floor.as_deref(),
                            &mut activity_batch,
                        )?;
                    }
                }

                // The block's activity rows per collection, on top of the
                // aggregate rows its protocol writes left, in its scope.
                block_activity_counts.apply(
                    self.writer.store(),
                    &mut mnft_state,
                    &mut spore_state,
                    &mut dotbit_state,
                    &mut data_batch,
                )?;
                block_tx_idx += tx_count_for_block;
            }

            // The DOB decode worker's outcomes since the last batch (B-5h):
            // applied by the spore writer on top of this batch's spore state,
            // in its last block's scope, so the block journal owns them.
            if !bulk_sync_mode {
                let outcomes = self.dob_outcomes.pending();
                let mut scoped = data_batch.at(last_block);
                for outcome in &outcomes {
                    self.writer
                        .apply_dob_outcome(outcome, &mut spore_state, &mut scoped)?;
                }
                dob_outcomes_applied = outcomes.len();
            }

            derive_identity_transitions.extend(spore_state.take_bit_cell_transitions());
        }

        // Per-prefix participation counters, block by block: each block's
        // counts on top of the value the previous block left, in that block's
        // scope, so the block journal restores the counter at any block of the
        // batch. (Until B-5 the old rollback still reverses it from the
        // `CF_ADDR_TXS_BY_PREFIX` rows it deletes.)
        self.writer
            .store()
            .stage_addr_prefix_tx_counts(&prefix_tx_counts, &mut domain_analytics_batch)?;

        // Each (collection, day) this batch's collection activity rows touched,
        // block by block: the counts the previous block left plus the block's
        // own, in that block's scope, in the same atomic domain commit as the
        // rows. (Until B-5 the old rollback still subtracts the rows it
        // deletes.)
        self.writer
            .store()
            .stage_collection_activity_daily(&collection_daily, &mut domain_analytics_batch)?;

        // Every entity daily/hourly key this batch touched is written exactly
        // once, here, with its final value. This must happen after the last
        // hourly write point (the protocol batch states above) and before the
        // analytics batch is merged, so the stats rows, their undo pre-images
        // and the sync tip all land in one atomic domain commit.
        entity_stats.stage_final(&mut domain_analytics_batch)?;

        // Merge all secondary domain batches into data_batch for atomic commit
        data_batch.merge_from(domain_analytics_batch);
        data_batch.merge_from(object_activity_batch);
        data_batch.merge_from(identity_activity_batch);
        data_batch.merge_from(append_history_batch);
        data_batch.merge_from(activity_batch);

        // Stats accumulation for live sync (serial — before finalize). The
        // chain statistics are written block by block, each in its block's
        // scope (and `sync_status` per block in the finalize section); the
        // DAO daily snapshots once per batch.
        batch_stats = BatchStats::default();
        // Each block's own transaction / created / consumed counts, for its
        // `sync_status` (written per block in the finalize section).
        let mut block_sync_counts: Vec<BlockSyncCounts> =
            Vec::with_capacity(all_parsed_blocks.len());
        let mut stats_batch = StoreBatch::journaled(self.writer.store(), &block_overlay, 7);
        // The previous day's chain stats, threaded block to block: the first
        // block of a day carries its cumulative totals forward from it.
        let mut prev_day_stats: Option<ckbadger_store::types::DailyStats> = None;
        let mut prev_timestamp: Option<chrono::DateTime<Utc>> = parent_chain_time_ms
            .map(|ms| {
                chrono::DateTime::from_timestamp_millis(ms).ok_or_else(|| {
                    anyhow!(
                        "invalid parent chain time: block={} chain_time_ms={ms}",
                        first_block - 1
                    )
                })
            })
            .transpose()?;
        let mut prev_epoch: Option<(i64, chrono::DateTime<Utc>, f64)> =
            if let Some(first_block) = all_parsed_blocks.first() {
                self.writer
                    .get_last_epoch_start(first_block.number)?
                    .map(|(epoch_num, ts)| (epoch_num, ts, 0.0))
            } else {
                None
            };
        // Parent block's DAO C/U — the base of the per-block miner secondary
        // split `floor(s_i * U_{i-1} / C_{i-1})` (RFC-0023).
        let mut prev_dao_cu: Option<(i128, i128)> =
            if let Some(first_block) = all_parsed_blocks.first() {
                if first_block.number > 0 {
                    self.writer
                        .store()
                        .get_block_header(first_block.number - 1)?
                        .and_then(|h| extract_dao_csu(&h.dao))
                        .map(|(c, _s, u)| (c, u))
                } else {
                    None
                }
            } else {
                None
            };
        // Consensus secondary issuance per epoch, persisted from the node's
        // `get_consensus` at indexer startup. Required for exact per-block
        // miner secondary issuance.
        let secondary_epoch_reward = self
            .writer
            .store()
            .get_secondary_epoch_reward()?
            .ok_or_else(|| {
                anyhow!(
                    "missing consensus secondary_epoch_reward in sync meta; \
                     it is fetched from the node's get_consensus at indexer startup"
                )
            })?;

        // The daily DAO deltas read the batch's one lifecycle resolution.
        let consumed_dao_for_stats = live_dao.consumed();
        let mut same_batch_dao_for_stats = DaoSameBatchMap::new();
        let mut active_dao_deposit_counts_by_lock: HashMap<Vec<u8>, i64> = HashMap::new();
        let mut ever_deposited_by_lock: HashMap<Vec<u8>, bool> = HashMap::new();
        {
            let mut touched_lock_hashes: HashSet<Vec<u8>> = HashSet::new();
            for tx_data in &all_tx_data {
                for cell in &tx_data.cells {
                    if cell
                        .type_code_hash
                        .as_deref()
                        .zip(cell.type_hash_type)
                        .is_some_and(|(hash, hash_type)| {
                            DaoParser::is_dao_code_hash(hash, hash_type)
                        })
                    {
                        touched_lock_hashes.insert(cell.lock_script_hash.clone());
                    }
                }
                if tx_data.is_cellbase {
                    continue;
                }
                for input in &tx_data.inputs {
                    let key = (
                        input.previous_tx_hash.to_vec(),
                        parsed_input_outpoint_index_i16(
                            input.previous_output_index,
                            "sync_indexer",
                        )?,
                    );
                    if input_cell_info
                        .get(&key)
                        .or_else(|| batch_cell_infos.get(&key))
                        .is_some_and(|info| {
                            info.type_code_hash
                                .as_ref()
                                .zip(info.type_hash_type)
                                .is_some_and(|(hash, hash_type)| {
                                    DaoParser::is_dao_code_hash(hash.as_slice(), hash_type)
                                })
                        })
                    {
                        let (lock_script_hash, _) =
                            input_script_hashes.get(&key).ok_or_else(|| {
                                anyhow!(
                                    "DAO input has no derived script hashes: outpoint=0x{}:{}",
                                    hex::encode(&key.0),
                                    key.1
                                )
                            })?;
                        touched_lock_hashes.insert(lock_script_hash.to_vec());
                    }
                }
            }

            for lock_hash in touched_lock_hashes {
                let mut active_count = 0i64;
                let mut has_any_deposit = false;
                self.writer
                    .store()
                    .scan_dao_deposits_by_lock(&lock_hash, |_, entry| {
                        has_any_deposit = true;
                        // Only status=0 (deposit) counts as active.  The runtime
                        // decrements at phase-1 (status 0→1 withdraw request),
                        // not at phase-2, so status=1 deposits have already been
                        // decremented and must NOT be included in the seed count.
                        if entry.status == 0 {
                            active_count = active_count.checked_add(1).ok_or_else(|| {
                                anyhow!(
                                    "active DAO deposit count overflow while seeding unique depositor tracking: lock_hash=0x{}",
                                    hex::encode(&lock_hash)
                                )
                            })?;
                        }
                        Ok(())
                    })?;
                active_dao_deposit_counts_by_lock.insert(lock_hash.clone(), active_count);
                ever_deposited_by_lock.insert(lock_hash, has_any_deposit);
            }
        }

        let mut block_tx_idx = 0usize;
        for (block_idx, parsed) in all_parsed_blocks.iter().enumerate() {
            self.perf.mark_writer_phase();
            // This block's chain statistics, written in its scope below.
            let mut block_stats = BlockChainStats::default();
            let chain_time_ms = chain_times_ms[block_idx];
            let chain_time =
                chrono::DateTime::from_timestamp_millis(chain_time_ms).ok_or_else(|| {
                    anyhow!(
                        "invalid chain time: block={} chain_time_ms={chain_time_ms}",
                        parsed.number
                    )
                })?;
            let block_date = ckbadger_common::stats_bucket::stats_day(chain_time_ms)?;
            let tx_count_for_block = checked_tx_count(parsed.transactions_count, parsed.number)?;
            let tx_slice = &all_tx_data[block_tx_idx..block_tx_idx + tx_count_for_block];
            // The miner secondary series is the protocol's direct split and
            // takes no claimed-compensation input; claimed compensation feeds
            // only the compensation aggregates.
            accumulate_miner_secondary(
                &mut batch_stats,
                parsed,
                block_date,
                secondary_epoch_reward,
                &mut prev_dao_cu,
            )?;
            block_tx_idx += tx_count_for_block;

            let cells_created: i32 = tx_slice
                .iter()
                .map(|tx| i32::try_from(tx.cells.len()).expect("output count exceeds i32"))
                .sum();
            let cells_consumed: i32 = tx_slice
                .iter()
                .filter(|tx| !tx.is_cellbase)
                .map(|tx| i32::try_from(tx.inputs.len()).expect("input count exceeds i32"))
                .sum();
            let capacity_transferred: i128 = tx_slice
                .iter()
                .filter(|tx| !tx.is_cellbase)
                .map(|tx| i128::from(tx.total_output_capacity))
                .sum();
            let data_size_added: i64 = tx_slice
                .iter()
                .flat_map(|tx| tx.cells.iter())
                .map(|cell| i64::from(cell.data_size))
                .sum();
            let used_capacity_created: i128 = tx_slice
                .iter()
                .flat_map(|tx| tx.cells.iter())
                .map(|cell| {
                    occupied_capacity_shannons_i128(
                        cell.lock_args.len(),
                        cell.type_args.as_ref().map(|args| args.len()),
                        cell.data_size,
                    )
                })
                .sum();
            let (data_size_consumed, used_capacity_consumed) = resolve_consumed_stats(
                tx_slice,
                &input_cell_info,
                &batch_cell_infos,
                parsed.number,
            )?;

            batch_stats.sync_totals.0 = batch_stats
                .sync_totals
                .0
                .checked_add(i64::from(parsed.transactions_count))
                .ok_or_else(|| {
                    anyhow!(
                        "sync_totals transaction count overflow at block {}",
                        parsed.number
                    )
                })?;
            batch_stats.sync_totals.1 = batch_stats
                .sync_totals
                .1
                .checked_add(i64::from(cells_created))
                .ok_or_else(|| {
                    anyhow!(
                        "sync_totals cells_created overflow at block {}",
                        parsed.number
                    )
                })?;
            batch_stats.sync_totals.2 = batch_stats
                .sync_totals
                .2
                .checked_add(i64::from(cells_consumed))
                .ok_or_else(|| {
                    anyhow!(
                        "sync_totals cells_consumed overflow at block {}",
                        parsed.number
                    )
                })?;
            batch_stats.last_block = Some((parsed.number, parsed.hash.clone()));
            block_sync_counts.push(BlockSyncCounts {
                number: parsed.number,
                hash: parsed.hash.clone(),
                transactions: i64::from(parsed.transactions_count),
                cells_created: i64::from(cells_created),
                cells_consumed: i64::from(cells_consumed),
            });

            {
                let entry = block_stats.daily_stats.entry(block_date).or_default();
                entry.0 += 1;
                entry.1 += parsed.transactions_count;
                entry.2 += cells_created;
                entry.3 += cells_consumed;
                entry.4 = entry.4.checked_add(capacity_transferred).ok_or_else(|| {
                    anyhow!(
                        "daily capacity_transferred overflow: date={} block={}",
                        block_date,
                        parsed.number
                    )
                })?;
                entry.5 = entry.5.checked_add(used_capacity_created).ok_or_else(|| {
                    anyhow!(
                        "daily used_capacity_created overflow: date={} block={}",
                        block_date,
                        parsed.number
                    )
                })?;
                entry.6 = entry.6.checked_add(used_capacity_consumed).ok_or_else(|| {
                    anyhow!(
                        "daily used_capacity_consumed overflow: date={} block={}",
                        block_date,
                        parsed.number
                    )
                })?;
                entry.7 += data_size_added;
                entry.8 += data_size_consumed;
            }
            block_stats
                .daily_dao_fields
                .insert(block_date, parsed.dao.to_vec());
            batch_stats
                .daily_dao_fields
                .insert(block_date, parsed.dao.to_vec());
            batch_stats
                .daily_dao_end_chain_time_ms
                .insert(block_date, chain_time_ms);
            {
                // Chain-level hourly bucket: keyed by the UTC-truncated block
                // hour (`STATS_PREFIX_HOURLY` keys are UTC `%Y%m%d%H`; the
                // activity hourly family below is UTC+8 instead). The tx
                // count includes the cellbase. Reorg rollback and the bulk
                // ChainStatsAccumulator must mirror these semantics exactly.
                let block_hour = ckbadger_common::stats_bucket::stats_hour(chain_time_ms)?;
                let entry = block_stats.hourly_stats.entry(block_hour).or_default();
                entry.0 += 1;
                entry.1 += parsed.transactions_count;
                entry.2 += cells_created;
                entry.3 += cells_consumed;
                entry.4 = entry.4.checked_add(capacity_transferred).ok_or_else(|| {
                    anyhow!(
                        "hourly capacity_transferred overflow: hour={} block={}",
                        block_hour,
                        parsed.number
                    )
                })?;
            }
            {
                let entry = block_stats.daily_block_stats.entry(block_date).or_default();
                let difficulty =
                    ckbadger_common::work::compact_difficulty(parsed.compact_target as u32)
                        .map_err(|e| {
                            anyhow!(
                                "daily difficulty: block={}, date={}: {e}",
                                parsed.number,
                                block_date
                            )
                        })?;
                entry.0 = entry.0.checked_add(difficulty).ok_or_else(|| {
                    anyhow!(
                        "daily difficulty overflow: block={}, date={}",
                        parsed.number,
                        block_date
                    )
                })?;
                entry.1 = entry.1.checked_add(1).ok_or_else(|| {
                    anyhow!(
                        "daily block count overflow: block={}, date={}",
                        parsed.number,
                        block_date
                    )
                })?;
                entry.2 = entry.2.checked_add(parsed.uncles_count).ok_or_else(|| {
                    anyhow!(
                        "daily uncle count overflow: block={}, date={}",
                        parsed.number,
                        block_date
                    )
                })?;
            }
            // Miner attribution uses the cellbase WITNESS lock (the block's
            // own miner, RFC-0022) — the cellbase output lock instead pays the
            // reward of the block 11 confirmations back.
            if let Some(miner_lock_hash) = parsed.miner_lock_hash.as_ref() {
                let key = (block_date, miner_lock_hash.clone());
                let entry = block_stats.miner_stats.entry(key).or_insert((0, 0));
                entry.0 += 1;
                entry.1 = parsed.number;
            }
            {
                let entry = block_stats
                    .epoch_stats
                    .entry(parsed.epoch_number)
                    .or_insert_with(|| EpochAccum {
                        start_block: parsed.number,
                        end_block: parsed.number,
                        length: parsed.epoch_length,
                        start_ts: chain_time,
                        end_ts: chain_time,
                        tx_count: 0,
                        is_new: parsed.epoch_index == 0,
                    });
                entry.end_block = parsed.number;
                entry.end_ts = chain_time;
                entry.tx_count += parsed.transactions_count;
            }

            if let Some(prev_ts) = prev_timestamp {
                block_stats.accumulate_block_time(prev_ts, chain_time, block_date)?;
            }
            prev_timestamp = Some(chain_time);

            if parsed.epoch_index == 0 && parsed.epoch_number > 0 {
                if let Some((prev_epoch_num, prev_start_ts, _)) = prev_epoch {
                    if prev_epoch_num == parsed.epoch_number - 1 {
                        let duration_ms = chain_time_ms.checked_sub(prev_start_ts.timestamp_millis()).ok_or_else(|| anyhow!(
                            "epoch duration overflow: block={} epoch={} previous_start_ms={} current_ms={chain_time_ms}",
                            parsed.number, parsed.epoch_number, prev_start_ts.timestamp_millis()
                        ))?;
                        let duration_ms = u128::try_from(duration_ms).map_err(|_| anyhow!(
                            "negative epoch duration: block={} epoch={} previous_start_ms={} current_ms={chain_time_ms}",
                            parsed.number, parsed.epoch_number, prev_start_ts.timestamp_millis()
                        ))?;
                        let bucket_minutes = i32::try_from(ckbadger_common::work::rounded_ratio(duration_ms, 60_000)
                            .map_err(|e| anyhow!("epoch minute rounding failed: block={}: {e}", parsed.number))?)
                            .map_err(|_| anyhow!("epoch minute bucket exceeds i32: block={} duration_ms={duration_ms}", parsed.number))?;
                        *block_stats
                            .epoch_time_dist
                            .entry(bucket_minutes)
                            .or_default() += 1;
                    }
                }
            }
            if parsed.epoch_index == 0 {
                prev_epoch = Some((parsed.epoch_number, chain_time, 0.0));
            }

            // DAO per-day deltas for snapshot accumulation (mirrors T7 bulk path)
            accumulate_dao_snapshot_deltas_for_txs(
                tx_slice,
                block_date,
                consumed_dao_for_stats,
                &mut same_batch_dao_for_stats,
                &input_cell_info,
                &batch_cell_infos,
                &mut active_dao_deposit_counts_by_lock,
                &mut batch_stats.dao_daily_unique_depositors_delta,
                &mut batch_stats.dao_daily_active_delta,
                &mut batch_stats.dao_daily_protocol_delta,
                &mut batch_stats.dao_daily_gross_deposit_delta,
                &mut batch_stats.dao_daily_new_deposits_delta,
                &mut batch_stats.dao_daily_withdrawals_delta,
                &mut ever_deposited_by_lock,
                &mut batch_stats.dao_daily_cumulative_depositors_delta,
                &mut batch_stats.dao_daily_depositing_addresses,
            )?;

            batch_stats.dao_snapshot_dates.insert(block_date);
            batch_stats
                .dao_block_numbers_by_date
                .entry(block_date)
                .or_default()
                .push(parsed.number);

            self.write_block_chain_stats(
                &block_stats,
                &mut prev_day_stats,
                &mut stats_batch.at(parsed.number),
            )?;
        }
        batch_stats.dao_deltas_computed = true;
        let write_ms = t_write.elapsed().as_secs_f64() * 1000.0;

        // Finalization: block headers + stats
        let t_finalize = Instant::now();
        self.perf.mark_writer_phase();
        {
            let mut core_batch = StoreBatch::journaled(self.writer.store(), &block_overlay, 6);
            self.writer
                .insert_blocks_batch(&block_refs, &chain_times_ms, &mut core_batch)?;
            self.write_dao_daily_snapshots(
                &batch_stats,
                &staged_dao_entries,
                &staged_dao_completions,
                &mut stats_batch,
            )?;
            // Inject sync_status into the finalize batch so it is committed
            // atomically with block headers and domain data, once per block:
            // each block's tip and the running totals at its end, in its
            // scope, so the block journal restores the status of any block of
            // the batch. Each block's live-cell summary is checked against the
            // totals at its end.
            if let Some((block_number, ref block_hash)) = batch_stats.last_block {
                let ema_rate = self.progress.ema_blocks_per_second();
                let synced_at = chrono::Utc::now().timestamp();
                let mut status = self.writer.store().get_sync_status()?;
                if live_cell_summary_snapshots.len() != block_sync_counts.len() {
                    bail!(
                        "live-cell summary count does not match the batch: blocks {}-{} summaries={} blocks={}",
                        first_block,
                        last_block,
                        live_cell_summary_snapshots.len(),
                        block_sync_counts.len(),
                    );
                }
                for (summary, counts) in live_cell_summary_snapshots.iter().zip(&block_sync_counts)
                {
                    if summary.tip_block_number != counts.number
                        || summary.tip_block_hash.as_slice() != counts.hash.as_slice()
                    {
                        bail!(
                            "live-cell summary/status block mismatch before commit: summary_block={} summary_hash=0x{} status_block={} status_hash=0x{}",
                            summary.tip_block_number,
                            hex::encode(summary.tip_block_hash),
                            counts.number,
                            hex::encode(&counts.hash),
                        );
                    }
                    status.tip_block_number = counts.number;
                    status.tip_block_hash = counts.hash.clone();
                    status.total_transactions = status
                        .total_transactions
                        .checked_add(counts.transactions)
                        .ok_or_else(|| {
                            anyhow!(
                                "sync total_transactions overflow at block {}",
                                counts.number
                            )
                        })?;
                    status.total_cells_created = status
                        .total_cells_created
                        .checked_add(counts.cells_created)
                        .ok_or_else(|| {
                            anyhow!(
                                "sync total_cells_created overflow at block {}",
                                counts.number
                            )
                        })?;
                    status.total_cells_consumed = status
                        .total_cells_consumed
                        .checked_add(counts.cells_consumed)
                        .ok_or_else(|| {
                            anyhow!(
                                "sync total_cells_consumed overflow at block {}",
                                counts.number
                            )
                        })?;
                    status.last_synced_at = synced_at;
                    if ema_rate > 0.0 {
                        status.sync_ema_rate = Some(ema_rate);
                    }
                    summary.validate_against_sync_totals(
                        status.total_cells_created,
                        status.total_cells_consumed,
                    )?;
                    stats_batch
                        .at(counts.number)
                        .put_sync_status(&status)
                        .with_context(|| {
                            format!(
                                "failed to stage sync_status of block {} for atomic batch commit",
                                counts.number
                            )
                        })?;
                }

                let summary = live_cell_summary_snapshots.last().ok_or_else(|| {
                    anyhow!(
                        "missing live-cell summary snapshot for non-empty batch {}-{}",
                        first_block,
                        last_block,
                    )
                })?;
                if summary.tip_block_number != block_number
                    || summary.tip_block_hash.as_slice() != block_hash.as_slice()
                {
                    bail!(
                        "live-cell summary/status tip mismatch before commit: summary_block={} summary_hash=0x{} status_block={} status_hash=0x{}",
                        summary.tip_block_number,
                        hex::encode(summary.tip_block_hash),
                        block_number,
                        hex::encode(block_hash),
                    );
                }
                ensure_dao_lifecycle_matches_live_dao_cells(
                    self.writer.store(),
                    &live_dao,
                    summary,
                )
                .map_err(|source| {
                    PreCommitInvariantError::new("DAO lifecycle vs live DAO cells", source)
                })?;
                // Each block's summary (history ring entry and current value)
                // is written in that block's scope.
                stats_batch
                    .put_live_cell_summary_snapshots(&live_cell_summary_snapshots)
                    .with_context(|| {
                        format!(
                            "failed to stage live-cell summary snapshots for blocks {}-{}",
                            first_block, last_block
                        )
                    })?;
            }

            // Advance the journal coverage floor and drop the journal rows it
            // leaves behind — in THIS batch, so the floor and its deletions
            // are never separately durable. A fresh store gets its first
            // contract here (bulk build writes its own at completion).
            //
            // Bulk build records no journal at all and has no reorg
            // workflow, so it neither prunes nor needs a window.
            //
            // Both retention stages are bounded by the tip this batch builds on
            // (`first_block - 1`), never by `last_block`: this batch's headers
            // and journal rows are not committed yet. A batch longer than the
            // window leaves some of its own rows below the floor its tip
            // implies; the next batch, built on this tip, prunes them.
            // Derived aggregates (round 3 lane L): this batch's signed
            // deltas for every derivation that is running or complete, in
            // this same atomic write, each moved row in its block's scope. A
            // failure is a deterministic invariant violation: the batch is
            // not committed and the indexer stops (fail fast).
            if !bulk_sync_mode {
                let derive_blocks: Vec<crate::derive::LiveBlockPoint> = all_parsed_blocks
                    .iter()
                    .map(|parsed| crate::derive::LiveBlockPoint {
                        number: parsed.number,
                        epoch_number: parsed.epoch_number,
                        epoch_index: parsed.epoch_index,
                        epoch_length: parsed.epoch_length,
                    })
                    .collect();
                let derive_ctx = crate::derive::LiveDeriveCtx {
                    store: self.writer.store(),
                    blocks: &derive_blocks,
                    dao_transitions: live_dao.transitions(),
                    object_collection_activity_rows: &derive_collection_activity_rows,
                    identity_transitions: &derive_identity_transitions,
                };
                crate::derive::apply_live_batch(
                    self.writer.store(),
                    &crate::derive::registry(),
                    &derive_ctx,
                    &mut data_batch,
                )
                .map_err(|source| {
                    PreCommitInvariantError::new(
                        "derived aggregate",
                        source.context(format!("live batch {}-{}", first_block, last_block)),
                    )
                })?;
            }

            let retention_request =
                HourlyRetentionRequest::read(&self.hourly_retention_requested, !bulk_sync_mode);
            if !bulk_sync_mode {
                let committed_tip = committed_tip_before_batch(self.writer.store(), first_block)?;
                // The coverage contract describes which journal rows exist,
                // and the rows it prunes are never restored, so it is written
                // outside the journal: no rollback restores an older floor.
                let floor_advance = stage_entity_stats_undo_retention(
                    self.writer.store(),
                    &mut data_batch,
                    committed_tip,
                )?;
                // The hourly retention step and the activity address-row
                // retention depend only on the committed tip this batch builds
                // on, so their writes (the retention state, the expired hourly
                // rows, the address rows of buckets the floor left) belong to
                // the batch's first block: rolling back to any block of the
                // batch keeps them, rolling back below it undoes them.
                let mut data_batch = data_batch.at(first_block);
                // The floor this batch commits: the advanced one, else the
                // committed contract's; a store without one (its first live
                // batch, whose contract is staged above) commits floor -1.
                let coverage_floor = match floor_advance {
                    Some(advance) => *advance.end(),
                    None => self
                        .writer
                        .store()
                        .get_entity_stats_undo_contract()?
                        .map_or(-1, |contract| contract.coverage_floor_block),
                };
                let deleted = self
                    .writer
                    .stage_activity_addr_retention(&mut data_batch, coverage_floor)?;
                if deleted > 0 {
                    debug!(
                        deleted,
                        coverage_floor,
                        "Activity address rows behind the coverage floor staged for deletion"
                    );
                }

                // One bounded hourly-retention step, if the periodic task asked
                // for one. Deletions and the advanced retention state go into the
                // same batch as the blocks, so the persisted boundary always
                // matches what was actually deleted, and no background task can
                // delete a bucket while a rollback is restoring it. Bulk build
                // never runs this maintenance path.
                if retention_request.is_armed() {
                    stage_hourly_retention(
                        &self.writer,
                        &mut data_batch,
                        committed_tip,
                        Utc::now().timestamp_millis(),
                    )?;
                }
            }

            // The commit window, split into five non-overlapping parts. Each
            // part also beats the writer-phase heartbeat, so a multi-minute
            // catch-up batch is visibly progressing instead of looking stalled.
            let commit_started = Instant::now();
            self.perf.mark_writer_phase();
            // Live sync: merge headers and stats into the single data_batch
            // that already holds all domain writes, then commit atomically.
            data_batch.merge_from(core_batch);
            data_batch.merge_from(stats_batch);
            let lock_hash_refs: Vec<&Vec<u8>> = address_balance_changes.keys();
            let prefetched_address_balances = if lock_hash_refs.is_empty() {
                HashMap::new()
            } else {
                self.writer.read_address_balances(&lock_hash_refs)?
            };
            // The day of a consumed cell's creating block and of an
            // address's first-seen block, from the canonical headers (this
            // batch's own chain times for its blocks), read once per batch.
            let mut block_days = super::block_days::LiveBlockDays::new(
                self.writer.store(),
                all_parsed_blocks
                    .iter()
                    .map(|parsed| parsed.number)
                    .zip(chain_times_ms.iter().copied()),
            )?;
            let (prepared_hodl_tracker, hodl_row_bytes) = self.prepare_hodl_wave_batch(
                all_parsed_blocks,
                &chain_times_ms,
                &all_tx_data,
                &input_cell_info,
                &batch_cell_infos,
                &prefetched_address_balances,
                &mut block_days,
                &mut data_batch,
            )?;
            let (prepared_cell_dist_tracker, cell_dist_row_bytes) = self
                .prepare_cell_distribution_batch(
                    all_parsed_blocks,
                    &chain_times_ms,
                    &all_tx_data,
                    &input_cell_info,
                    &batch_cell_infos,
                    &prefetched_address_balances,
                    &mut block_days,
                    &mut data_batch,
                )?;
            commit_prepare_ms = commit_started.elapsed().as_secs_f64() * 1000.0;
            // Each block stages only the tracker rows it moved plus the two
            // cursors (B-4; until then both trackers rewrote their whole
            // state, ~220 KB on mainnet, every batch). Reported per batch.
            tracker_state_bytes = hodl_row_bytes + cell_dist_row_bytes;

            // Merge script reference rollup writes into the same atomic batch,
            // eliminating the crash window between data_batch.commit() and a
            // separate post-commit refresh.
            let script_rollup_started = Instant::now();
            self.perf.mark_writer_phase();
            self.writer
                .materialize_script_versions_and_families_with_chain(
                    &updated_script_references,
                    &all_tx_data,
                    &input_cell_info,
                    &batch_cell_infos,
                    &input_script_hashes,
                    &mut data_batch,
                )
                .with_context(|| {
                    format!(
                        "script reference rollup materialize failed for blocks {}-{}",
                        first_block, last_block
                    )
                })?;
            script_rollup_ms = script_rollup_started.elapsed().as_secs_f64() * 1000.0;

            debug!(
                phase = "domain_atomic_commit",
                batch_start = first_block,
                batch_end = last_block,
                bulk_sync_mode,
                "Atomic domain batch commit start"
            );
            // Cross-store durability ordering (crash consistency).
            //
            // Commit the append-only cell payloads AND fsync them (commit_synced)
            // BEFORE committing the domain batch that advances the recovery-trusted
            // sync tip. Commit *ordering* alone is not enough: the domain and
            // append-only stores are independent RocksDB instances with independent
            // WALs, and a default WAL write only reaches the OS page cache. An
            // unclean/host-level shutdown (OOM/abort/power loss) can then persist the
            // domain tip while losing the append-only store's unsynced WAL, leaving
            // live-cell markers pointing at missing payloads — a cross-store
            // inconsistency that resume-from-tip cannot detect (startup cleanup
            // inspects domain state only) and that livelocks the parser.
            //
            // Fsyncing append-only first makes a durable domain tip T always imply
            // durable append-only payloads for every cell created at blocks <= T, so
            // resume from T is always crash-safe. The reverse direction stays
            // harmless: if the domain batch is lost, the tip rolls back and the now
            // orphan payloads (content-addressed by outpoint, never referenced
            // without a marker) are re-written identically on re-sync.
            let append_only_started = Instant::now();
            self.perf.mark_writer_phase();
            if !cells_batch.is_empty() {
                cells_batch.commit_synced().with_context(|| {
                    format!(
                        "append-only cell payload synced commit failed for blocks {}-{}",
                        first_block, last_block
                    )
                })?;
            }
            append_only_commit_synced_ms = append_only_started.elapsed().as_secs_f64() * 1000.0;

            // The last markable point before the batch leaves this process.
            // A single `db.write()` cannot be marked from inside — RocksDB
            // gives no progress callback — so a genuinely wedged commit still
            // trips the watchdog, which is exactly what it is for.
            let mut journal_seqs: HashMap<i64, u64> = HashMap::new();
            let journal = data_batch
                .stage_journal(&mut |block| {
                    ckbadger_store::block_overlay::journal_seq(&mut journal_seqs, block)
                })
                .map_err(|source| {
                    PreCommitInvariantError::new(
                        "block journal",
                        source.context(format!("live batch {}-{}", first_block, last_block)),
                    )
                })?;
            debug!(
                batch_start = first_block,
                batch_end = last_block,
                journal_entries = journal.entries,
                journal_bytes = journal.bytes,
                journal_keys_written = journal.keys_written,
                "Live batch journal staged"
            );
            let domain_commit_started = Instant::now();
            self.perf.mark_writer_phase();
            data_batch.commit().with_context(|| {
                format!(
                    "atomic domain commit failed for blocks {}-{}",
                    first_block, last_block
                )
            })?;
            retention_request.served();
            self.dob_outcomes.served(dob_outcomes_applied);
            domain_commit_ms = domain_commit_started.elapsed().as_secs_f64() * 1000.0;

            let commit_ms = commit_started.elapsed().as_secs_f64() * 1000.0;
            commit_phase_total_ms = commit_ms;
            if commit_ms >= BULK_PHASE_COMMIT_SLOW_WARN_MS {
                warn!(
                    phase = "finalize_commit",
                    batch_start = first_block,
                    batch_end = last_block,
                    commit_ms = format!("{:.1}", commit_ms),
                    bulk_sync_mode,
                    "Finalize commit slow"
                );
            } else {
                debug!(
                    phase = "finalize_commit",
                    batch_start = first_block,
                    batch_end = last_block,
                    commit_ms = format!("{:.1}", commit_ms),
                    bulk_sync_mode,
                    "Finalize commit done"
                );
            }
            {
                let mut tracker = self.hodl_tracker.lock().unwrap();
                *tracker = prepared_hodl_tracker;
            }
            {
                let mut tracker = self.cell_dist_tracker.lock().unwrap();
                *tracker = prepared_cell_dist_tracker;
            }
        }

        // Spawn proposal cache AFTER batch commit to avoid writing proposals
        // for a batch that failed to commit.
        if !batch_proposals.is_empty() {
            tokio::spawn(Self::run_proposal_cache_batch(
                self.rpc.clone(),
                self.cache_invalidator.clone(),
                batch_proposals,
                last_proposal_block,
            ));
        }

        // In-memory cache notification only — the DB sync_status update was
        // already committed atomically in the finalize batch above.
        if let Some((block_number, ref block_hash)) = batch_stats.last_block {
            let ema_rate = self.progress.ema_blocks_per_second();
            let ema_rate_opt = if ema_rate > 0.0 { Some(ema_rate) } else { None };
            // Sealed days were written exact inside the atomic commit above,
            // each in its sealer block's scope. The DAO tip summary — the
            // singletons and the still-open tip day's snapshot — follows the
            // new tip.
            self.writer.refresh_latest_dao_statistics()?;
            // Reorg history is reconciled only after live canonical replay.
            // The fresh-store bulk engine never enters this path.
            if !bulk_sync_mode {
                self.writer.reconcile_reorg_events()?;
            }
            if let Some(cache) = self.writer.cache_invalidator() {
                let hash_hex = format!("0x{}", hex::encode(block_hash));
                cache
                    .update_sync_status(|status| {
                        status.update_batch(
                            block_number,
                            &hash_hex,
                            batch_stats.sync_totals.0,
                            batch_stats.sync_totals.1,
                            batch_stats.sync_totals.2,
                            batch_new_addresses,
                            ema_rate_opt,
                        );
                    })
                    .await;
            }
        }

        let committed_proposal_ids = collect_committed_proposal_ids(&all_tx_data);
        if !committed_proposal_ids.is_empty() {
            self.cache_invalidator
                .remove_committed_proposals(&committed_proposal_ids)
                .await;
        }
        let finalize_ms = t_finalize.elapsed().as_secs_f64() * 1000.0;

        let batch_tx_count = all_tx_data.len();
        let batch_cell_count: usize = all_tx_data.iter().map(|t| t.cells.len()).sum();
        let batch_input_count: usize = all_tx_data
            .iter()
            .filter(|t| !t.is_cellbase)
            .map(|t| t.inputs.len())
            .sum();
        info!(
            precompute_ms = format!("{:.1}", precompute_ms),
            write_ms = format!("{:.1}", write_ms),
            // `write_commit_ms` is the wide window under its old name, so old
            // and new logs compare directly; it is the same measurement as
            // `commit_phase_total_ms`, not a second one.
            write_commit_ms = format!("{:.1}", commit_phase_total_ms),
            commit_phase_total_ms = format!("{:.1}", commit_phase_total_ms),
            commit_prepare_ms = format!("{:.1}", commit_prepare_ms),
            script_rollup_ms = format!("{:.1}", script_rollup_ms),
            append_only_commit_synced_ms = format!("{:.1}", append_only_commit_synced_ms),
            domain_commit_ms = format!("{:.1}", domain_commit_ms),
            tracker_state_bytes,
            finalize_ms = format!("{:.1}", finalize_ms),
            txs = batch_tx_count,
            cells = batch_cell_count,
            inputs = batch_input_count,
            "Batch write breakdown"
        );
        Ok(BatchWriteMetrics {
            write_ms,
            precompute_ms,
            finalize_ms,
            commit_prepare_ms,
            script_rollup_ms,
            append_only_commit_synced_ms,
            domain_commit_ms,
            commit_phase_total_ms,
            tracker_state_bytes,
            txs: u64::try_from(batch_tx_count).expect("parsed batch tx count exceeds u64"),
            cells: u64::try_from(batch_cell_count).expect("parsed batch cell count exceeds u64"),
            inputs: u64::try_from(batch_input_count).expect("parsed batch input count exceeds u64"),
        })
    }

    /// Write one block's chain statistics, each row on top of the row the
    /// previous block left (read through the block overlay), into `batch` —
    /// the block's scope. `prev_day_stats` is the last day's stats this batch
    /// wrote before the block; a day's first block carries its cumulative
    /// totals forward from it.
    fn write_block_chain_stats(
        &self,
        stats: &BlockChainStats,
        prev_day_stats: &mut Option<ckbadger_store::types::DailyStats>,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        // Epoch statistics
        for (epoch_number, accum) in &stats.epoch_stats {
            self.writer.upsert_epoch_statistics_batch(
                *epoch_number,
                accum.start_block,
                accum.end_block,
                accum.length,
                accum.start_ts,
                accum.end_ts,
                accum.tx_count,
                accum.is_new,
                batch,
            )?;
        }

        // Daily statistics (with block time data folded in).
        // Sort dates so cumulative totals are threaded forward correctly.
        let mut sorted_dates: Vec<_> = stats.daily_stats.keys().copied().collect();
        sorted_dates.sort();
        for date in &sorted_dates {
            let (
                blocks,
                txs,
                created,
                consumed,
                capacity,
                occupied_created,
                occupied_consumed,
                data_size_added,
                data_size_consumed,
            ) = stats.daily_stats[date];
            let dao_field = stats.daily_dao_fields.get(date);
            let block_time = stats.daily_block_times.get(date).copied();
            let result = self.writer.update_daily_statistics(
                *date,
                blocks,
                txs,
                created,
                consumed,
                capacity,
                occupied_created,
                occupied_consumed,
                data_size_added,
                data_size_consumed,
                dao_field.map(|v| v.as_slice()),
                block_time,
                prev_day_stats.as_ref(),
                batch,
            )?;
            *prev_day_stats = Some(result);
        }

        // Daily block stats
        for (date, (sum_difficulty, count, uncles)) in &stats.daily_block_stats {
            self.writer.update_daily_block_stats_batch(
                *date,
                *sum_difficulty,
                *count,
                *uncles,
                batch,
            )?;
        }

        // Hourly statistics
        for (hour, (blocks, txs, created, consumed, capacity)) in &stats.hourly_stats {
            self.writer.update_hourly_statistics(
                *hour, *blocks, *txs, *created, *consumed, *capacity, batch,
            )?;
        }

        // Miner statistics
        for ((date, miner_hash), (blocks_count, last_block)) in &stats.miner_stats {
            self.writer.update_miner_statistics_batch(
                miner_hash,
                *last_block,
                *date,
                *blocks_count,
                batch,
            )?;
        }

        // Block time distribution
        for (bucket, count) in &stats.block_time_dist {
            self.writer
                .update_block_time_distribution_batch(*bucket, *count, batch)?;
        }

        // Epoch time distribution
        for (bucket, count) in &stats.epoch_time_dist {
            self.writer
                .update_epoch_time_distribution_batch(*bucket, *count, batch)?;
        }
        Ok(())
    }

    /// Write the DAO daily snapshot of every day this batch sealed — a day it
    /// has blocks of, followed by a later day's block — each in its sealer
    /// block's scope (the next UTC+8 day's first block, the sealed day's end
    /// block + 1), so the block journal restores it. A sealed day's row
    /// depends only on its own blocks. The batch's last day is still open:
    /// its row is the DAO tip summary (`refresh_latest_dao_statistics`),
    /// recomputed after the commit and after every rollback, never written
    /// here (its value at every block would need the DAO lifecycle scanned
    /// per block; lane B record, design findings).
    fn write_dao_daily_snapshots(
        &self,
        stats: &BatchStats,
        staged_dao_entries: &HashMap<Vec<u8>, ckbadger_store::types::DaoDepositCacheEntry>,
        staged_dao_completions: &HashMap<Vec<u8>, (i64, Vec<u8>)>,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        // DAO daily snapshots
        {
            let mut snapshot_dates: Vec<_> = stats.dao_snapshot_dates.iter().collect();
            snapshot_dates.sort();
            if !snapshot_dates.is_empty() {
                // Only chain facts are accumulated here. The shared reducer owns
                // cumulative totals and the complete compensation partition.
                let mut previous = load_latest_dao_daily_snapshot(self.writer.store())?;
                // A day this batch seals may have begun before it: the row it
                // continues is the DAO tip summary of the store's tip (every
                // tip change ends with it), so it is the tip's day observed
                // at the tip, with the tip header's total issuance `C`.
                if let Some(previous) = previous.as_ref() {
                    let (tip_block, tip_header) =
                        self.writer.store().get_sync_tip_block()?.ok_or_else(|| {
                            anyhow!(
                                "DAO daily snapshot {} exists without a canonical tip header",
                                previous.date
                            )
                        })?;
                    let (tip_c, _, _) = ckbadger_common::dao::extract_dao_csu(&tip_header.dao)
                        .ok_or_else(|| {
                            anyhow!(
                                "invalid DAO field at the store tip {tip_block}: dao_len={}",
                                tip_header.dao.len()
                            )
                        })?;
                    let tip_day =
                        ckbadger_common::stats_bucket::stats_day(tip_header.chain_time_ms)?
                            .format("%Y-%m-%d")
                            .to_string();
                    if previous.date != tip_day || previous.total_issuance != tip_c {
                        bail!(
                            "the latest DAO daily snapshot is not the DAO tip summary of the store tip {tip_block}: date {} total issuance {}, tip day {tip_day} total issuance {tip_c}",
                            previous.date,
                            previous.total_issuance
                        );
                    }
                }
                if previous.is_none() {
                    let first_block = stats
                        .dao_block_numbers_by_date
                        .values()
                        .flat_map(|blocks| blocks.iter())
                        .min()
                        .copied()
                        .ok_or_else(|| anyhow!("DAO snapshot dates exist without block numbers"))?;
                    if first_block != 0 {
                        bail!("missing prior DAO daily snapshot before live batch starting at block {first_block}; zero baseline is only valid from genesis");
                    }
                }
                for boundary in completed_dao_snapshot_boundaries(stats)? {
                    let date = &boundary.date;
                    // The sealer: the first block of the next day of this
                    // batch, right after the sealed day's last block.
                    let sealer = boundary.end_block + 1;
                    let next_day_first_block = snapshot_dates
                        .iter()
                        .find(|next| **next > date)
                        .and_then(|next| stats.dao_block_numbers_by_date.get(*next))
                        .and_then(|blocks| blocks.iter().min())
                        .copied();
                    if next_day_first_block != Some(sealer) {
                        bail!(
                            "DAO day {date} ends at block {} but the next day of the batch starts at {next_day_first_block:?}",
                            boundary.end_block
                        );
                    }
                    let delta = ckbadger_store::dao_snapshot::DaoSnapshotDelta {
                        active_capacity: stats
                            .dao_daily_active_delta
                            .get(date)
                            .copied()
                            .unwrap_or(0),
                        protocol_capacity: stats
                            .dao_daily_protocol_delta
                            .get(date)
                            .copied()
                            .unwrap_or(0),
                        gross_deposits: stats
                            .dao_daily_gross_deposit_delta
                            .get(date)
                            .copied()
                            .unwrap_or(0),
                        deposits: stats
                            .dao_daily_new_deposits_delta
                            .get(date)
                            .copied()
                            .unwrap_or(0),
                        withdrawals: stats
                            .dao_daily_withdrawals_delta
                            .get(date)
                            .copied()
                            .unwrap_or(0),
                        active_deposits: stats
                            .dao_daily_unique_depositors_delta
                            .get(date)
                            .copied()
                            .unwrap_or(0),
                        cumulative_depositors: stats
                            .dao_daily_cumulative_depositors_delta
                            .get(date)
                            .copied()
                            .unwrap_or(0),
                        miner_secondary: stats
                            .daily_secondary_miner_delta
                            .get(date)
                            .copied()
                            .unwrap_or(0),
                    };

                    // Compute unique depositor addresses for this day.
                    // Merge depositors from previous batches (already in store) with
                    // current batch depositors to get the full daily unique count.
                    let daily_depositor_addresses = {
                        let batch_blocks = stats.dao_block_numbers_by_date.get(date);
                        let first_batch_block = stats
                            .dao_block_numbers_by_date
                            .values()
                            .flat_map(|blocks| blocks.iter())
                            .min()
                            .copied()
                            .ok_or_else(|| {
                                anyhow!("missing DAO batch block while snapshotting {date}")
                            })?;
                        // Find earlier blocks on the same date from the store.
                        let mut all_blocks_on_date: Vec<i64> = Vec::new();
                        if let Some(blocks) = batch_blocks {
                            if !blocks.is_empty() {
                                // Scan backwards for blocks on the same date before this batch
                                let mut check_block = first_batch_block - 1;
                                while check_block >= 0 {
                                    let hdr = self.writer.store().get_block_header(check_block)?
                                        .ok_or_else(|| anyhow!(
                                            "missing block header {} while collecting DAO depositors for date {}",
                                            check_block,
                                            date
                                        ))?;
                                    let hdr_date = ckbadger_common::stats_bucket::stats_day(
                                        hdr.chain_time_ms,
                                    )?;
                                    if hdr_date == *date {
                                        all_blocks_on_date.push(check_block);
                                        check_block -= 1;
                                    } else {
                                        break;
                                    }
                                }
                            }
                        }
                        // Get depositors from earlier blocks via store scan
                        let mut depositors = if all_blocks_on_date.is_empty() {
                            std::collections::HashSet::new()
                        } else {
                            self.writer
                                .store()
                                .collect_depositor_lock_hashes_for_blocks(&all_blocks_on_date)?
                        };
                        // Merge with current batch depositors
                        if let Some(batch_set) = stats.dao_daily_depositing_addresses.get(date) {
                            depositors.extend(batch_set.iter().cloned());
                        }
                        depositors.len()
                    };

                    let dao_bytes = stats
                        .daily_dao_fields
                        .get(date)
                        .ok_or_else(|| anyhow!("missing DAO field for snapshot date {}", date))?;
                    let chain_time_ms =
                        *stats.daily_dao_end_chain_time_ms.get(date).ok_or_else(|| {
                            anyhow!("missing end-header chain time for DAO snapshot date {date}")
                        })?;
                    let ar = DaoParser::extract_ar_from_dao_field(dao_bytes).ok_or_else(|| {
                        anyhow!(
                            "invalid DAO AR field for snapshot date {}: dao_len={}",
                            date,
                            dao_bytes.len()
                        )
                    })?;
                    let end_block = boundary.end_block;
                    let compensation = self
                        .writer
                        .store()
                        .compute_dao_compensation_breakdown_at_with_staged(
                            end_block,
                            ar,
                            staged_dao_entries,
                            staged_dao_completions,
                        )
                        .with_context(|| {
                            format!("exact DAO lifecycle on {date} at block {end_block}")
                        })?;
                    let snapshot = ckbadger_store::dao_snapshot::reduce_dao_daily_snapshot(
                        previous.as_ref(),
                        delta,
                        ckbadger_store::dao_snapshot::DaoSnapshotObservation {
                            kind: ckbadger_store::dao_snapshot::DaoObservationKind::SealedDay,
                            date: *date,
                            block_number: end_block,
                            chain_time_ms,
                            dao_field: dao_bytes,
                            daily_depositor_addresses: i64::try_from(daily_depositor_addresses)
                                .context("DAO daily depositor address count exceeds i64")?,
                            compensation,
                        },
                    )
                    .with_context(|| format!("live DAO snapshot on {date}"))?;
                    let key = ckbadger_store::keys::encode_stats_key(
                        ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
                        date.format("%Y%m%d").to_string().as_bytes(),
                    );
                    batch
                        .at(sealer)
                        .put_stats(&key, &bincode::serialize(&snapshot)?);
                    previous = Some(snapshot);
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No transaction of a hand-built activity view carries a DAS action.
    static NO_DAS_ACTIONS: std::sync::LazyLock<HashMap<[u8; 32], String>> =
        std::sync::LazyLock::new(HashMap::new);

    #[test]
    fn bulk_completion_rate_has_no_fabricated_zero_without_duration() {
        assert_eq!(Indexer::bulk_completion_blocks_per_second(100, None), None);
        assert_eq!(
            Indexer::bulk_completion_blocks_per_second(100, Some(0)),
            None
        );
        assert_eq!(
            Indexer::bulk_completion_blocks_per_second(100, Some(20)),
            Some(5.0)
        );
    }
    use ckbadger_store::keys;
    use ckbadger_store::LiveCellInfo;
    use std::sync::Arc;

    use crate::parser::block::ParsedBlock;
    use crate::parser::cell::ParsedCell;

    fn dummy_live_cell_info() -> LiveCellInfo {
        LiveCellInfo {
            capacity: 1,
            lock_code_hash: [2u8; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        }
    }

    fn dummy_positioned_cell_info() -> PositionedCellInfo {
        PositionedCellInfo::new(dummy_live_cell_info(), 1)
    }

    fn summary_test_parsed_cell(type_code_hash: Option<Vec<u8>>, data_size: i32) -> ParsedCell {
        ParsedCell {
            capacity: 100_000_000,
            lock_code_hash: vec![0x10; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            lock_script_hash: vec![0x11; 32],
            type_script_hash: type_code_hash.as_ref().map(|_| vec![0x12; 32]),
            // a type script is a pair: by type, as the DAO's is registered
            type_hash_type: type_code_hash.as_ref().map(|_| 1),
            type_code_hash,
            type_args: None,
            data_hash: [0x13; 32],
            data_size,
            data: vec![0x14; usize::try_from(data_size).unwrap()],
        }
    }

    #[test]
    fn live_batch_summary_uses_resolved_transitions_without_scanning_store_cells() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let tx0_hash = [0x21; 32];
        let tx1_hash = [0x22; 32];
        let plain = summary_test_parsed_cell(None, 0);
        let dao = summary_test_parsed_cell(
            Some(crate::rpc::parse_hex_to_bytes(
                crate::parser::dao::DAO_CODE_HASH,
            )),
            8,
        );
        let unknown_typed = summary_test_parsed_cell(Some(vec![0x99; 32]), 4);
        let replacement_plain = summary_test_parsed_cell(None, 0);

        let mut tx0 = dummy_tx_data(
            tx0_hash,
            true,
            vec![],
            vec![plain.clone(), dao, unknown_typed],
            vec![],
        );
        tx0.tx_index = 0;
        let mut tx1 = dummy_tx_data(
            tx1_hash,
            false,
            vec![crate::parser::transaction::ParsedInput {
                previous_tx_hash: tx0_hash,
                previous_output_index: 0,
                since: 0,
            }],
            vec![replacement_plain],
            vec![],
        );
        tx1.tx_index = 1;

        let block = ParsedBlock {
            number: 0,
            hash: vec![0x42; 32],
            parent_hash: vec![0; 32],
            timestamp: DateTime::<Utc>::from_timestamp(1_700_000_000, 0).unwrap(),
            version: 0,
            compact_target: 0,
            transactions_count: 2,
            proposals_count: 0,
            uncles_count: 0,
            epoch_number: 0,
            epoch_index: 0,
            epoch_length: 1,
            dao: [0; 32],
            nonce: vec![0; 16],
            extra_hash: vec![0; 32],
            proposals_hash: vec![0; 32],
            transactions_root: vec![0; 32],
            proposals: vec![],
            miner_lock_hash: None,
        };
        let consumed_plain = LiveCellInfo {
            capacity: plain.capacity,
            lock_code_hash: plain.lock_code_hash.as_slice().try_into().unwrap(),
            lock_hash_type: plain.lock_hash_type,
            lock_args: plain.lock_args,
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: Some(plain.data_hash),
        };
        let batch_cells = HashMap::from([(
            (tx0_hash.to_vec(), 0i16),
            PositionedCellInfo::new(consumed_plain, 0),
        )]);

        let snapshots = prepare_live_cell_summary_snapshots(
            &store,
            &[block],
            &[tx0, tx1],
            &HashMap::new(),
            &batch_cells,
        )
        .unwrap();

        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].live_cells().unwrap(), 3);
        assert_eq!(snapshots[0].dao, 1);
        assert_eq!(snapshots[0].typed_non_dao, 1);
        assert_eq!(snapshots[0].plain, 1);
        assert_eq!(snapshots[0].data_bearing, 2);
        assert_eq!(store.get_live_cell_summary().unwrap(), None);
    }

    fn dummy_tx_index_entry() -> ckbadger_store::types::TxIndexEntry {
        ckbadger_store::types::TxIndexEntry {
            tx_hash: [0u8; 32],
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: 1,
            fee: 1,
            tx_size: 1,
            cycles: None,
            semantic_tags: 0,
        }
    }

    #[test]
    fn test_resolve_live_dotbit_account_id_for_consume_skips_outpoint_fallback_when_metadata_is_not_dotbit(
    ) {
        let key = (vec![0x11; 32], 0i16);
        let mut live_info = dummy_live_cell_info();
        live_info.type_code_hash = Some(
            crate::rpc::parse_hex_to_bytes(crate::parser::dao::DAO_CODE_HASH)
                .try_into()
                .unwrap(),
        );
        live_info.type_hash_type = Some(1);
        live_info.type_args = Some(Vec::new());
        let info = PositionedCellInfo::new(live_info, 1);

        let mut input_cell_info = HashMap::new();
        input_cell_info.insert(key.clone(), info);

        let mut dotbit_map = HashMap::new();
        dotbit_map.insert(key.clone(), vec![0x22; 20]);

        let resolved = resolve_live_dotbit_account_id_for_consume(
            &key,
            &input_cell_info,
            &HashMap::new(),
            &dotbit_map,
        );

        assert!(
            resolved.is_none(),
            "live sync must not consume dotbit from stale outpoint index when metadata resolves to a non-dotbit cell"
        );
    }

    #[test]
    fn test_resolve_live_dotbit_account_id_for_consume_uses_outpoint_fallback_when_metadata_is_missing(
    ) {
        let key = (vec![0x33; 32], 1i16);
        let expected_account_id = vec![0x44; 20];
        let mut dotbit_map = HashMap::new();
        dotbit_map.insert(key.clone(), expected_account_id.clone());

        let resolved = resolve_live_dotbit_account_id_for_consume(
            &key,
            &HashMap::new(),
            &HashMap::new(),
            &dotbit_map,
        );

        assert_eq!(resolved, Some(expected_account_id));
    }

    #[test]
    fn test_collect_missing_input_outpoints_dedups_and_skips_resolved() {
        let input_outpoints = vec![
            (vec![0xAA; 32], 0),
            (vec![0xAA; 32], 0),
            (vec![0xBB; 32], 1),
            (vec![0xCC; 32], 2),
        ];
        let mut resolved = HashMap::new();
        resolved.insert((vec![0xBB; 32], 1), dummy_positioned_cell_info());
        let mut same_batch = HashMap::new();
        same_batch.insert((vec![0xCC; 32], 2), ());

        let missing = collect_missing_input_outpoints(&input_outpoints, &resolved, &same_batch);
        assert_eq!(missing, vec![(vec![0xAA; 32], 0)]);
    }

    #[test]
    fn test_build_activity_input_views_errors_when_input_cell_is_missing() {
        let previous_tx_hash = [0x44; 32];
        let tx = dummy_tx_data(
            [0x11; 32],
            false,
            vec![crate::parser::transaction::ParsedInput {
                previous_tx_hash,
                previous_output_index: 2,
                since: 0,
            }],
            vec![],
            vec![],
        );

        let empty_cell_info = HashMap::new();
        let empty_batch_info = HashMap::new();
        let empty_dao_outpoints = HashSet::new();
        let empty_dao_comp = HashMap::new();
        let empty_dotbit = HashMap::new();
        let empty_dotcell = HashMap::new();
        let script_hashes = crate::sync::types::derive_input_script_hashes(
            [&tx],
            &empty_cell_info,
            &empty_batch_info,
        );
        let err = match build_activity_input_views(
            &tx,
            99,
            ActivityInputIndexes {
                cell_info: &empty_cell_info,
                batch_cell_info: &empty_batch_info,
                script_hashes: &script_hashes,
                dao_withdraw_outpoints: &empty_dao_outpoints,
                dao_compensations: &empty_dao_comp,
                dotbit_ids: &empty_dotbit,
                dotbit_unindexed: &HashSet::new(),
                bit_cell_identity_ids: &empty_dotbit,
                dotcell_inputs: &empty_dotcell,
                das_actions: &NO_DAS_ACTIONS,
            },
        ) {
            Ok(_) => panic!("missing input cell info should fail fast"),
            Err(err) => err,
        };
        assert!(err
            .to_string()
            .contains("missing input cell info while building activities"));
        assert!(err.to_string().contains("block=99"));
    }

    #[test]
    fn test_build_activity_input_views_uses_batch_fallback_cell_info() {
        let previous_tx_hash = [0x55; 32];
        let tx = dummy_tx_data(
            [0x22; 32],
            false,
            vec![crate::parser::transaction::ParsedInput {
                previous_tx_hash,
                previous_output_index: 3,
                since: 0,
            }],
            vec![],
            vec![],
        );

        let mut info = dummy_live_cell_info();
        info.capacity = 123;
        info.data_size = 16;
        info.lock_args = vec![0xAB; 20];

        let mut batch_cell_infos = HashMap::new();
        batch_cell_infos.insert(
            (previous_tx_hash.to_vec(), 3),
            PositionedCellInfo::new(info.clone(), 1),
        );

        let empty_cell_info = HashMap::new();
        let empty_dao_outpoints = HashSet::new();
        let empty_dao_comp = HashMap::new();
        let empty_dotbit = HashMap::new();
        let empty_dotcell = HashMap::new();
        let empty_dotbit_unindexed = HashSet::new();
        let script_hashes = crate::sync::types::derive_input_script_hashes(
            [&tx],
            &empty_cell_info,
            &batch_cell_infos,
        );
        let inputs = build_activity_input_views(
            &tx,
            100,
            ActivityInputIndexes {
                cell_info: &empty_cell_info,
                batch_cell_info: &batch_cell_infos,
                script_hashes: &script_hashes,
                dao_withdraw_outpoints: &empty_dao_outpoints,
                dao_compensations: &empty_dao_comp,
                dotbit_ids: &empty_dotbit,
                dotbit_unindexed: &empty_dotbit_unindexed,
                bit_cell_identity_ids: &empty_dotbit,
                dotcell_inputs: &empty_dotcell,
                das_actions: &NO_DAS_ACTIONS,
            },
        )
        .expect("input lookup should fall back to same-batch cell cache");
        assert_eq!(inputs.len(), 1);
        assert_eq!(inputs[0].capacity, info.capacity);
        assert_eq!(inputs[0].occupied_capacity, info.occupied_capacity());
        assert_eq!(inputs[0].lock_script_hash, info.lock_script_hash());
    }

    #[test]
    fn test_build_activity_input_views_marks_dao_withdraw_request_inputs() {
        let previous_tx_hash = [0x66; 32];
        let tx = dummy_tx_data(
            [0x33; 32],
            false,
            vec![crate::parser::transaction::ParsedInput {
                previous_tx_hash,
                previous_output_index: 1,
                since: 0,
            }],
            vec![],
            vec![],
        );

        let mut info = dummy_live_cell_info();
        info.type_code_hash = Some(
            crate::rpc::parse_hex_to_bytes(crate::parser::dao::DAO_CODE_HASH)
                .try_into()
                .unwrap(),
        );
        info.type_hash_type = Some(1);
        info.type_args = Some(Vec::new());
        let mut input_cell_info = HashMap::new();
        input_cell_info.insert(
            (previous_tx_hash.to_vec(), 1),
            PositionedCellInfo::new(info, 1),
        );

        // Populate dao_withdraw_outpoints with the withdraw request outpoint
        let mut dao_withdraw_outpoints = HashSet::new();
        dao_withdraw_outpoints.insert((previous_tx_hash.to_vec(), 1i16));

        // Populate dao_compensations with a test compensation value
        let mut dao_compensations = HashMap::new();
        dao_compensations.insert((previous_tx_hash.to_vec(), 1i16), 5_00000000i64);

        let empty_batch_info = HashMap::new();
        let empty_dotbit = HashMap::new();
        let empty_dotcell = HashMap::new();
        let empty_dotbit_unindexed = HashSet::new();
        let script_hashes = crate::sync::types::derive_input_script_hashes(
            [&tx],
            &input_cell_info,
            &empty_batch_info,
        );
        let inputs = build_activity_input_views(
            &tx,
            200,
            ActivityInputIndexes {
                cell_info: &input_cell_info,
                batch_cell_info: &empty_batch_info,
                script_hashes: &script_hashes,
                dao_withdraw_outpoints: &dao_withdraw_outpoints,
                dao_compensations: &dao_compensations,
                dotbit_ids: &empty_dotbit,
                dotbit_unindexed: &empty_dotbit_unindexed,
                bit_cell_identity_ids: &empty_dotbit,
                dotcell_inputs: &empty_dotcell,
                das_actions: &NO_DAS_ACTIONS,
            },
        )
        .unwrap();
        assert_eq!(inputs.len(), 1);
        assert!(inputs[0].is_dao_withdraw_request);
        assert_eq!(inputs[0].dao_compensation, Some(5_00000000));
    }

    #[test]
    fn test_build_activity_input_views_carries_legacy_bit_cell_identity_id() {
        let previous_tx_hash = [0x67; 32];
        let outpoint = (previous_tx_hash.to_vec(), 1_i16);
        let tx = dummy_tx_data(
            [0x34; 32],
            false,
            vec![crate::parser::transaction::ParsedInput {
                previous_tx_hash,
                previous_output_index: 1,
                since: 0,
            }],
            vec![],
            vec![],
        );
        let mut info = dummy_live_cell_info();
        info.type_code_hash = Some(
            crate::rpc::parse_hex_to_bytes(crate::parser::bit_cell::BIT_CELL_CODE_HASH_TESTNET)
                .try_into()
                .unwrap(),
        );
        info.type_hash_type = Some(1);
        info.type_args = Some(Vec::new());
        let mut input_cell_info = HashMap::new();
        input_cell_info.insert(outpoint.clone(), PositionedCellInfo::new(info, 1));
        let identity_id = vec![0x81; 32];
        let bit_cell_ids = HashMap::from([(outpoint, identity_id.clone())]);
        let empty_batch_info = HashMap::new();
        let empty_dao_outpoints = HashSet::new();
        let empty_dao_compensations = HashMap::new();
        let empty_dotbit_ids = HashMap::new();
        let empty_dotcell = HashMap::new();

        let empty_dotbit_unindexed = HashSet::new();
        let script_hashes = crate::sync::types::derive_input_script_hashes(
            [&tx],
            &input_cell_info,
            &empty_batch_info,
        );
        let inputs = build_activity_input_views(
            &tx,
            201,
            ActivityInputIndexes {
                cell_info: &input_cell_info,
                batch_cell_info: &empty_batch_info,
                script_hashes: &script_hashes,
                dao_withdraw_outpoints: &empty_dao_outpoints,
                dao_compensations: &empty_dao_compensations,
                dotbit_ids: &empty_dotbit_ids,
                dotbit_unindexed: &empty_dotbit_unindexed,
                bit_cell_identity_ids: &bit_cell_ids,
                dotcell_inputs: &empty_dotcell,
                das_actions: &NO_DAS_ACTIONS,
            },
        )
        .unwrap();

        assert_eq!(inputs.len(), 1);
        assert_eq!(inputs[0].bit_cell_identity_id, Some(identity_id.as_slice()));
        assert!(inputs[0].data.is_empty());
    }

    // ── `.bit` AccountCell: live vs bulk activity parity ──────────────────

    /// One `.bit` AccountCell side of the parity fixtures. Mainnet layout:
    /// empty type args, the account id only in `data[32..52]`.
    struct DotbitParityCell {
        owner: [u8; 32],
        data: Vec<u8>,
        /// The account the cell was indexed under; `None` for a cell creation
        /// did not index (the DAS root AccountCell).
        account_id: Option<[u8; 20]>,
    }

    const DOTBIT_PARITY_PREV_TX: [u8; 32] = [0x5A; 32];
    const DOTBIT_PARITY_TX: [u8; 32] = [0x5B; 32];
    const DOTBIT_PARITY_LOCK_CODE_HASH: [u8; 32] = [0x10; 32];

    fn dotbit_account_code_hash() -> Vec<u8> {
        crate::rpc::parse_hex_to_bytes(crate::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID)
    }

    /// A parity cell's `owner` bytes are its lock args; its address is the
    /// derived lock script hash, on both paths.
    fn dotbit_parity_lock_hash(owner: &[u8; 32]) -> Vec<u8> {
        crate::parser::ScriptParser::compute_script_hash_raw(
            &DOTBIT_PARITY_LOCK_CODE_HASH,
            1,
            owner,
        )
    }

    /// The AccountCell type script (`type`, empty args) hash, on both paths.
    fn dotbit_parity_type_script_hash() -> Vec<u8> {
        crate::parser::ScriptParser::compute_script_hash_raw(&dotbit_account_code_hash(), 1, &[])
    }

    /// The live activity builder over one tx consuming `input` and creating
    /// `output`, with the consume pass's resolution of the input handed over.
    fn live_dotbit_parity_actions(
        input: &DotbitParityCell,
        output: &DotbitParityCell,
    ) -> Result<Vec<crate::db::writer::activities::BuiltTxActions>> {
        let key = (DOTBIT_PARITY_PREV_TX.to_vec(), 0i16);
        let mut info = dummy_live_cell_info();
        info.capacity = 300_00000000;
        info.lock_args = input.owner.to_vec();
        info.lock_code_hash = DOTBIT_PARITY_LOCK_CODE_HASH;
        info.type_code_hash = Some(dotbit_account_code_hash().try_into().unwrap());
        info.type_hash_type = Some(1);
        info.type_args = Some(Vec::new());
        info.data_size = i32::try_from(input.data.len()).unwrap();
        let cell_info = HashMap::from([(key.clone(), PositionedCellInfo::new(info, 1))]);
        let dotbit_ids: HashMap<(Vec<u8>, i16), Vec<u8>> = input
            .account_id
            .map(|id| HashMap::from([(key.clone(), id.to_vec())]))
            .unwrap_or_default();
        let dotbit_unindexed: HashSet<(Vec<u8>, i16)> = if input.account_id.is_none() {
            HashSet::from([key.clone()])
        } else {
            HashSet::new()
        };

        let output_cell = ParsedCell {
            capacity: 300_00000000,
            lock_code_hash: DOTBIT_PARITY_LOCK_CODE_HASH.to_vec(),
            lock_hash_type: 1,
            lock_args: output.owner.to_vec(),
            lock_script_hash: dotbit_parity_lock_hash(&output.owner),
            type_script_hash: Some(dotbit_parity_type_script_hash()),
            type_code_hash: Some(dotbit_account_code_hash()),
            type_hash_type: Some(1),
            type_args: Some(Vec::new()),
            data_hash: [0x13; 32],
            data_size: i32::try_from(output.data.len()).unwrap(),
            data: output.data.clone(),
        };
        let tx = dummy_tx_data(
            DOTBIT_PARITY_TX,
            false,
            vec![crate::parser::transaction::ParsedInput {
                previous_tx_hash: DOTBIT_PARITY_PREV_TX,
                previous_output_index: 0,
                since: 0,
            }],
            vec![output_cell],
            vec![],
        );
        let empty_cell_info = HashMap::new();
        let empty_dao_outpoints = HashSet::new();
        let empty_dao_comp = HashMap::new();
        let empty_bit_cell = HashMap::new();
        let empty_dotcell = HashMap::new();
        let script_hashes =
            crate::sync::types::derive_input_script_hashes([&tx], &cell_info, &empty_cell_info);
        let view = build_live_activity_tx_view(
            &tx,
            5_867_661,
            &[0xA9; 32],
            1_700_000_000_000,
            ActivityInputIndexes {
                cell_info: &cell_info,
                batch_cell_info: &empty_cell_info,
                script_hashes: &script_hashes,
                dao_withdraw_outpoints: &empty_dao_outpoints,
                dao_compensations: &empty_dao_comp,
                dotbit_ids: &dotbit_ids,
                dotbit_unindexed: &dotbit_unindexed,
                bit_cell_identity_ids: &empty_bit_cell,
                dotcell_inputs: &empty_dotcell,
                das_actions: &NO_DAS_ACTIONS,
            },
        )?;
        crate::db::writer::activities::build_tx_actions_for_block_with_io(&[view], &[])
    }

    /// The bulk activity builder over the same tx, with the input's protocol
    /// facts as the live-cell owner carries them from the cell's creation.
    fn bulk_dotbit_parity_actions(
        input: &DotbitParityCell,
        output: &DotbitParityCell,
    ) -> Result<Vec<crate::db::writer::activities::BuiltTxActions>> {
        use crate::sync::bulk_build::facts::{
            CellFacts, CellProtocolFacts, CellSemanticTag, DotbitProtocolFacts, OutPointKey,
            ResolvedInputFacts, ResolvedTxFacts, TxFacts,
        };
        let interner = crate::sync::bulk_build::interner::IdentityInterner::default();
        let lock_code_hash = interner.intern_bytes(DOTBIT_PARITY_LOCK_CODE_HASH.to_vec());
        let type_code_hash = interner.intern_bytes(dotbit_account_code_hash());
        let type_args = interner.intern_bytes(Vec::new());
        let type_script_hash = interner.intern_bytes(dotbit_parity_type_script_hash());
        let facts = |account_id: Option<[u8; 20]>| {
            account_id.map(|account_id| {
                CellProtocolFacts::Dotbit(DotbitProtocolFacts {
                    account_id,
                    account: Some("metastrike.bit".to_string()),
                    next_account_id: None,
                    expired_at: None,
                    registered_at: None,
                    status: None,
                })
            })
        };
        let resolved_input = ResolvedInputFacts {
            outpoint: OutPointKey::new(DOTBIT_PARITY_PREV_TX, 0),
            created_at_block: 1,
            created_by_block_dao_ar: 0,
            capacity: 300_00000000,
            occupied_capacity: 200_00000000,
            udt_amount: None,
            lock_script_hash_id: interner.intern_bytes(dotbit_parity_lock_hash(&input.owner)),
            lock_code_hash_id: lock_code_hash,
            lock_hash_type: 1,
            lock_args_id: interner.intern_bytes(input.owner.to_vec()),
            type_script_hash_id: Some(type_script_hash),
            type_code_hash_id: Some(type_code_hash),
            type_hash_type: Some(1),
            type_args_id: Some(type_args),
            data_size: i32::try_from(input.data.len()).unwrap(),
            data_hash: None,
            semantic_tag: CellSemanticTag::Dotbit,
            dao_state: None,
            dao_compensation_ars: None,
            protocol_facts: facts(input.account_id),
        };
        let output_cell = CellFacts {
            outpoint: OutPointKey::new(DOTBIT_PARITY_TX, 0),
            created_at_block: 5_867_661,
            created_by_block_dao_ar: 0,
            capacity: 300_00000000,
            lock_script_hash_id: interner.intern_bytes(dotbit_parity_lock_hash(&output.owner)),
            lock_code_hash_id: lock_code_hash,
            lock_hash_type: 1,
            lock_args_id: interner.intern_bytes(output.owner.to_vec()),
            type_script_hash_id: Some(type_script_hash),
            type_code_hash_id: Some(type_code_hash),
            type_hash_type: Some(1),
            type_args_id: Some(type_args),
            occupied_capacity: 200_00000000,
            data_size: i32::try_from(output.data.len()).unwrap(),
            data: output.data.clone(),
            data_hash: Some([0x13; 32]),
            udt_amount: None,
            semantic_tag: CellSemanticTag::Dotbit,
            dao_state: None,
            protocol_facts: facts(output.account_id),
        };
        let tx = TxFacts {
            hash: DOTBIT_PARITY_TX,
            block_number: 5_867_661,
            block_hash: [0xA9; 32],
            timestamp_ms: 1_700_000_000_000,
            chain_time_ms: 1_700_000_000_000,
            tx_index: 0,
            ..TxFacts::default()
        };
        let resolved = ResolvedTxFacts {
            tx_hash: DOTBIT_PARITY_TX,
            block_number: 5_867_661,
            block_hash: [0xA9; 32],
            timestamp_ms: 1_700_000_000_000,
            chain_time_ms: 1_700_000_000_000,
            block_dao_ar: 0,
            tx_index: 0,
            dotbit_action: None,
            resolved_inputs: vec![resolved_input],
            cells: vec![output_cell].into(),
        };
        crate::sync::bulk_build::build_tx_actions_list_for_bulk(
            &[tx],
            &[resolved],
            &interner.snapshot_for_reads(),
            &[],
        )
    }

    fn dotbit_item_deltas(
        built: &[crate::db::writer::activities::BuiltTxActions],
    ) -> Vec<(ParticipantId, Vec<ckbadger_store::types::ItemDelta>)> {
        assert_eq!(built.len(), 1);
        let mut deltas: Vec<_> = built[0]
            .actions
            .participants
            .iter()
            .map(|p| {
                (
                    p.id,
                    p.item_deltas
                        .iter()
                        .filter(|d| {
                            d.kind
                                == ckbadger_store::types::ItemKind::Identity(
                                    ckbadger_store::types::IdentityStandard::DotBit,
                                )
                        })
                        .cloned()
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        deltas.sort_by(|a, b| format!("{:?}", a.0).cmp(&format!("{:?}", b.0)));
        deltas
    }

    fn mainnet_account_cell(owner: [u8; 32]) -> DotbitParityCell {
        use crate::parser::dotbit::fixtures::{MAINNET_ACCOUNT_CELL_DATA, MAINNET_ACCOUNT_CELL_ID};
        DotbitParityCell {
            owner,
            data: crate::rpc::parse_hex_to_bytes(MAINNET_ACCOUNT_CELL_DATA),
            account_id: Some(
                crate::rpc::parse_hex_to_bytes(MAINNET_ACCOUNT_CELL_ID)
                    .try_into()
                    .unwrap(),
            ),
        }
    }

    /// The same owner consumes and re-creates a real mainnet AccountCell (an
    /// in-place update). Bulk and live must both net it to zero: input −1
    /// cancels output +1. Bulk used to hand the input over with no id at all,
    /// so the update read as a mint.
    #[test]
    fn dotbit_in_place_update_nets_zero_identically_in_bulk_and_live() {
        let owner = [0xA1; 32];
        let input = mainnet_account_cell(owner);
        let output = mainnet_account_cell(owner);

        let live = dotbit_item_deltas(&live_dotbit_parity_actions(&input, &output).unwrap());
        let bulk = dotbit_item_deltas(&bulk_dotbit_parity_actions(&input, &output).unwrap());

        assert_eq!(
            bulk, live,
            "bulk and live .bit item deltas must be identical"
        );
        assert!(
            live.iter().all(|(_, deltas)| deltas.is_empty()),
            "an in-place update moves no .bit identity: {live:?}"
        );
    }

    /// A transfer of the same AccountCell moves the identity from one owner to
    /// the other, identically on both paths.
    #[test]
    fn dotbit_transfer_moves_identity_identically_in_bulk_and_live() {
        let input = mainnet_account_cell([0xA1; 32]);
        let output = mainnet_account_cell([0xA2; 32]);

        let live = dotbit_item_deltas(&live_dotbit_parity_actions(&input, &output).unwrap());
        let bulk = dotbit_item_deltas(&bulk_dotbit_parity_actions(&input, &output).unwrap());

        assert_eq!(bulk, live);
        let moved: Vec<_> = live.iter().filter(|(_, d)| !d.is_empty()).collect();
        assert_eq!(moved.len(), 2, "sender −1 and recipient +1: {live:?}");
    }

    /// The DAS root AccountCell (all-zero id; 15 re-creations on mainnet) is
    /// never an account: consumed with no id (live: its unindexed marker;
    /// bulk: no protocol facts) and re-created as a root, it moves nothing on
    /// either path.
    #[test]
    fn dotbit_root_account_cell_moves_nothing_in_bulk_and_live() {
        use crate::parser::dotbit::fixtures::MAINNET_ROOT_ACCOUNT_CELL_DATA;
        let root = |owner| DotbitParityCell {
            owner,
            data: crate::rpc::parse_hex_to_bytes(MAINNET_ROOT_ACCOUNT_CELL_DATA),
            account_id: None,
        };
        let input = root([0xA3; 32]);
        let output = root([0xA3; 32]);

        let live = dotbit_item_deltas(&live_dotbit_parity_actions(&input, &output).unwrap());
        let bulk = dotbit_item_deltas(&bulk_dotbit_parity_actions(&input, &output).unwrap());

        assert_eq!(bulk, live);
        assert!(live.iter().all(|(_, deltas)| deltas.is_empty()), "{live:?}");
    }

    /// ID-X-N1: the DAS root AccountCell (all-zero id, `expired_at` =
    /// u64::MAX; 15 re-creations on mainnet) is ring infrastructure, not an
    /// account. Both sync paths skip it and say so at debug; a cell whose
    /// data genuinely names no account still warns.
    #[test]
    fn das_root_account_cell_logs_at_debug_and_short_account_data_still_warns() {
        use crate::label_import::test_log_capture::capture_logs;
        use crate::sync::bulk_build::facts::{parse_protocol_facts, CellSemanticTag};
        // The root's molecule-free cell data, built here: witness hash (32),
        // all-zero id (20), next = 0xff…ff (20), expired_at = u64::MAX (8).
        let mut root = vec![0x5Au8; 32];
        root.extend_from_slice(&[0u8; 20]);
        root.extend_from_slice(&[0xFF; 20]);
        root.extend_from_slice(&u64::MAX.to_le_bytes());
        assert!(crate::parser::dotbit::DotbitParser::is_das_root_account_cell(&root));
        let real_root = crate::rpc::parse_hex_to_bytes(
            crate::parser::dotbit::fixtures::MAINNET_ROOT_ACCOUNT_CELL_DATA,
        );
        assert!(crate::parser::dotbit::DotbitParser::is_das_root_account_cell(&real_root));
        let short = vec![0x11u8; 40];
        assert!(!crate::parser::dotbit::DotbitParser::is_das_root_account_cell(&short));

        let tx_with = |data: &[u8]| crate::rpc::TransactionView {
            hash: format!("0x{}", hex::encode(DOTBIT_PARITY_TX)),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![crate::rpc::CellOutput {
                capacity: "0x6fc23ac00".to_string(),
                lock: crate::rpc::Script {
                    code_hash: format!("0x{}", "10".repeat(32)),
                    hash_type: "type".to_string(),
                    args: "0x".to_string(),
                },
                type_: Some(crate::rpc::Script {
                    code_hash: crate::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID.to_string(),
                    hash_type: "type".to_string(),
                    args: "0x".to_string(),
                }),
            }],
            outputs_data: vec![format!("0x{}", hex::encode(data))],
            witnesses: vec![],
        };
        let parsed_with = |data: &[u8]| crate::parser::cell::ParsedCell {
            capacity: 300_00000000,
            lock_code_hash: DOTBIT_PARITY_LOCK_CODE_HASH.to_vec(),
            lock_hash_type: 1,
            lock_args: Vec::new(),
            lock_script_hash: vec![0xA1; 32],
            type_code_hash: Some(dotbit_account_code_hash()),
            type_hash_type: Some(1),
            type_args: Some(Vec::new()),
            type_script_hash: Some(dotbit_parity_type_script_hash()),
            data_hash: [0x13; 32],
            data_size: i32::try_from(data.len()).unwrap(),
            data: data.to_vec(),
        };
        let both_paths = |data: &[u8]| {
            let live = crate::parser::DotbitParser::parse_account_outputs(&tx_with(data)).unwrap();
            assert_eq!(live.unindexed_output_indices, vec![0]);
            let bulk = parse_protocol_facts(
                &parsed_with(data),
                CellSemanticTag::Dotbit,
                &crate::parser::dotbit::DotbitWitnessBundle::default(),
                None,
                &DOTBIT_PARITY_TX,
                0,
            )
            .unwrap();
            assert!(bulk.is_none());
        };

        let (_, warnings) = capture_logs(tracing::Level::WARN, || both_paths(&root));
        assert!(
            warnings.is_empty(),
            "the DAS root must not warn: {warnings}"
        );
        let (_, debug) = capture_logs(tracing::Level::DEBUG, || both_paths(&root));
        assert_eq!(
            debug
                .matches("DAS root AccountCell, not an account")
                .count(),
            2,
            "live and bulk each say what the cell is: {debug}"
        );

        let (_, warnings) = capture_logs(tracing::Level::WARN, || both_paths(&short));
        assert_eq!(
            warnings.matches("unparseable DotBit AccountCell").count(),
            2,
            "a genuine parse failure warns on both paths: {warnings}"
        );
    }

    /// Round-2 review #3: an AccountCell whose DAS witness lacks its name was
    /// counted +1 when created (the activity builder reads the id from data)
    /// but recorded as never an account, so its consumption counted nothing.
    /// Both partitions now index it, so creation and consumption move the same
    /// identity on both sync paths.
    #[test]
    fn nameless_dotbit_account_is_an_identity_on_both_sides_in_bulk_and_live() {
        use crate::parser::dotbit::fixtures::MAINNET_ACCOUNT_CELL_DATA;
        use crate::sync::bulk_build::facts::{
            parse_protocol_facts, CellProtocolFacts, CellSemanticTag,
        };
        let data_hex = MAINNET_ACCOUNT_CELL_DATA;
        let type_script = crate::rpc::Script {
            code_hash: crate::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID.to_string(),
            hash_type: "type".to_string(),
            args: "0x".to_string(),
        };
        let lock = crate::rpc::Script {
            code_hash: format!("0x{}", "10".repeat(32)),
            hash_type: "type".to_string(),
            args: "0x".to_string(),
        };
        let tx = crate::rpc::TransactionView {
            hash: format!("0x{}", hex::encode(DOTBIT_PARITY_TX)),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![crate::rpc::CellOutput {
                capacity: "0x6fc23ac00".to_string(),
                lock,
                type_: Some(type_script),
            }],
            outputs_data: vec![data_hex.to_string()],
            // No DAS witness: the name is unknown.
            witnesses: vec![],
        };

        // Live: the partition indexes it, so CF_DOTBIT_OUTPOINT carries its id.
        let live = crate::parser::DotbitParser::parse_account_outputs(&tx).unwrap();
        assert!(live.unindexed_output_indices.is_empty(), "{live:?}");
        assert_eq!(live.accounts.len(), 1);
        let live_id: [u8; 20] = live.accounts[0]
            .account
            .account_id
            .clone()
            .try_into()
            .unwrap();

        // Bulk: the cell's protocol facts carry the same id.
        let parsed = crate::parser::cell::ParsedCell {
            capacity: 300_00000000,
            lock_code_hash: DOTBIT_PARITY_LOCK_CODE_HASH.to_vec(),
            lock_hash_type: 1,
            lock_args: Vec::new(),
            lock_script_hash: vec![0xA1; 32],
            type_code_hash: Some(dotbit_account_code_hash()),
            type_hash_type: Some(1),
            type_args: Some(Vec::new()),
            type_script_hash: Some(dotbit_parity_type_script_hash()),
            data_hash: [0x13; 32],
            data_size: 94,
            data: crate::rpc::parse_hex_to_bytes(data_hex),
        };
        let bulk_id = match parse_protocol_facts(
            &parsed,
            CellSemanticTag::Dotbit,
            &crate::parser::dotbit::DotbitWitnessBundle::default(),
            None,
            &DOTBIT_PARITY_TX,
            0,
        )
        .unwrap()
        {
            Some(CellProtocolFacts::Dotbit(dotbit)) => dotbit.account_id,
            other => panic!("bulk must index the nameless account: {other:?}"),
        };
        assert_eq!(bulk_id, live_id);

        // Consumed by its owner and handed to someone else: −1 / +1 on both
        // paths, with the id each path indexed at creation.
        let cell = |owner: [u8; 32], account_id: [u8; 20]| DotbitParityCell {
            owner,
            data: crate::rpc::parse_hex_to_bytes(data_hex),
            account_id: Some(account_id),
        };
        let live_deltas = dotbit_item_deltas(
            &live_dotbit_parity_actions(&cell([0xA1; 32], live_id), &cell([0xA2; 32], live_id))
                .unwrap(),
        );
        let bulk_deltas = dotbit_item_deltas(
            &bulk_dotbit_parity_actions(&cell([0xA1; 32], bulk_id), &cell([0xA2; 32], bulk_id))
                .unwrap(),
        );
        assert_eq!(bulk_deltas, live_deltas);
        let moved: Vec<_> = live_deltas.iter().filter(|(_, d)| !d.is_empty()).collect();
        assert_eq!(
            moved.len(),
            2,
            "sender −1 and recipient +1: {live_deltas:?}"
        );
    }

    /// A consumed AccountCell with neither its indexed id nor an unindexed
    /// marker is a lost index row: the live builder stops with the outpoint.
    #[test]
    fn live_dotbit_input_without_id_or_unindexed_marker_fails_fast() {
        let tx = dummy_tx_data(
            DOTBIT_PARITY_TX,
            false,
            vec![crate::parser::transaction::ParsedInput {
                previous_tx_hash: DOTBIT_PARITY_PREV_TX,
                previous_output_index: 0,
                since: 0,
            }],
            vec![],
            vec![],
        );
        let mut info = dummy_live_cell_info();
        info.type_code_hash = Some(dotbit_account_code_hash().try_into().unwrap());
        info.type_hash_type = Some(1);
        info.type_args = Some(Vec::new());
        let cell_info = HashMap::from([(
            (DOTBIT_PARITY_PREV_TX.to_vec(), 0i16),
            PositionedCellInfo::new(info, 1),
        )]);
        let empty_cell_info = HashMap::new();
        let empty_dao_outpoints = HashSet::new();
        let empty_dao_comp = HashMap::new();
        let empty_ids = HashMap::new();
        let empty_dotcell = HashMap::new();

        let script_hashes =
            crate::sync::types::derive_input_script_hashes([&tx], &cell_info, &empty_cell_info);
        let err = match build_activity_input_views(
            &tx,
            77,
            ActivityInputIndexes {
                cell_info: &cell_info,
                batch_cell_info: &empty_cell_info,
                script_hashes: &script_hashes,
                dao_withdraw_outpoints: &empty_dao_outpoints,
                dao_compensations: &empty_dao_comp,
                dotbit_ids: &empty_ids,
                dotbit_unindexed: &HashSet::new(),
                bit_cell_identity_ids: &empty_ids,
                dotcell_inputs: &empty_dotcell,
                das_actions: &NO_DAS_ACTIONS,
            },
        ) {
            Ok(_) => panic!("an unclassified consumed AccountCell must fail fast"),
            Err(err) => err.to_string(),
        };
        assert!(
            err.contains("neither an indexed account id nor an unindexed-outpoint marker"),
            "{err}"
        );
        assert!(err.contains("block=77"), "{err}");
        assert!(
            err.contains(&format!(
                "prev_outpoint=0x{}:0",
                hex::encode(DOTBIT_PARITY_PREV_TX)
            )),
            "{err}"
        );
    }

    /// Bulk: a consumed AccountCell whose facts are some other protocol's is
    /// corruption of the live-cell owner, never "no account".
    #[test]
    fn bulk_dotbit_input_with_foreign_protocol_facts_fails_fast() {
        let input = mainnet_account_cell([0xA1; 32]);
        let output = mainnet_account_cell([0xA1; 32]);
        let ok = bulk_dotbit_parity_actions(&input, &output);
        assert!(ok.is_ok());

        use crate::sync::bulk_build::facts::{
            CellProtocolFacts, CellSemanticTag, DidCkbProtocolFacts, OutPointKey,
            ResolvedInputFacts,
        };
        let interner = crate::sync::bulk_build::interner::IdentityInterner::default();
        let id = interner.intern_bytes(vec![0x01]);
        let foreign = ResolvedInputFacts {
            outpoint: OutPointKey::new(DOTBIT_PARITY_PREV_TX, 0),
            created_at_block: 1,
            created_by_block_dao_ar: 0,
            capacity: 1,
            occupied_capacity: 1,
            udt_amount: None,
            lock_script_hash_id: id,
            lock_code_hash_id: id,
            lock_hash_type: 1,
            lock_args_id: id,
            type_script_hash_id: None,
            type_code_hash_id: None,
            type_hash_type: None,
            type_args_id: None,
            data_size: 0,
            data_hash: None,
            semantic_tag: CellSemanticTag::Dotbit,
            dao_state: None,
            dao_compensation_ars: None,
            protocol_facts: Some(CellProtocolFacts::DidCkb(DidCkbProtocolFacts {
                did_id: vec![0x02; 20],
            })),
        };
        let err = crate::sync::bulk_build::bulk_input_dotbit_account_id(&foreign)
            .unwrap_err()
            .to_string();
        assert!(err.contains("non-.bit protocol facts"), "{err}");
        assert!(err.contains(&hex::encode(DOTBIT_PARITY_PREV_TX)), "{err}");
    }

    #[test]
    fn test_parse_udt_outputs_preserves_output_index() {
        let lock = crate::rpc::Script {
            code_hash: "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8"
                .to_string(),
            hash_type: "type".to_string(),
            args: "0x0102030405060708090a0b0c0d0e0f1011121314".to_string(),
        };
        let sudt_type = crate::rpc::Script {
            code_hash: crate::parser::udt::SUDT_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: "0xa92deeb134132d493d340f2cc4e7b62f930bcd037f0fb7f06b48f931f36f9fc2".to_string(),
        };
        let tx = crate::rpc::TransactionView {
            hash: format!("0x{}", "11".repeat(32)),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![
                crate::rpc::CellOutput {
                    capacity: "0x0".to_string(),
                    lock: lock.clone(),
                    type_: None,
                },
                crate::rpc::CellOutput {
                    capacity: "0x0".to_string(),
                    lock,
                    type_: Some(sudt_type),
                },
            ],
            outputs_data: vec![
                "0x".to_string(),
                "0x01000000000000000000000000000000".to_string(),
            ],
            witnesses: vec![],
        };

        let parsed = parse_udt_outputs(&tx).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].0, 1);
        assert_eq!(parsed[0].1.amount, 1);
    }

    /// resync fix round 2, B: an output whose type pair is no UDT is no UDT
    /// output, and nothing is looked up to say otherwise. (It replaces the
    /// test that the store fallback's lookup error propagated: the lookup is
    /// gone with the fallback.)
    #[test]
    fn test_parse_udt_outputs_reads_no_store_for_a_non_udt_pair() {
        let lock = crate::rpc::Script {
            code_hash: "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8"
                .to_string(),
            hash_type: "type".to_string(),
            args: "0x0102030405060708090a0b0c0d0e0f1011121314".to_string(),
        };
        let non_udt_type = crate::rpc::Script {
            code_hash: "0x1234".to_string(),
            hash_type: "type".to_string(),
            args: "0x56".to_string(),
        };
        let tx = crate::rpc::TransactionView {
            hash: format!("0x{}", "aa".repeat(32)),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![crate::rpc::CellOutput {
                capacity: "0x0".to_string(),
                lock,
                type_: Some(non_udt_type),
            }],
            outputs_data: vec!["0x".to_string()],
            witnesses: vec![],
        };

        assert!(parse_udt_outputs(&tx).unwrap().is_empty());
    }

    #[test]
    fn test_parse_udt_outputs_errors_on_outputs_data_length_mismatch() {
        let tx = crate::rpc::TransactionView {
            hash: format!("0x{}", "bb".repeat(32)),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![crate::rpc::CellOutput {
                capacity: "0x0".to_string(),
                lock: crate::rpc::Script {
                    code_hash: "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8"
                        .to_string(),
                    hash_type: "type".to_string(),
                    args: "0x0102030405060708090a0b0c0d0e0f1011121314".to_string(),
                },
                type_: None,
            }],
            outputs_data: vec![],
            witnesses: vec![],
        };

        let err = parse_udt_outputs(&tx).unwrap_err();
        assert!(err
            .to_string()
            .contains("transaction outputs mismatch while parsing UDT outputs"));
    }

    #[test]
    fn test_resolve_input_udt_info_returns_cache_hit_without_db_lookup() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store);
        let cache = DashMap::new();

        let tx_hash = vec![0xAA; 32];
        let output_index = 0i16;
        cache.insert(
            ([0xAA; 32], output_index),
            CachedUdtCellInfo {
                type_script_hash: vec![0x10; 32],
                type_code_hash: vec![0x20; 32],
                type_hash_type: 1,
                type_args: vec![0x30; 32],
                lock_script_hash: vec![0x40; 32],
                amount: 145_203,
                standard: "xudt_compatible".to_string(),
            },
        );

        // Cache entries are trusted — no DB round-trip needed.
        // During bulk sync, cached outputs from the same batch are guaranteed valid.
        let resolved = resolve_input_udt_info_from_live_cells(
            &writer,
            &cache,
            &[(tx_hash.clone(), output_index)],
            &InputScriptHashes::new(),
        )
        .unwrap();

        let entry = resolved
            .get(&(tx_hash, output_index))
            .expect("expected cache hit to be returned");
        assert_eq!(entry.0, vec![0x10; 32]); // type_script_hash
        assert_eq!(entry.5, 145_203); // amount
        assert_eq!(entry.6, "xudt_compatible"); // standard
    }

    #[test]
    fn test_resolve_input_udt_info_reads_live_cells_and_refreshes_cache() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let cache = DashMap::new();

        // A token's cell is a cell under a UDT pair. Re-pinned by lane
        // "token row and delta order" (A.3): the writer reads what a cell is
        // from its pair, by the amount rule's own test, and no longer from a
        // token row standing under its type script hash. The fixture's pair
        // was a made-up code hash by `type`, under which no sync writes a
        // token row; it is a pair of the registry's compatible list now, the
        // row's standard its own.
        let (type_code_hash, hash_type) = crate::parser::registry::a_compatible_pair_for_test();
        let tx_hash = vec![0x33; 32];
        let output_index = 0i16;

        let token = ckbadger_store::types::TokenInfo {
            type_code_hash: type_code_hash.to_vec(),
            hash_type,
            type_args: vec![0x44; 32],
            standard: "xudt_compatible".to_string(),
            name: None,
            symbol: None,
            decimals: None,
            max_supply: None,
            first_seen_block: 0,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: None,
            chain_metadata: None,
        };
        let live_cell = LiveCellInfo {
            capacity: 100_000_000,
            lock_code_hash: [0x66; 32],
            lock_hash_type: 1,
            lock_args: vec![0x77; 20],
            type_code_hash: Some(type_code_hash),
            type_hash_type: Some(i16::from(hash_type)),
            type_args: Some(vec![0x44; 32]),
            data_size: 16,
            udt_amount: Some(145_203),
            data_hash: None,
        };
        // The token is registered under the cell's own type script hash.
        let type_hash = live_cell.type_script_hash().unwrap().to_vec();
        store.put_token_direct(&type_hash, &token).unwrap();

        let mut batch = StoreBatch::new(&store);
        batch.put_cell(&tx_hash, output_index, &live_cell, 1);
        batch.commit().unwrap();

        // What pass 3 ships for this input.
        let input_script_hashes = InputScriptHashes::from([(
            (tx_hash.clone(), output_index),
            (live_cell.lock_script_hash(), live_cell.type_script_hash()),
        )]);
        let resolved = resolve_input_udt_info_from_live_cells(
            &writer,
            &cache,
            &[(tx_hash.clone(), output_index)],
            &input_script_hashes,
        )
        .unwrap();

        let entry = resolved
            .get(&(tx_hash.clone(), output_index))
            .expect("expected live UDT input to be resolved");
        assert_eq!(entry.0, type_hash);
        assert_eq!(entry.5, 145_203);
        // re-pinned on purpose (resync fix round 4, item 1): a compatible deployment's standard is
        // its own. (It is read from the cell's pair and held to the row's: lane "token row and
        // delta order", A.3; this line said "read from the row".)
        assert_eq!(entry.6, "xudt_compatible");
        assert!(cache.get(&([0x33; 32], output_index)).is_some());
    }

    #[test]
    fn test_collect_committed_proposal_ids_uses_first_10_bytes_and_skips_cellbase() {
        let tx1 = dummy_tx_data([0x11; 32], false, vec![], vec![], vec![]);
        let tx2 = dummy_tx_data([0x22; 32], false, vec![], vec![], vec![]);
        let tx3_cellbase = dummy_tx_data([0x33; 32], true, vec![], vec![], vec![]);

        let ids = collect_committed_proposal_ids(&[tx1, tx2, tx3_cellbase]);

        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0], "11111111111111111111");
        assert_eq!(ids[1], "22222222222222222222");
    }

    #[test]
    fn test_collect_committed_proposal_ids_deduplicates_identical_hashes() {
        let tx_a = dummy_tx_data([0x44; 32], false, vec![], vec![], vec![]);
        let tx_b = dummy_tx_data([0x44; 32], false, vec![], vec![], vec![]);

        let ids = collect_committed_proposal_ids(&[tx_a, tx_b]);

        assert_eq!(ids, vec!["44444444444444444444".to_string()]);
    }

    #[test]
    fn test_classify_unresolved_local_probe_marks_missing_everywhere() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store);

        let unresolved = vec![(vec![0x12; 32], 0i16)];
        let summary = classify_unresolved_local_probe(&writer, &unresolved, 5);

        assert_eq!(summary.sampled, 1);
        assert_eq!(summary.missing_everywhere, 1);
        assert_eq!(summary.tx_location_hits, 0);
        assert_eq!(summary.live_hits, 0);
        assert_eq!(summary.consumed_hits, 0);
        assert_eq!(summary.store_errors, 0);
    }

    #[test]
    fn test_classify_unresolved_local_probe_marks_tx_location_exists_without_cell() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let tx_hash = vec![0x34; 32];

        let mut batch = StoreBatch::new(&store);
        batch.put_tx_hash_map(&tx_hash, 42, 0);
        batch.put_tx_index(42, 0, &dummy_tx_index_entry());
        batch.commit().unwrap();

        let unresolved = vec![(tx_hash, 1i16)];
        let summary = classify_unresolved_local_probe(&writer, &unresolved, 5);

        assert_eq!(summary.sampled, 1);
        assert_eq!(summary.tx_location_hits, 1);
        assert_eq!(summary.missing_everywhere, 0);
        assert_eq!(summary.live_hits, 0);
        assert_eq!(summary.consumed_hits, 0);
        assert_eq!(summary.store_errors, 0);
    }

    #[test]
    fn test_should_abort_unresolved_retry_on_epoch_change() {
        assert!(!should_abort_unresolved_retry_on_epoch_change(10, 10));
        assert!(should_abort_unresolved_retry_on_epoch_change(10, 11));
    }

    fn dummy_tx_data(
        hash: [u8; 32],
        is_cellbase: bool,
        inputs: Vec<crate::parser::transaction::ParsedInput>,
        cells: Vec<crate::parser::cell::ParsedCell>,
        witnesses: Vec<String>,
    ) -> TxData {
        let inputs_count =
            i16::try_from(inputs.len()).expect("test helper inputs_count exceeds i16 range");
        let outputs_count =
            i16::try_from(cells.len()).expect("test helper outputs_count exceeds i16 range");
        TxData {
            hash,
            block_number: 0,
            tx_index: 0,
            inputs_count,
            outputs_count,
            is_cellbase,
            inputs,

            cells,
            witnesses,
            total_input_capacity: 0,
            total_output_capacity: 0,
            fee: 0,
            tx_size: 0,
            cycles: None,
            timestamp: Utc::now(),
            semantic_tags: 0,
        }
    }

    fn withdraw_consuming_tx(
        request_outpoint: ([u8; 32], i32),
        extra_inputs: Vec<crate::parser::transaction::ParsedInput>,
        total_input_capacity: i64,
        total_output_capacity: i64,
        parser_fee: i64,
    ) -> TxData {
        let mut inputs = vec![crate::parser::transaction::ParsedInput {
            previous_tx_hash: request_outpoint.0,
            previous_output_index: request_outpoint.1,
            since: 0,
        }];
        inputs.extend(extra_inputs);
        let mut tx = dummy_tx_data([0xd3; 32], false, inputs, vec![], vec![]);
        tx.total_input_capacity = total_input_capacity;
        tx.total_output_capacity = total_output_capacity;
        tx.fee = parser_fee;
        tx
    }

    #[test]
    fn test_correct_dao_withdrawal_fees_replaces_placeholder_zero() {
        let request = ([0xd2u8; 32], 0i32);
        let mut txs = vec![withdraw_consuming_tx(
            request,
            vec![],
            100_000_000_000,
            100_897_999_473,
            0,
        )];
        let outpoints: HashSet<(Vec<u8>, i16)> = [(request.0.to_vec(), 0i16)].into();
        let compensations: HashMap<(Vec<u8>, i16), i64> =
            [((request.0.to_vec(), 0i16), 8_98000000i64)].into();

        correct_dao_withdrawal_fees(&mut txs, &outpoints, &compensations).unwrap();
        assert_eq!(txs[0].fee, 527);
    }

    #[test]
    fn test_correct_dao_withdrawal_fees_recomputes_nonzero_parser_fee() {
        // Extra plain input keeps raw inputs >= outputs, so the parser
        // computed a NON-zero fee that undercounts compensation. The
        // criterion is the consumed withdraw-request outpoint, so the fee
        // must still be recomputed.
        let request = ([0xd2u8; 32], 0i32);
        let mut txs = vec![withdraw_consuming_tx(
            request,
            vec![crate::parser::transaction::ParsedInput {
                previous_tx_hash: [0xd1; 32],
                previous_output_index: 1,
                since: 0,
            }],
            280_000_000_000,
            279_898_000_000,
            1_02000000,
        )];
        let outpoints: HashSet<(Vec<u8>, i16)> = [(request.0.to_vec(), 0i16)].into();
        let compensations: HashMap<(Vec<u8>, i16), i64> =
            [((request.0.to_vec(), 0i16), 8_98000000i64)].into();

        correct_dao_withdrawal_fees(&mut txs, &outpoints, &compensations).unwrap();
        assert_eq!(txs[0].fee, 10_00000000);
    }

    #[test]
    fn test_correct_dao_withdrawal_fees_leaves_non_withdraw_txs_untouched() {
        // Phase-1 (withdraw request) and plain txs consume no
        // withdraw-request outpoint: the parser fee stands.
        let mut txs = vec![withdraw_consuming_tx(
            ([0xaa; 32], 0),
            vec![],
            1_000,
            900,
            100,
        )];
        let outpoints: HashSet<(Vec<u8>, i16)> = [(vec![0xd2u8; 32], 0i16)].into();
        let compensations: HashMap<(Vec<u8>, i16), i64> =
            [((vec![0xd2u8; 32], 0i16), 8_98000000i64)].into();

        correct_dao_withdrawal_fees(&mut txs, &outpoints, &compensations).unwrap();
        assert_eq!(txs[0].fee, 100);
    }

    #[test]
    fn test_correct_dao_withdrawal_fees_errors_on_missing_compensation() {
        let request = ([0xd2u8; 32], 0i32);
        let mut txs = vec![withdraw_consuming_tx(
            request,
            vec![],
            100_000_000_000,
            100_897_999_473,
            0,
        )];
        let outpoints: HashSet<(Vec<u8>, i16)> = [(request.0.to_vec(), 0i16)].into();
        let compensations: HashMap<(Vec<u8>, i16), i64> = HashMap::new();

        let err = correct_dao_withdrawal_fees(&mut txs, &outpoints, &compensations).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("missing pre-computed DAO compensation"));
        assert!(msg.contains(&hex::encode([0xd3u8; 32])));
        assert!(msg.contains(&hex::encode([0xd2u8; 32])));
    }

    #[test]
    fn test_correct_dao_withdrawal_fees_errors_on_negative_fee() {
        // Outputs exceed raw inputs + compensation: invariant violation must
        // fail fast instead of storing a bogus fee.
        let request = ([0xd2u8; 32], 0i32);
        let mut txs = vec![withdraw_consuming_tx(
            request,
            vec![],
            100_000_000_000,
            100_900_000_000,
            0,
        )];
        let outpoints: HashSet<(Vec<u8>, i16)> = [(request.0.to_vec(), 0i16)].into();
        let compensations: HashMap<(Vec<u8>, i16), i64> =
            [((request.0.to_vec(), 0i16), 8_98000000i64)].into();

        let err = correct_dao_withdrawal_fees(&mut txs, &outpoints, &compensations).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("negative fee after DAO compensation"));
        assert!(msg.contains(&hex::encode([0xd3u8; 32])));
    }

    #[test]
    fn test_load_latest_dao_daily_snapshot_propagates_deserialize_error() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let key = keys::encode_stats_key(keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT, b"20260101");
        store.put_cf(store.cf_stats_dao(), &key, b"broken").unwrap();

        let err = load_latest_dao_daily_snapshot(&store).unwrap_err();
        assert!(err.to_string().contains(
            "failed to get latest dao daily snapshot while building cumulative snapshot"
        ));
    }

    #[test]
    fn test_completed_dao_snapshot_boundaries_selects_prior_dates() {
        let first = chrono::NaiveDate::from_ymd_opt(2026, 7, 23).unwrap();
        let second = first + chrono::Duration::days(1);
        let latest = second + chrono::Duration::days(1);
        let mut stats = BatchStats::default();
        stats.dao_snapshot_dates.extend([latest, first, second]);
        stats
            .dao_block_numbers_by_date
            .insert(first, vec![100, 101]);
        stats
            .dao_block_numbers_by_date
            .insert(second, vec![102, 103]);
        stats.dao_block_numbers_by_date.insert(latest, vec![104]);

        assert_eq!(
            completed_dao_snapshot_boundaries(&stats).unwrap(),
            vec![
                DaoSnapshotBoundary {
                    date: first,
                    end_block: 101,
                },
                DaoSnapshotBoundary {
                    date: second,
                    end_block: 103,
                },
            ]
        );
    }

    #[test]
    fn test_completed_dao_snapshot_boundaries_require_end_block() {
        let completed = chrono::NaiveDate::from_ymd_opt(2026, 7, 24).unwrap();
        let latest = completed + chrono::Duration::days(1);
        let mut stats = BatchStats::default();
        stats.dao_snapshot_dates.extend([completed, latest]);
        stats.dao_block_numbers_by_date.insert(latest, vec![104]);

        let error = completed_dao_snapshot_boundaries(&stats).unwrap_err();
        assert!(error
            .to_string()
            .contains("missing end block for completed DAO snapshot date 2026-07-24"));
    }

    #[test]
    fn test_load_optional_index_from_store_propagates_error() {
        let mut cache: HashMap<Vec<u8>, Option<i32>> = HashMap::new();
        let err = load_optional_index_from_store(&mut cache, &[0xAA; 32], "test_index", || {
            Err(anyhow!("synthetic index read failure"))
        })
        .unwrap_err();
        assert!(err.to_string().contains("failed to load test_index index"));
        assert!(err
            .chain()
            .any(|cause| cause.to_string().contains("synthetic index read failure")));
    }

    #[test]
    fn test_load_optional_index_from_store_caches_loaded_value() {
        let mut cache: HashMap<Vec<u8>, Option<i32>> = HashMap::new();
        let mut load_calls = 0usize;

        let first = load_optional_index_from_store(&mut cache, &[0xAB; 32], "test_index", || {
            load_calls += 1;
            Ok(Some(7))
        })
        .unwrap();
        let second = load_optional_index_from_store(&mut cache, &[0xAB; 32], "test_index", || {
            load_calls += 1;
            Ok(Some(9))
        })
        .unwrap();

        assert_eq!(first, Some(7));
        assert_eq!(second, Some(7));
        assert_eq!(load_calls, 1);
    }

    #[test]
    fn test_grouped_mnft_consume_skips_intermediate_transfer_but_keeps_final_burn() {
        // Same-tx or later-tx re-creations are already reflected by batched output inserts.
        assert!(!should_consume_grouped_mnft_token(Some(5), 4));
        assert!(!should_consume_grouped_mnft_token(Some(5), 5));

        // Once the last batch output for the token is behind us, a later consume is real burn.
        assert!(should_consume_grouped_mnft_token(Some(5), 6));
        assert!(should_consume_grouped_mnft_token(None, 6));
    }

    #[test]
    fn test_pipeline_bulk_path_is_disabled_after_build_engine_cutover() {
        let err = ensure_pipeline_bulk_path_disabled(true, 100, 120, 1_500).unwrap_err();
        let msg = err.to_string();

        assert!(msg.contains("pipeline bulk path is disabled"));
        assert!(msg.contains("100-120"));
        assert!(msg.contains("chain_tip=1500"));
        assert!(msg.contains("run through bulk build engine first"));
    }

    #[test]
    fn retention_flag_survives_a_failed_batch() {
        let flag = AtomicBool::new(true);

        // A batch reads the request, stages the step, then fails before its
        // commit: the request must still be there for the retry.
        {
            let failed = HourlyRetentionRequest::read(&flag, true);
            assert!(failed.is_armed());
        }
        assert!(
            flag.load(Ordering::Relaxed),
            "a failed batch does not consume it"
        );

        let committed = HourlyRetentionRequest::read(&flag, true);
        assert!(committed.is_armed());
        committed.served();
        assert!(!flag.load(Ordering::Relaxed), "a committed batch serves it");

        // No request, or maintenance not allowed (bulk): nothing is armed and
        // nothing is cleared.
        assert!(!HourlyRetentionRequest::read(&flag, true).is_armed());
        flag.store(true, Ordering::Relaxed);
        let bulk = HourlyRetentionRequest::read(&flag, false);
        assert!(!bulk.is_armed());
        bulk.served();
        assert!(flag.load(Ordering::Relaxed));
    }

    #[test]
    fn committed_tip_before_batch_is_the_store_tip_or_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        // Empty store: only a batch from genesis builds on it.
        assert_eq!(committed_tip_before_batch(&store, 0).unwrap(), -1);
        let err = committed_tip_before_batch(&store, 5).unwrap_err();
        assert!(err.to_string().contains("first_block=5"), "{err}");

        store
            .set_sync_status(&ckbadger_store::types::SyncStatus {
                tip_block_number: 1_100,
                tip_block_hash: vec![0x11; 32],
                ..Default::default()
            })
            .unwrap();
        assert_eq!(committed_tip_before_batch(&store, 1_101).unwrap(), 1_100);
        for wrong_first in [1_100, 1_102, 0] {
            let err = committed_tip_before_batch(&store, wrong_first).unwrap_err();
            assert!(
                err.to_string().contains("store sync tip 1100"),
                "first_block={wrong_first}: {err}"
            );
        }
    }

    #[test]
    fn dotcell_parse_error_on_live_path_is_a_precommit_invariant() {
        let mut tx = crate::parser::test_helpers::real_dotcell::T2_REGISTER_JOAOM.transaction();
        tx.witnesses.truncate(1);
        let err = live_dotcell_name_cells(&tx, 22_365_400).unwrap_err();
        let invariant = err
            .downcast_ref::<PreCommitInvariantError>()
            .expect("a DotCell parse failure is a pre-commit invariant");
        assert_eq!(invariant.component, "dotcell name cell");
        let msg = format!("{err:#}");
        assert!(msg.contains("block=22365400"), "{msg}");
        assert!(
            msg.contains(&format!("tx={}, output_index=1", tx.hash)),
            "{msg}"
        );

        let clean = crate::parser::test_helpers::real_dotcell::T2_REGISTER_JOAOM.transaction();
        assert_eq!(live_dotcell_name_cells(&clean, 1).unwrap().len(), 2);
    }

    // ── Live write-path DAO phase-2 fee regression tests ─────────────────
    //
    // Drives the real live-sync write path (parse → parser fee pass →
    // `write_parsed_batch`) across four single-block batches:
    // funding cellbase → DAO deposit → withdraw request (phase 1) →
    // withdrawal completion (phase 2), then asserts the fee persisted in
    // `TxIndexEntry` for the phase-2 tx. This is the storage-level truth the
    // API serves; the parser can only write a placeholder for phase-2 txs
    // because DAO compensation is unknown at parse time.
    //
    // This module also owns the single in-crate live write-path driver
    // (`indexer_for_live_write_test` + `write_live_block`); sibling test
    // modules reuse it instead of standing up a second harness.

    mod live_dao_fee {
        use super::*;
        use crate::rpc::{
            BlockView, CellInput, CellOutput, HeaderView, OutPoint, Script, TransactionView,
        };
        use crate::sync::pipeline::compute_parser_input_capacities_and_fees;
        use crate::sync::TEST_CELLBASE_WITNESS;

        const SECP_CODE_HASH: &str =
            "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";
        const DAO_CODE_HASH: &str =
            "0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e";
        /// AR at the deposit block (101) and at the withdraw-request block
        /// (102). With a 1000 CKB deposit whose occupied capacity is the
        /// standard 102 CKB, free capacity is 898 CKB and the compensation is
        /// exactly 898_00000000 * 101/100 - 898_00000000 = 8_98000000.
        pub(super) const AR_DEPOSIT: u64 = 10_000_000_000_000_000;
        const AR_REQUEST: u64 = 10_100_000_000_000_000;
        const DAO_COMPENSATION: i64 = 8_98000000;
        const DEPOSIT_CAPACITY: u64 = 1000_00000000;
        pub(super) const FUNDING_CAPACITY: u64 = 3000_00000000;
        const CHANGE_CAPACITY: u64 = 1800_00000000;

        pub(super) fn lock_script() -> Script {
            Script {
                code_hash: SECP_CODE_HASH.to_string(),
                hash_type: "type".to_string(),
                args: format!("0x{}", "01".repeat(20)),
            }
        }

        fn dao_type_script() -> Script {
            Script {
                code_hash: DAO_CODE_HASH.to_string(),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            }
        }

        pub(super) fn block_hash(number: u64) -> [u8; 32] {
            let mut hash = [0x55u8; 32];
            hash[0..8].copy_from_slice(&number.to_le_bytes());
            hash
        }

        fn header(number: u64, ar: u64) -> HeaderView {
            header_with_epoch_length(number, ar, 1800)
        }

        /// `header`, in an epoch of `epoch_length` blocks starting at block 100,
        /// so a fixture can run past block 1899 inside one epoch.
        pub(super) fn header_with_epoch_length(
            number: u64,
            ar: u64,
            epoch_length: u64,
        ) -> HeaderView {
            // DAO field: C (total issuance) and U (occupied) must satisfy
            // C > U for the secondary-miner split; AR drives compensation.
            // S (the unissued secondary pool) must cover the compensation this
            // fixture's deposit has earned — on chain a deposit's interest is
            // paid out of S, so S = 0 alongside earned interest is impossible
            // and the treasury split now rejects it.
            let mut dao = [0u8; 32];
            dao[0..8].copy_from_slice(&3_360_000_000_000_000_000u64.to_le_bytes());
            dao[8..16].copy_from_slice(&ar.to_le_bytes());
            dao[16..24].copy_from_slice(&10_000_000_000u64.to_le_bytes());
            dao[24..32].copy_from_slice(&100_000_000_000_000u64.to_le_bytes());
            // Epoch 40 (length 1800) starts at block 100, so the first
            // fixture batch opens the epoch stats row exactly like a real
            // epoch boundary block would.
            let epoch = (epoch_length << 40) | ((number - 100) << 24) | 40;
            HeaderView {
                version: "0x0".to_string(),
                compact_target: "0x1a08a97e".to_string(),
                timestamp: format!("0x{:x}", 1_700_000_000_000u64 + number * 1000),
                number: format!("0x{number:x}"),
                epoch: format!("0x{epoch:x}"),
                parent_hash: format!(
                    "0x{}",
                    hex::encode(block_hash(
                        number
                            .checked_sub(1)
                            .expect("live write fixture block must have a parent"),
                    ))
                ),
                transactions_root: format!("0x{}", "22".repeat(32)),
                proposals_hash: format!("0x{}", "33".repeat(32)),
                extra_hash: format!("0x{}", "44".repeat(32)),
                dao: format!("0x{}", hex::encode(dao)),
                nonce: "0x1".to_string(),
                hash: format!("0x{}", hex::encode(block_hash(number))),
            }
        }

        pub(super) fn cellbase_tx(hash_byte: u8, capacity: u64) -> TransactionView {
            TransactionView {
                hash: format!("0x{}", hex::encode([hash_byte; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![CellInput {
                    since: "0x0".to_string(),
                    previous_output: OutPoint {
                        tx_hash: format!("0x{}", "00".repeat(32)),
                        index: "0xffffffff".to_string(),
                    },
                }],
                outputs: vec![CellOutput {
                    capacity: format!("0x{capacity:x}"),
                    lock: lock_script(),
                    type_: None,
                }],
                outputs_data: vec!["0x".to_string()],
                witnesses: vec![TEST_CELLBASE_WITNESS.to_string()],
            }
        }

        pub(super) fn block(
            number: u64,
            ar: u64,
            transactions: Vec<TransactionView>,
        ) -> BlockResponseWithCycles {
            BlockResponseWithCycles {
                block: BlockView {
                    header: header(number, ar),
                    uncles: vec![],
                    transactions,
                    proposals: vec![],
                },
                cycles: None,
            }
        }

        /// The post-rollback DAO snapshot recompute reads block N-1 of the first
        /// block of the affected day (RFC-0023). The fixture's own parent is
        /// block 99, so its complete canonical prefix needs headers too —
        /// dated a day earlier so block 99 stays that day's first block.
        pub(super) fn seed_pre_parent_header(store: &CkbadgerStore) {
            let mut dao = vec![0u8; 32];
            dao[0..8].copy_from_slice(&3_360_000_000_000_000_000u64.to_le_bytes());
            dao[8..16].copy_from_slice(&AR_DEPOSIT.to_le_bytes());
            dao[24..32].copy_from_slice(&100_000_000_000_000u64.to_le_bytes());
            let mut batch = ckbadger_store::batch::StoreBatch::new(store);
            for number in 0..=98 {
                batch.put_block_header(
                    number,
                    &ckbadger_store::types::CachedBlockHeader {
                        hash: block_hash(number as u64).to_vec(),
                        timestamp: 1_699_900_000_000,
                        epoch_number: 39,
                        epoch_index: 1700 + number as i32,
                        epoch_length: 1800,
                        dao: dao.clone(),
                        transactions_count: 1,
                        uncles_count: 0,
                        proposals_count: 0,
                        compact_target: 0x1a08a97e,
                        miner_lock_hash: None,
                        cycles: None,
                        chain_time_ms: 1_699_900_000_000,
                    },
                );
            }
            batch.commit().unwrap();
        }

        pub(super) fn indexer_for_live_write_test(store: Arc<CkbadgerStore>) -> Indexer {
            // Live-path writers derive knowledge_size from DAO `U` minus the
            // genesis baseline; seed a baseline with zero virtual occupied
            // capacity so the fixture headers' small U stays non-negative.
            store
                .set_genesis_baseline(&ckbadger_store::GenesisBaseline {
                    total_issuance: 3_360_000_000_000_000_000,
                    burnt: 840_000_000_000_000_000,
                    virtual_occupied: 0,
                })
                .expect("seed genesis baseline");
            // The fixture batches open at block 100. A real resuming indexer
            // always has block N-1 persisted, and the per-block miner
            // secondary split needs that parent's DAO C/U — so seed block 99
            // with the same C/U the fixture headers carry.
            {
                let mut dao = vec![0u8; 32];
                dao[0..8].copy_from_slice(&3_360_000_000_000_000_000u64.to_le_bytes());
                dao[8..16].copy_from_slice(&AR_DEPOSIT.to_le_bytes());
                dao[24..32].copy_from_slice(&100_000_000_000_000u64.to_le_bytes());
                let mut batch = ckbadger_store::batch::StoreBatch::new(store.as_ref());
                let parent_hash = block_hash(99);
                // Chain-time lookups are binary searches over the complete
                // canonical prefix. A sparse synthetic prefix made every
                // live fixture invalid once DAO windows used chain time.
                for number in 0i64..99 {
                    batch.put_block_header(
                        number,
                        &ckbadger_store::types::CachedBlockHeader {
                            hash: block_hash(number as u64).to_vec(),
                            timestamp: 1_699_900_000_000,
                            epoch_number: 39,
                            epoch_index: number as i32,
                            epoch_length: 1800,
                            dao: dao.clone(),
                            transactions_count: 1,
                            uncles_count: 0,
                            proposals_count: 0,
                            compact_target: 0x1a08a97e,
                            miner_lock_hash: None,
                            cycles: None,
                            chain_time_ms: 1_699_900_000_000,
                        },
                    );
                }
                batch.put_block_header(
                    99,
                    &ckbadger_store::types::CachedBlockHeader {
                        hash: parent_hash.to_vec(),
                        timestamp: 1_699_999_999_000,
                        epoch_number: 39,
                        epoch_index: 1799,
                        epoch_length: 1800,
                        dao,
                        transactions_count: 1,
                        uncles_count: 0,
                        proposals_count: 0,
                        compact_target: 0x1a08a97e,
                        miner_lock_hash: None,
                        cycles: None,
                        chain_time_ms: 1_699_999_999_000,
                    },
                );
                let prior_date = ckbadger_common::stats_bucket::stats_day(1_699_999_999_000)
                    .expect("prior fixture chain day");
                let prior_snapshot = ckbadger_store::types::DaoDailySnapshot {
                    date: prior_date.format("%Y-%m-%d").to_string(),
                    total_deposited: 0,
                    depositors_count: 0,
                    new_deposits: 0,
                    withdrawals: 0,
                    compensation: 0,
                    cumulative_deposit_amount: 0,
                    total_issuance: 3_360_000_000_000_000_000,
                    secondary_pool: 0,
                    occupied_capacity: 100_000_000_000_000,
                    cum_miner_secondary: 0,
                    cum_dao_compensation: 0,
                    cum_treasury: 0,
                    unclaimed_compensation: 0,
                    frozen_phase1_compensation: 0,
                    cumulative_depositors: 0,
                    daily_depositor_addresses: 0,
                    protocol_deposited: Some(0),
                };
                let prior_key = ckbadger_store::keys::encode_stats_key(
                    ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
                    prior_date.format("%Y%m%d").to_string().as_bytes(),
                );
                batch.put_stats(&prior_key, &bincode::serialize(&prior_snapshot).unwrap());
                let earlier_date = ckbadger_common::stats_bucket::stats_day(1_699_900_000_000)
                    .expect("earlier fixture chain day");
                let mut earlier_snapshot = prior_snapshot.clone();
                earlier_snapshot.date = earlier_date.format("%Y-%m-%d").to_string();
                let earlier_key = ckbadger_store::keys::encode_stats_key(
                    ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
                    earlier_date.format("%Y%m%d").to_string().as_bytes(),
                );
                batch.put_stats(
                    &earlier_key,
                    &bincode::serialize(&earlier_snapshot).unwrap(),
                );
                batch
                    .put_live_cell_summary_snapshots(&[LiveCellSummary {
                        tip_block_number: 99,
                        tip_block_hash: parent_hash,
                        dao: 0,
                        typed_non_dao: 0,
                        plain: 0,
                        data_bearing: 0,
                    }])
                    .expect("seed parent live-cell summary");
                let status = ckbadger_store::types::SyncStatus {
                    tip_block_number: 99,
                    tip_block_hash: parent_hash.to_vec(),
                    ..Default::default()
                };
                batch
                    .put_sync_status(&status)
                    .expect("stage seeded sync status");
                batch.commit().expect("seed parent block header");
            }
            // Block 99 opens its UTC+8 day (2023-11-15): that open day's row
            // is the DAO tip summary at 99, as a resuming indexer has it,
            // and it needs the consensus secondary epoch reward the indexer
            // persists at startup.
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .expect("seed the consensus secondary epoch reward");
            let indexer = make_test_indexer(store, 99, Some(block_hash(99).to_vec()));
            indexer
                .writer
                .refresh_latest_dao_statistics()
                .expect("the DAO tip summary at the fixture tip");
            indexer
        }

        /// A clean store for a continuous genesis-to-tip parity chain. The
        /// baseline is network configuration; all headers, transactions,
        /// cells, and statistics are supplied by the fixture's block 0 onward.
        pub(super) fn indexer_for_genesis_live_write_test(store: Arc<CkbadgerStore>) -> Indexer {
            store
                .set_genesis_baseline(&ckbadger_store::GenesisBaseline {
                    total_issuance: 3_360_000_000_000_000_000,
                    burnt: 840_000_000_000_000_000,
                    virtual_occupied: 504_000_000_000_000_000,
                })
                .expect("seed synthetic network genesis baseline");
            make_test_indexer(store, 0, None)
        }

        fn make_test_indexer(
            store: Arc<CkbadgerStore>,
            startup_tip: i64,
            startup_hash: Option<Vec<u8>>,
        ) -> Indexer {
            crate::sync::live_test_support::indexer_with_stores(
                store.clone(),
                store,
                "mainnet",
                startup_tip,
                startup_hash,
            )
        }

        /// Mirror of the parser Pass 3 address-delta accumulation for the
        /// fixture: balances, live/total cell counts, and occupied deltas per
        /// lock hash, folded by the parser's own `fold_tx_address_deltas`. `write_parsed_batch` persists AddressBalance rows from
        /// this map, and the HODL/cell-distribution trackers baseline their
        /// per-lock live counts on those rows.
        fn accumulate_fixture_address_deltas(
            all_tx_data: &[TxData],
            input_cell_info: &HashMap<(Vec<u8>, i16), PositionedCellInfo>,
            batch_cell_infos: &HashMap<(Vec<u8>, i16), PositionedCellInfo>,
        ) -> Result<crate::sync::types::AddressBalanceChanges> {
            let mut changes = crate::sync::types::AddressBalanceChanges::new();
            for tx_data in all_tx_data {
                let mut balance: HashMap<Vec<u8>, i128> = HashMap::new();
                let mut created: HashMap<Vec<u8>, i32> = HashMap::new();
                let mut consumed: HashMap<Vec<u8>, i32> = HashMap::new();
                let mut used: HashMap<Vec<u8>, i128> = HashMap::new();
                if !tx_data.is_cellbase {
                    for input in &tx_data.inputs {
                        let key = (
                            input.previous_tx_hash.to_vec(),
                            parsed_input_outpoint_index_i16(
                                input.previous_output_index,
                                "live fee test address deltas",
                            )?,
                        );
                        let info = input_cell_info
                            .get(&key)
                            .or_else(|| batch_cell_infos.get(&key))
                            .ok_or_else(|| {
                                anyhow!(
                                    "fixture input cell missing: outpoint=0x{}:{}",
                                    hex::encode(&key.0),
                                    key.1
                                )
                            })?;
                        let lock_script_hash = info.lock_script_hash().to_vec();
                        *balance.entry(lock_script_hash.clone()).or_default() -=
                            i128::from(info.capacity);
                        *consumed.entry(lock_script_hash.clone()).or_default() += 1;
                        *used.entry(lock_script_hash).or_default() -=
                            i128::from(info.occupied_capacity());
                    }
                }
                for cell in &tx_data.cells {
                    *balance.entry(cell.lock_script_hash.clone()).or_default() +=
                        i128::from(cell.capacity);
                    *created.entry(cell.lock_script_hash.clone()).or_default() += 1;
                    *used.entry(cell.lock_script_hash.clone()).or_default() +=
                        i128::from(occupied_capacity_shannons_i64(
                            cell.lock_args.len(),
                            cell.type_args.as_ref().map(|args| args.len()),
                            cell.data_size,
                        ));
                }
                crate::sync::types::fold_tx_address_deltas(
                    changes.block_mut(tx_data.block_number)?,
                    tx_data.block_number,
                    tx_data.tx_index,
                    tx_data.is_cellbase,
                    crate::sync::types::TxAddressEffects {
                        balance: &balance,
                        cells_created: &created,
                        cells_consumed: &consumed,
                        occupied: &used,
                    },
                );
            }
            Ok(changes)
        }

        /// Drive one block through the same steps the live pipeline performs:
        /// raw parse, batch cell info construction, input prefetch from the
        /// store, the parser fee pass, then `write_parsed_batch`.
        pub(super) async fn write_live_block(
            indexer: &Indexer,
            block: BlockResponseWithCycles,
        ) -> Result<()> {
            write_live_block_with_entity_changes(indexer, block, TokenDailyChanges::new())
                .await
                .map(|_metrics| ())
        }

        /// Same live write path, but with NON-EMPTY entity daily/hourly changes.
        ///
        /// Without this, no test drives `write_parsed_batch` with entity rows to
        /// write, so deleting `entity_stats.stage_final` — the single place the
        /// overlay's values reach RocksDB — would leave every test green while
        /// silently dropping all eight families.
        pub(super) async fn write_live_block_with_entity_changes(
            indexer: &Indexer,
            block: BlockResponseWithCycles,
            token_daily_changes: TokenDailyChanges<UndatedEntityKey>,
        ) -> Result<crate::sync::types::BatchWriteMetrics> {
            write_live_blocks_with_entity_changes(indexer, vec![block], token_daily_changes).await
        }

        /// Same live write path with SEVERAL blocks in ONE batch — the shape a
        /// live catch-up actually uses (up to 5,000 blocks per batch).
        pub(super) async fn write_live_blocks_with_entity_changes(
            indexer: &Indexer,
            blocks: Vec<BlockResponseWithCycles>,
            token_daily_changes: TokenDailyChanges<UndatedEntityKey>,
        ) -> Result<crate::sync::types::BatchWriteMetrics> {
            write_live_blocks_inner(
                indexer,
                blocks,
                FixtureTokenDaily::Given(token_daily_changes),
            )
            .await
        }

        pub(super) async fn write_live_blocks_with_parser_script_deltas(
            indexer: &Indexer,
            blocks: Vec<BlockResponseWithCycles>,
        ) -> Result<crate::sync::types::BatchWriteMetrics> {
            write_live_blocks_inner(indexer, blocks, FixtureTokenDaily::FromCells).await
        }

        /// Same live write path, with `TOKEN_DAILY` changes derived from the
        /// batch's cells by the parser's own membership rule
        /// (`pipeline::token_daily_member`), as the real parser stage does.
        pub(super) async fn write_live_blocks_with_parser_token_daily(
            indexer: &Indexer,
            blocks: Vec<BlockResponseWithCycles>,
        ) -> Result<crate::sync::types::BatchWriteMetrics> {
            write_live_blocks_inner(indexer, blocks, FixtureTokenDaily::FromCells).await
        }

        enum FixtureTokenDaily {
            Given(TokenDailyChanges<UndatedEntityKey>),
            FromCells,
        }

        /// The parser stage's `TOKEN_DAILY` accumulation: every member cell a
        /// transaction creates adds, every member cell it consumes subtracts,
        /// and `pipeline::add_token_daily_tx` — the parser's own function —
        /// turns each transaction's members into one contribution per token.
        fn token_daily_from_cells(
            all_tx_data: &[TxData],
            input_cell_info: &HashMap<(Vec<u8>, i16), PositionedCellInfo>,
            batch_cell_infos: &HashMap<(Vec<u8>, i16), PositionedCellInfo>,
        ) -> Result<TokenDailyChanges<UndatedEntityKey>> {
            let mut changes = TokenDailyChanges::<UndatedEntityKey>::new();
            for tx_data in all_tx_data {
                let mut members: Vec<crate::sync::pipeline::TokenDailyMember> = Vec::new();
                for cell in &tx_data.cells {
                    if let Some(type_hash) = crate::sync::pipeline::token_daily_member(
                        cell.type_script_hash.as_deref(),
                        cell.type_code_hash.as_deref(),
                        cell.type_hash_type,
                    ) {
                        let occupied = occupied_capacity_shannons_i64(
                            cell.lock_args.len(),
                            cell.type_args.as_ref().map(|args| args.len()),
                            cell.data_size,
                        );
                        members.push(crate::sync::pipeline::token_daily_created(
                            type_hash,
                            cell.capacity,
                            occupied,
                        ));
                    }
                }
                if !tx_data.is_cellbase {
                    for input in &tx_data.inputs {
                        let key = (
                            input.previous_tx_hash.to_vec(),
                            parsed_input_outpoint_index_i16(
                                input.previous_output_index,
                                "fixture token daily",
                            )?,
                        );
                        let info = input_cell_info
                            .get(&key)
                            .or_else(|| batch_cell_infos.get(&key))
                            .ok_or_else(|| {
                                anyhow!(
                                    "fixture input cell missing: outpoint=0x{}:{}",
                                    hex::encode(&key.0),
                                    key.1
                                )
                            })?;
                        let type_script_hash = info.type_script_hash();
                        if let Some(type_hash) = crate::sync::pipeline::token_daily_member(
                            type_script_hash.as_ref().map(|hash| hash.as_slice()),
                            info.type_code_hash.as_ref().map(|hash| hash.as_slice()),
                            info.type_hash_type,
                        ) {
                            members.push(crate::sync::pipeline::token_daily_consumed(
                                type_hash,
                                info.capacity,
                                info.occupied_capacity(),
                            ));
                        }
                    }
                }
                crate::sync::pipeline::add_token_daily_tx(
                    &mut changes,
                    tx_data.block_number,
                    &members,
                )?;
            }
            Ok(changes)
        }

        /// Mirror the parser's object collection membership for a fixture
        /// that contains actual `.cell` outputs and spends.
        fn object_daily_from_cells(
            all_tx_data: &[TxData],
            input_cell_info: &HashMap<(Vec<u8>, i16), PositionedCellInfo>,
            batch_cell_infos: &HashMap<(Vec<u8>, i16), PositionedCellInfo>,
        ) -> Result<(
            crate::sync::types::BlockIndexChanges<MnftTypeIndex>,
            EntityDailyChanges<UndatedEntityKey>,
        )> {
            let mut indexes = crate::sync::types::BlockIndexChanges::new();
            let mut changes = EntityDailyChanges::new();
            for tx in all_tx_data {
                for cell in &tx.cells {
                    if let (Some(type_hash), Some(code_hash), Some(args)) = (
                        cell.type_script_hash.as_ref(),
                        cell.type_code_hash.as_ref(),
                        cell.type_args.as_ref(),
                    ) {
                        if let Some(collection_id) =
                            crate::sync::dao_helpers::classify_object_collection_id(
                                code_hash, 1, args,
                            )
                        {
                            indexes.entry(tx.block_number).or_default().insert(
                                type_hash.clone(),
                                MnftTypeIndex {
                                    collection_id: collection_id.clone(),
                                },
                            );
                            let occupied = occupied_capacity_shannons_i64(
                                cell.lock_args.len(),
                                cell.type_args.as_ref().map(|args| args.len()),
                                cell.data_size,
                            );
                            changes.add(
                                tx.block_number,
                                collection_id,
                                i128::from(cell.capacity),
                                i128::from(occupied),
                            )?;
                        }
                    }
                }
                if tx.is_cellbase {
                    continue;
                }
                for input in &tx.inputs {
                    let key = (
                        input.previous_tx_hash.to_vec(),
                        parsed_input_outpoint_index_i16(
                            input.previous_output_index,
                            "fixture object daily",
                        )?,
                    );
                    let info = input_cell_info
                        .get(&key)
                        .or_else(|| batch_cell_infos.get(&key))
                        .ok_or_else(|| {
                            anyhow!(
                                "fixture object input cell missing: outpoint=0x{}:{}",
                                hex::encode(&key.0),
                                key.1
                            )
                        })?;
                    if let Some(code_hash) = info.type_code_hash.as_ref() {
                        if let Some(collection_id) =
                            crate::sync::dao_helpers::classify_object_collection_id(
                                code_hash,
                                1,
                                info.type_args.as_deref().unwrap_or(&[]),
                            )
                        {
                            changes.add(
                                tx.block_number,
                                collection_id,
                                -i128::from(info.capacity),
                                -i128::from(info.occupied_capacity()),
                            )?;
                        }
                    }
                }
            }
            Ok((indexes, changes))
        }

        fn fixture_script_deltas_from_cells(
            all_tx_data: &[TxData],
            input_cell_info: &HashMap<(Vec<u8>, i16), PositionedCellInfo>,
            batch_cell_infos: &HashMap<(Vec<u8>, i16), PositionedCellInfo>,
        ) -> Result<(
            ScriptReferenceUsageChanges,
            EntityDailyChanges<UndatedScriptKey>,
        )> {
            let mut references = ScriptReferenceUsageChanges::new();
            let mut daily = EntityDailyChanges::new();
            for tx in all_tx_data {
                let mut apply = |code_hash: &[u8],
                                 hash_type: i16,
                                 is_type: bool,
                                 capacity: i64,
                                 occupied: i64,
                                 created: bool|
                 -> Result<()> {
                    let hash_type = u8::try_from(hash_type).map_err(|_| {
                        anyhow!(
                        "invalid fixture script hash type: block={} tx=0x{} hash_type={hash_type}",
                        tx.block_number, hex::encode(tx.hash)
                    )
                    })?;
                    let reference = references
                        .block_mut(tx.block_number)?
                        .entry((code_hash.to_vec(), hash_type, is_type))
                        .or_default();
                    let sign = if created { 1 } else { -1 };
                    if created {
                        reference.0 += 1;
                        reference.2 += i128::from(capacity);
                        reference.4 += i128::from(occupied);
                    }
                    reference.1 += sign;
                    reference.3 += i128::from(sign) * i128::from(capacity);
                    reference.5 += i128::from(sign) * i128::from(occupied);
                    daily.add(
                        tx.block_number,
                        (code_hash.to_vec(), hash_type, is_type),
                        i128::from(sign) * i128::from(capacity),
                        i128::from(sign) * i128::from(occupied),
                    )?;
                    Ok(())
                };
                for cell in &tx.cells {
                    let occupied = occupied_capacity_shannons_i64(
                        cell.lock_args.len(),
                        cell.type_args.as_ref().map(|args| args.len()),
                        cell.data_size,
                    );
                    apply(
                        &cell.lock_code_hash,
                        cell.lock_hash_type,
                        false,
                        cell.capacity,
                        occupied,
                        true,
                    )?;
                    if let (Some(code_hash), Some(hash_type)) =
                        (&cell.type_code_hash, cell.type_hash_type)
                    {
                        apply(code_hash, hash_type, true, cell.capacity, occupied, true)?;
                    }
                }
                if tx.is_cellbase {
                    continue;
                }
                for input in &tx.inputs {
                    let output_index = parsed_input_outpoint_index_i16(
                        input.previous_output_index,
                        "fixture script deltas",
                    )?;
                    let key = (input.previous_tx_hash.to_vec(), output_index);
                    let info = input_cell_info.get(&key).or_else(|| batch_cell_infos.get(&key))
                        .ok_or_else(|| anyhow!("missing input cell for fixture script deltas: block={} tx=0x{} outpoint=0x{}:{}", tx.block_number, hex::encode(tx.hash), hex::encode(&key.0), output_index))?;
                    apply(
                        &info.lock_code_hash,
                        info.lock_hash_type,
                        false,
                        info.capacity,
                        info.occupied_capacity(),
                        false,
                    )?;
                    if let (Some(code_hash), Some(hash_type)) =
                        (&info.type_code_hash, info.type_hash_type)
                    {
                        apply(
                            code_hash,
                            hash_type,
                            true,
                            info.capacity,
                            info.occupied_capacity(),
                            false,
                        )?;
                    }
                }
            }
            Ok((references, daily))
        }

        async fn write_live_blocks_inner(
            indexer: &Indexer,
            blocks: Vec<BlockResponseWithCycles>,
            token_daily: FixtureTokenDaily,
        ) -> Result<crate::sync::types::BatchWriteMetrics> {
            let (all_parsed_blocks, mut all_tx_data, all_input_outpoints) =
                parse_blocks_parallel(&blocks)?;

            let mut batch_cell_infos: HashMap<(Vec<u8>, i16), PositionedCellInfo> = HashMap::new();
            for tx_data in &all_tx_data {
                for (output_index, cell) in tx_data.cells.iter().enumerate() {
                    let output_index_i16 =
                        checked_usize_to_i16(output_index, "live fee test output index")?;
                    // Mirror the parser's Pass 1 (`pipeline.rs`): UDT outputs
                    // carry their parsed amount into `batch_cell_infos`, which
                    // is what the write path persists as live cell state.
                    let udt_amount =
                        parse_parsed_cell_udt_amount(cell, &tx_data.hash, output_index_i16)?;
                    batch_cell_infos.insert(
                        (tx_data.hash.to_vec(), output_index_i16),
                        PositionedCellInfo::new(
                            cell.to_live_cell_info(udt_amount)?,
                            tx_data.block_number,
                        ),
                    );
                }
            }

            let outpoint_refs: Vec<(&[u8], i16)> = all_input_outpoints
                .iter()
                .map(|(hash, index)| (hash.as_slice(), *index))
                .collect();
            let input_cell_info = indexer
                .writer
                .get_full_cells_info_batch_chunk(&outpoint_refs)?;

            compute_parser_input_capacities_and_fees(
                &mut all_tx_data,
                &input_cell_info,
                &batch_cell_infos,
            )?;
            let address_balance_changes = accumulate_fixture_address_deltas(
                &all_tx_data,
                &input_cell_info,
                &batch_cell_infos,
            )?;
            let token_daily_changes = match token_daily {
                FixtureTokenDaily::Given(changes) => changes,
                FixtureTokenDaily::FromCells => {
                    token_daily_from_cells(&all_tx_data, &input_cell_info, &batch_cell_infos)?
                }
            };
            let (script_reference_usage_changes, script_daily_changes) =
                fixture_script_deltas_from_cells(
                    &all_tx_data,
                    &input_cell_info,
                    &batch_cell_infos,
                )?;
            let (object_type_index_changes, object_daily_changes) =
                object_daily_from_cells(&all_tx_data, &input_cell_info, &batch_cell_infos)?;

            let chain_tip = u64::try_from(all_parsed_blocks.last().unwrap().number)?;
            // What the parser's pass 3 ships with a live batch.
            let input_script_hashes = crate::sync::types::derive_input_script_hashes(
                &all_tx_data,
                &input_cell_info,
                &batch_cell_infos,
            );
            let metrics = indexer
                .write_parsed_batch(
                    &blocks,
                    &all_parsed_blocks,
                    all_tx_data,
                    input_cell_info,
                    batch_cell_infos,
                    input_script_hashes,
                    address_balance_changes,
                    script_reference_usage_changes,
                    script_daily_changes,
                    token_daily_changes,
                    Default::default(),
                    EntityDailyChanges::new(),
                    EntityDailyChanges::new(),
                    object_type_index_changes,
                    object_daily_changes,
                    chain_tip,
                )
                .await?;
            Ok(metrics)
        }

        /// P3.2: the commit window is reported as five non-overlapping parts.
        ///
        /// Before this, one `write_commit_ms` covered merge + balance reads +
        /// both trackers + the script rollup + both commits, so a 66-383 s
        /// catch-up commit window could not be attributed to anything.
        #[tokio::test]
        async fn live_batch_rejects_missing_parent_before_writing() {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            store
                .delete_cf(
                    store.cf_block_headers(),
                    &ckbadger_store::keys::encode_block_num(99),
                )
                .unwrap();
            let error = write_live_block_with_entity_changes(
                &indexer,
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                TokenDailyChanges::new(),
            )
            .await
            .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("missing parent header for live batch: first_block=100"),
                "{error:#}"
            );
            assert!(store.get_block_header(100).unwrap().is_none());
        }

        #[tokio::test]
        async fn live_batch_splits_the_commit_window_into_five_phases() {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();

            let metrics = write_live_block_with_entity_changes(
                &indexer,
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                TokenDailyChanges::new(),
            )
            .await
            .unwrap();

            assert!(
                metrics.commit_phase_total_ms > 0.0,
                "the commit window must be measured: {metrics:?}"
            );
            let parts = metrics.commit_prepare_ms
                + metrics.script_rollup_ms
                + metrics.append_only_commit_synced_ms
                + metrics.domain_commit_ms;
            assert!(
                parts <= metrics.commit_phase_total_ms + 1e-9,
                "the parts must not exceed the whole: parts={parts}, total={}, {metrics:?}",
                metrics.commit_phase_total_ms
            );
            for (name, value) in [
                ("commit_prepare_ms", metrics.commit_prepare_ms),
                ("script_rollup_ms", metrics.script_rollup_ms),
                (
                    "append_only_commit_synced_ms",
                    metrics.append_only_commit_synced_ms,
                ),
                ("domain_commit_ms", metrics.domain_commit_ms),
            ] {
                assert!(value >= 0.0, "{name} must be non-negative: {metrics:?}");
                assert!(
                    value <= metrics.commit_phase_total_ms,
                    "{name} must fit inside the commit window: {metrics:?}"
                );
            }
            assert_eq!(
                metrics.commit_ms(),
                metrics.commit_phase_total_ms,
                "write_commit_ms stays the wide-window alias of commit_phase_total_ms"
            );
            // The writer's own pre-batch CPU phase now reaches the metrics
            // instead of the constant-zero `prefetch_ms` the health monitor
            // was fed as `precompute_ms`.
            assert!(
                metrics.precompute_ms > 0.0,
                "precompute_ms must carry the measured pre-batch phase: {metrics:?}"
            );
            // The tracker rows the batch staged are reported, not assumed:
            // on a store that held no tracker row, the one block wrote every
            // row now committed (its creation day, its cohort month) and the
            // two cursors, each once.
            let committed_len = |key: &[u8]| -> usize {
                store
                    .get_cf(store.cf_sync_meta(), key)
                    .expect("read sync_meta")
                    .expect("tracker cursor must be committed")
                    .len()
            };
            let rows_len = |cf: &str| -> usize {
                store
                    .iterator_cf(store.cf(cf), rocksdb::IteratorMode::Start)
                    .map(|row| row.expect("iterate a tracker CF").1.len())
                    .sum()
            };
            let hodl_bytes = committed_len(ckbadger_store::keys::sync_meta_keys::HODL_CURSOR)
                + rows_len(ckbadger_store::CF_HODL_CAPACITY_BY_DATE);
            let cell_dist_bytes =
                committed_len(ckbadger_store::keys::sync_meta_keys::CELL_DIST_CURSOR)
                    + rows_len(ckbadger_store::CF_CELL_DIST_COHORT_BY_MONTH);
            assert!(hodl_bytes > 0 && cell_dist_bytes > 0);
            assert_eq!(
                metrics.tracker_state_bytes,
                hodl_bytes + cell_dist_bytes,
                "tracker_state_bytes must be the bytes actually written: {metrics:?}"
            );
        }

        /// P3.2 (review m1): the writer-phase heartbeat must beat inside the
        /// staging body, not only at the six phase boundaries.
        ///
        /// A live catch-up batch of 5,000 blocks spends minutes between
        /// `t_write` and `t_finalize`. If only the boundaries mark a phase, the
        /// watchdog sees no writer progress for that whole stretch and warns
        /// exactly where P3.2 was supposed to stop warning.
        #[tokio::test]
        async fn staging_body_marks_a_writer_phase_for_every_block_in_the_batch() {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();

            let before_one = indexer.writer_phase_seq();
            write_live_blocks_with_entity_changes(
                &indexer,
                vec![block(
                    100,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc0, FUNDING_CAPACITY)],
                )],
                TokenDailyChanges::new(),
            )
            .await
            .unwrap();
            let one_block_marks = indexer.writer_phase_seq() - before_one;

            let before_three = indexer.writer_phase_seq();
            write_live_blocks_with_entity_changes(
                &indexer,
                vec![
                    block(101, AR_DEPOSIT, vec![cellbase_tx(0xc1, FUNDING_CAPACITY)]),
                    block(102, AR_DEPOSIT, vec![cellbase_tx(0xc2, FUNDING_CAPACITY)]),
                    block(103, AR_DEPOSIT, vec![cellbase_tx(0xc3, FUNDING_CAPACITY)]),
                ],
                TokenDailyChanges::new(),
            )
            .await
            .unwrap();
            let three_block_marks = indexer.writer_phase_seq() - before_three;

            assert!(
                three_block_marks >= one_block_marks + 2,
                "the heartbeat must beat per staged block: 1-block batch marked \
                 {one_block_marks}, 3-block batch marked {three_block_marks}"
            );
        }

        /// Review m10: drive the real live write path with NON-EMPTY entity
        /// changes, so the single place the overlay's values reach RocksDB —
        /// `entity_stats.stage_final` in `write_parsed_batch` — is actually
        /// exercised. Before this, every test passed empty `EntityDailyChanges`,
        /// so deleting that call would have dropped all eight families silently.
        #[tokio::test]
        async fn live_batch_persists_entity_daily_and_hourly_rows_with_undo() {
            const TYPE_ARGS: &str =
                "0xa92deeb134132d493d340f2cc4e7b62f930bcd037f0fb7f06b48f931f36f9fc2";

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();

            // Block 100 funds a cell through the live path, so the HODL tracker
            // and address balances know about it — exactly how a real chain
            // reaches the state block 101 consumes.
            write_live_block(
                &indexer,
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
            )
            .await
            .unwrap();

            // Block 101 spends it into an sUDT mint: the UDT writer bumps
            // TOKEN_HOURLY through the same overlay the daily writers use.
            let sudt_type = crate::rpc::Script {
                code_hash: crate::parser::udt::SUDT_CODE_HASH.to_string(),
                hash_type: "type".to_string(),
                args: TYPE_ARGS.to_string(),
            };
            let type_script_hash = crate::parser::ScriptParser::compute_script_hash(&sudt_type);
            let mint_tx = TransactionView {
                hash: format!("0x{}", hex::encode([0xe7; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![CellInput {
                    since: "0x0".to_string(),
                    previous_output: OutPoint {
                        tx_hash: format!("0x{}", hex::encode([0xc0; 32])),
                        index: "0x0".to_string(),
                    },
                }],
                outputs: vec![CellOutput {
                    capacity: format!("0x{:x}", FUNDING_CAPACITY - 100_000_000),
                    lock: lock_script(),
                    type_: Some(sudt_type),
                }],
                outputs_data: vec!["0x2a000000000000000000000000000000".to_string()],
                witnesses: vec![],
            };

            let mut token_daily = TokenDailyChanges::<UndatedEntityKey>::new();
            token_daily
                .add_tx(
                    101,
                    type_script_hash.clone(),
                    20_000_000_000,
                    14_300_000_000,
                    1,
                )
                .unwrap();

            write_live_block_with_entity_changes(
                &indexer,
                block(101, AR_DEPOSIT, vec![cellbase_tx(0xc1, 100), mint_tx]),
                token_daily,
            )
            .await
            .unwrap();

            // The daily row reached RocksDB with the exact value.
            let chain_time = store.get_block_header(101).unwrap().unwrap().chain_time_ms;
            let date = ckbadger_common::stats_bucket::stats_day(chain_time)
                .unwrap()
                .format("%Y%m%d")
                .to_string()
                .parse::<u32>()
                .unwrap();
            let daily = store
                .get_token_daily_delta(&type_script_hash, date)
                .unwrap()
                .expect("token daily row must be persisted by stage_final");
            assert_eq!(daily.owned_capacity_delta, 20_000_000_000);
            assert_eq!(daily.owned_knowledge_delta, 14_300_000_000);

            // And so did the hourly counter the UDT writer bumped.
            let hourly_rows: Vec<(Vec<u8>, i64)> = store
                .iterator_cf(
                    store.cf_stats_token(),
                    rocksdb::IteratorMode::From(
                        &[ckbadger_store::keys::STATS_PREFIX_TOKEN_HOURLY],
                        rocksdb::Direction::Forward,
                    ),
                )
                .map(|item| item.unwrap())
                .take_while(|(key, _)| {
                    key.first() == Some(&ckbadger_store::keys::STATS_PREFIX_TOKEN_HOURLY)
                })
                .map(|(key, value)| {
                    (
                        key.to_vec(),
                        i64::from_le_bytes(value[..8].try_into().unwrap()),
                    )
                })
                .collect();
            assert_eq!(
                hourly_rows.len(),
                1,
                "the mint must leave exactly one TOKEN_HOURLY row, got {hourly_rows:?}"
            );
            assert_eq!(hourly_rows[0].1, 1);
            assert_eq!(&hourly_rows[0].0[1..33], type_script_hash.as_slice());

            // The token daily/hourly rows and the lock/type script daily rows
            // each carry a block journal entry at block 101 for a shallow fork.
            let entity_families = [
                ckbadger_store::keys::STATS_PREFIX_TOKEN_DAILY,
                ckbadger_store::keys::STATS_PREFIX_TOKEN_HOURLY,
                ckbadger_store::keys::STATS_PREFIX_SCRIPT_DAILY,
            ];
            let mut entity_undo_prefixes: Vec<u8> = store
                .journal_entries(101)
                .unwrap()
                .into_iter()
                .filter(|entry| {
                    [
                        ckbadger_store::CF_STATS_TOKEN,
                        ckbadger_store::CF_STATS_SCRIPT,
                    ]
                    .contains(&entry.cf)
                })
                .filter_map(|entry| entry.key.first().copied())
                .filter(|prefix| entity_families.contains(prefix))
                .collect();
            entity_undo_prefixes.sort_unstable();
            let mut expected_prefixes = vec![
                ckbadger_store::keys::STATS_PREFIX_TOKEN_DAILY,
                ckbadger_store::keys::STATS_PREFIX_TOKEN_HOURLY,
                ckbadger_store::keys::STATS_PREFIX_SCRIPT_DAILY,
                ckbadger_store::keys::STATS_PREFIX_SCRIPT_DAILY,
            ];
            expected_prefixes.sort_unstable();
            assert_eq!(
                entity_undo_prefixes, expected_prefixes,
                "token daily/hourly and lock/type script daily rows must all be reversible"
            );
        }

        /// Blocks 100-102: funding cellbase, DAO deposit, withdraw request.
        pub(super) fn phase_setup_blocks() -> Vec<BlockResponseWithCycles> {
            // Block 100: funding cellbase (0xc0) with 3000 CKB.
            let block_100 = block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]);

            // Block 101: deposit tx (0xd1) spends the funding cell into a
            // 1000 CKB DAO deposit plus 1800 CKB change (200 CKB fee).
            let deposit_tx = TransactionView {
                hash: format!("0x{}", hex::encode([0xd1; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![CellInput {
                    since: "0x0".to_string(),
                    previous_output: OutPoint {
                        tx_hash: format!("0x{}", hex::encode([0xc0; 32])),
                        index: "0x0".to_string(),
                    },
                }],
                outputs: vec![
                    CellOutput {
                        capacity: format!("0x{DEPOSIT_CAPACITY:x}"),
                        lock: lock_script(),
                        type_: Some(dao_type_script()),
                    },
                    CellOutput {
                        capacity: format!("0x{CHANGE_CAPACITY:x}"),
                        lock: lock_script(),
                        type_: None,
                    },
                ],
                outputs_data: vec![format!("0x{}", "00".repeat(8)), "0x".to_string()],
                witnesses: vec!["0x".to_string()],
            };
            let block_101 = block(
                101,
                AR_DEPOSIT,
                vec![cellbase_tx(0xc1, 500_00000000), deposit_tx],
            );

            // Block 102: withdraw request tx (0xd2) converts the deposit into
            // a request cell (same capacity, data = deposit block number).
            let request_tx = TransactionView {
                hash: format!("0x{}", hex::encode([0xd2; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![CellInput {
                    since: "0x0".to_string(),
                    previous_output: OutPoint {
                        tx_hash: format!("0x{}", hex::encode([0xd1; 32])),
                        index: "0x0".to_string(),
                    },
                }],
                outputs: vec![CellOutput {
                    capacity: format!("0x{DEPOSIT_CAPACITY:x}"),
                    lock: lock_script(),
                    type_: Some(dao_type_script()),
                }],
                outputs_data: vec![format!("0x{}", hex::encode(101u64.to_le_bytes()))],
                witnesses: vec!["0x".to_string()],
            };
            let block_102 = block(
                102,
                AR_REQUEST,
                vec![cellbase_tx(0xc2, 500_00000000), request_tx],
            );

            vec![block_100, block_101, block_102]
        }

        /// The lead's ruling (resync/protocol-pairs): the Nervos DAO is its
        /// consensus reference alone, by `type`. A cell under the DAO binary's
        /// data hash by data1 runs the DAO's code but earns no compensation and
        /// is no deposit: live and bulk write no deposit row and no DAO action
        /// for it, while the same deposit under the DAO reference does.
        #[tokio::test]
        async fn a_cell_under_the_dao_binary_by_data1_is_no_deposit() {
            let dao_binary = Script {
                code_hash: "0x32064a14ce10d95d4b7343054cc19d73b25b16ae61a6c681011ca781a60c7923"
                    .to_string(),
                hash_type: "data1".to_string(),
                args: "0x".to_string(),
            };
            for (type_script, deposit) in [(dao_type_script(), true), (dao_binary, false)] {
                let mut blocks = phase_setup_blocks()[..2].to_vec();
                let deposit_tx = &mut blocks[1].block.transactions[1];
                deposit_tx.outputs[0].type_ = Some(type_script.clone());
                let deposit_outpoint = ckbadger_store::keys::encode_outpoint(&[0xd1; 32], 0);

                let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                let indexer = indexer_for_live_write_test(store.clone());
                for block in blocks.clone() {
                    write_live_block(&indexer, block).await.unwrap();
                }
                assert_eq!(
                    store.get_dao_deposit(&deposit_outpoint).unwrap().is_some(),
                    deposit,
                    "live deposit row under {}",
                    type_script.hash_type
                );
                let actions = store.get_tx_actions(101, 1, &[0xd1; 32]).unwrap().unwrap();
                assert_eq!(
                    actions
                        .protocol_actions
                        .iter()
                        .any(|a| a.protocol == "dao" && a.action == "deposit"),
                    deposit,
                    "live DAO action under {}: {:?}",
                    type_script.hash_type,
                    actions.protocol_actions
                );

                let bulk = crate::sync::materialize_bulk_artifacts_for_test(&blocks).unwrap();
                assert_eq!(
                    bulk.stats_dao_rows
                        .iter()
                        .any(|(cf, key, _)| *cf == ckbadger_store::CF_DAO_DEPOSITS
                            && *key == deposit_outpoint),
                    deposit,
                    "bulk deposit row under {}",
                    type_script.hash_type
                );
            }
        }

        fn stored_fee(store: &CkbadgerStore, tx_hash: [u8; 32]) -> i64 {
            let (_, _, entry) = store
                .get_tx_by_hash(&tx_hash)
                .expect("tx lookup must not fail")
                .expect("phase-2 tx must be indexed");
            entry.fee
        }

        /// A DAO withdrawal-completion (phase-2) tx whose outputs exceed its
        /// raw inputs (the common shape: single request input, single output
        /// carrying capacity + compensation - fee). The parser writes a fee=0
        /// placeholder; the live write path must persist the corrected fee
        /// `raw_inputs + compensation - outputs` in `TxIndexEntry`.
        #[tokio::test]
        async fn test_live_write_path_stores_corrected_dao_phase2_fee() {
            let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
            // Real consensus secondary_epoch_reward; the live write path needs
            // it for the per-block miner secondary split.
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            let indexer = indexer_for_live_write_test(store.clone());

            for setup_block in phase_setup_blocks() {
                write_live_block(&indexer, setup_block).await.unwrap();
            }

            // Block 103: completion tx (0xd3) consumes the request outpoint.
            // True miner fee mirrors the 2026-07-29 audit case (527 shannons):
            // output = 1000 CKB + compensation - 527.
            let expected_fee: i64 = 527;
            let output_capacity =
                i64::try_from(DEPOSIT_CAPACITY).unwrap() + DAO_COMPENSATION - expected_fee;
            let completion_tx = TransactionView {
                hash: format!("0x{}", hex::encode([0xd3; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![CellInput {
                    since: "0x0".to_string(),
                    previous_output: OutPoint {
                        tx_hash: format!("0x{}", hex::encode([0xd2; 32])),
                        index: "0x0".to_string(),
                    },
                }],
                outputs: vec![CellOutput {
                    capacity: format!("0x{output_capacity:x}"),
                    lock: lock_script(),
                    type_: None,
                }],
                outputs_data: vec!["0x".to_string()],
                witnesses: vec!["0x".to_string()],
            };
            let block_103 = block(
                103,
                10_200_000_000_000_000,
                vec![cellbase_tx(0xc3, 500_00000000), completion_tx],
            );
            write_live_block(&indexer, block_103).await.unwrap();

            assert_eq!(
                stored_fee(&store, [0xd3; 32]),
                expected_fee,
                "phase-2 tx fee stored in TxIndexEntry must include DAO compensation on the input side"
            );
        }

        /// A phase-2 tx that also spends a plain cell so its raw inputs
        /// already exceed its outputs. The parser then computes a NON-zero
        /// fee that undercounts compensation; the write path must still
        /// recompute the fee because the tx consumes a withdraw-request
        /// outpoint — the correction criterion is the input kind, never the
        /// current fee value.
        #[tokio::test]
        async fn test_live_write_path_recomputes_fee_for_phase2_with_plain_inputs() {
            let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
            // Real consensus secondary_epoch_reward; the live write path needs
            // it for the per-block miner secondary split.
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            let indexer = indexer_for_live_write_test(store.clone());

            for setup_block in phase_setup_blocks() {
                write_live_block(&indexer, setup_block).await.unwrap();
            }

            // Block 103: completion tx (0xd3) consumes the request outpoint
            // (1000 CKB) plus the plain change cell (1800 CKB). True fee is
            // 10 CKB (> compensation), so raw inputs (2800 CKB) exceed the
            // single output (2800 CKB + compensation - 10 CKB) and the parser
            // computes an undercounted placeholder of
            // 10 CKB - compensation = 1_02000000.
            let expected_fee: i64 = 10_00000000;
            let raw_inputs =
                i64::try_from(DEPOSIT_CAPACITY).unwrap() + i64::try_from(CHANGE_CAPACITY).unwrap();
            let output_capacity = raw_inputs + DAO_COMPENSATION - expected_fee;
            let completion_tx = TransactionView {
                hash: format!("0x{}", hex::encode([0xd3; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![
                    CellInput {
                        since: "0x0".to_string(),
                        previous_output: OutPoint {
                            tx_hash: format!("0x{}", hex::encode([0xd2; 32])),
                            index: "0x0".to_string(),
                        },
                    },
                    CellInput {
                        since: "0x0".to_string(),
                        previous_output: OutPoint {
                            tx_hash: format!("0x{}", hex::encode([0xd1; 32])),
                            index: "0x1".to_string(),
                        },
                    },
                ],
                outputs: vec![CellOutput {
                    capacity: format!("0x{output_capacity:x}"),
                    lock: lock_script(),
                    type_: None,
                }],
                outputs_data: vec!["0x".to_string()],
                witnesses: vec!["0x".to_string()],
            };
            let block_103 = block(
                103,
                10_200_000_000_000_000,
                vec![cellbase_tx(0xc3, 500_00000000), completion_tx],
            );
            write_live_block(&indexer, block_103).await.unwrap();

            assert_eq!(
                stored_fee(&store, [0xd3; 32]),
                expected_fee,
                "phase-2 tx with extra plain inputs must have its fee recomputed with compensation"
            );
        }

        // ---- Phase-1 and phase-2 inside ONE live batch ----
        //
        // A live catch-up writes up to 5,000 blocks per batch. On 2026-10-23
        // mainnet caught up 107,968 blocks in 24 such batches, and three
        // deposits whose withdraw request and withdrawal completion landed in
        // the same batch were left at phase 1 forever (completion blocks
        // 20,709,591 / 20,731,017 / 20,805,024, each with its request
        // 425-3,719 blocks earlier in the same batch). A request and its
        // completion can never share a block (the completion header-deps the
        // request block), but nothing stops them sharing a batch.

        /// Block 103: the completion tx (0xd3) spends the request cell
        /// `0xd2:0` into one plain output paying `expected_fee`.
        pub(super) fn completion_block(expected_fee: i64) -> BlockResponseWithCycles {
            let output_capacity =
                i64::try_from(DEPOSIT_CAPACITY).unwrap() + DAO_COMPENSATION - expected_fee;
            let completion_tx = TransactionView {
                hash: format!("0x{}", hex::encode([0xd3; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![CellInput {
                    since: "0x0".to_string(),
                    previous_output: OutPoint {
                        tx_hash: format!("0x{}", hex::encode([0xd2; 32])),
                        index: "0x0".to_string(),
                    },
                }],
                outputs: vec![CellOutput {
                    capacity: format!("0x{output_capacity:x}"),
                    lock: lock_script(),
                    type_: None,
                }],
                outputs_data: vec!["0x".to_string()],
                witnesses: vec!["0x".to_string()],
            };
            block(
                103,
                10_200_000_000_000_000,
                vec![cellbase_tx(0xc3, 500_00000000), completion_tx],
            )
        }

        fn stored_dao_entry(
            store: &CkbadgerStore,
            tx_hash: [u8; 32],
            output_index: i16,
        ) -> ckbadger_store::types::DaoDepositCacheEntry {
            let key = keys::encode_outpoint(&tx_hash, output_index);
            let raw = store
                .get_cf(store.cf_dao_deposits(), &key)
                .expect("dao_deposits read must not fail")
                .expect("DAO deposit entry must exist");
            bincode::deserialize(&raw).expect("decode DaoDepositCacheEntry")
        }

        fn live_dao_fixture_store() -> (Arc<CkbadgerStore>, Indexer) {
            let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            let indexer = indexer_for_live_write_test(store.clone());
            (store, indexer)
        }

        fn dao_live_agg_rows(store: &CkbadgerStore) -> Vec<(Vec<u8>, Vec<i128>)> {
            let mut rows = Vec::new();
            store
                .scan_derived_prefix(ckbadger_store::CF_DAO_LIVE_AGG, &[], |key, value| {
                    rows.push((key.to_vec(), value));
                    Ok(())
                })
                .unwrap();
            rows
        }

        fn dao_live_agg_meta(store: &CkbadgerStore) -> ckbadger_store::derive_ops::DeriveMeta {
            store
                .get_derive_meta(ckbadger_store::derive_ops::DAO_LIVE_AGG.name)
                .unwrap()
                .expect("dao_live_agg meta")
        }

        /// Clear the derived rows and derive them again from the store as it
        /// stands: the rows a from-scratch derivation produces at this tip.
        fn rederive_dao_live_agg(store: &CkbadgerStore) -> Vec<(Vec<u8>, Vec<i128>)> {
            let mut batch = StoreBatch::new(store);
            batch.put_derive_meta(
                ckbadger_store::derive_ops::DAO_LIVE_AGG.name,
                &ckbadger_store::derive_ops::DeriveMeta::not_started(0, 0),
            );
            batch.commit().unwrap();
            let states = crate::derive::derive_to_completion(store).unwrap();
            assert!(
                states.iter().all(|(_, state)| matches!(
                    state,
                    ckbadger_store::derive_ops::DeriveState::Complete { .. }
                )),
                "{states:?}"
            );
            dao_live_agg_rows(store)
        }

        fn epoch_of_block(
            store: &CkbadgerStore,
            block: i64,
        ) -> ckbadger_store::derive_ops::dao_live_agg::EpochPoint {
            let header = store.get_block_header(block).unwrap().unwrap();
            crate::derive::dao::header_epoch(&header, block).unwrap()
        }

        /// L1 (b)+(c): with the derivation complete before the DAO blocks, the
        /// live writer maintains `dao_live_agg`; the rows equal a from-scratch
        /// rebuild at every tip, do not depend on batch boundaries, and undo
        /// replay restores the rows of the block before at each step.
        #[tokio::test]
        async fn test_live_dao_aggregate_equals_rebuild_and_rolls_back_per_block() {
            use ckbadger_store::derive_ops::dao_live_agg;
            let _detectors =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let mut blocks = phase_setup_blocks();
            blocks.push(completion_block(527));

            let (unbatched, unbatched_indexer) = live_dao_fixture_store();
            crate::derive::derive_to_completion(unbatched.as_ref()).unwrap();
            assert!(dao_live_agg_meta(&unbatched)
                .is_complete(&ckbadger_store::derive_ops::DAO_LIVE_AGG));
            assert!(dao_live_agg_rows(&unbatched).is_empty());

            let mut rows_by_tip = Vec::new();
            for single in blocks.clone() {
                write_live_blocks_with_parser_script_deltas(&unbatched_indexer, vec![single])
                    .await
                    .unwrap();
                rows_by_tip.push(dao_live_agg_rows(&unbatched));
            }
            // Block 101 deposits DEPOSIT_CAPACITY; 102 requests it; 103 completes it.
            let capacity = i128::from(DEPOSIT_CAPACITY as i64);
            let lock_hash =
                crate::parser::script::ScriptParser::compute_script_hash(&lock_script());
            let deposit_epoch = epoch_of_block(&unbatched, 101);
            let request_epoch = epoch_of_block(&unbatched, 102);
            let mut after_deposit = vec![
                (dao_live_agg::global_key(), vec![capacity, 1, 0, 0]),
                (
                    dao_live_agg::depositor_key(&lock_hash).unwrap(),
                    vec![capacity, 1],
                ),
                (
                    dao_live_agg::phase0_epoch_key(deposit_epoch),
                    vec![capacity, 1],
                ),
            ];
            after_deposit.sort();
            let mut after_request = vec![
                (dao_live_agg::global_key(), vec![0, 0, capacity, 1]),
                (
                    dao_live_agg::phase1_epochs_key(deposit_epoch, request_epoch),
                    vec![capacity, 1],
                ),
            ];
            after_request.sort();
            assert_eq!(rows_by_tip[0], Vec::new(), "block 100 has no DAO cell");
            assert_eq!(
                rows_by_tip[1], after_deposit,
                "after the deposit (block 101)"
            );
            assert_eq!(
                rows_by_tip[2], after_request,
                "after the request (block 102)"
            );
            assert_eq!(
                rows_by_tip[3],
                Vec::new(),
                "the completion leaves no live DAO cell"
            );

            // One batch over the same blocks writes the same rows.
            let (batched, batched_indexer) = live_dao_fixture_store();
            crate::derive::derive_to_completion(batched.as_ref()).unwrap();
            write_live_blocks_with_parser_script_deltas(&batched_indexer, blocks[..3].to_vec())
                .await
                .unwrap();
            assert_eq!(
                dao_live_agg_rows(&batched),
                after_request,
                "one batch 100..=102"
            );

            // Undo replay restores each previous block's rows (fork points
            // inside the 100..=102 batch included).
            for (fork_point, expected) in [(101, &after_deposit), (100, &Vec::new())] {
                crate::derive::invalidate_for_rollback(batched.as_ref(), fork_point).unwrap();
                batched.rollback_to_block(fork_point).unwrap();
                assert!(
                    dao_live_agg_meta(&batched)
                        .is_complete(&ckbadger_store::derive_ops::DAO_LIVE_AGG),
                    "a rollback above the completion tip is the undo log's"
                );
                assert_eq!(
                    &dao_live_agg_rows(&batched),
                    expected,
                    "fork_point={fork_point}"
                );
            }

            // Live-maintained rows equal a from-scratch derivation at the tip.
            let (rebuilt, rebuilt_indexer) = live_dao_fixture_store();
            crate::derive::derive_to_completion(rebuilt.as_ref()).unwrap();
            write_live_blocks_with_parser_script_deltas(&rebuilt_indexer, blocks[..2].to_vec())
                .await
                .unwrap();
            let live = dao_live_agg_rows(&rebuilt);
            assert_eq!(live, after_deposit);
            assert_eq!(rederive_dao_live_agg(&rebuilt), live, "rebuild at tip 101");
            write_live_blocks_with_parser_script_deltas(&rebuilt_indexer, vec![blocks[2].clone()])
                .await
                .unwrap();
            let live = dao_live_agg_rows(&rebuilt);
            assert_eq!(rederive_dao_live_agg(&rebuilt), live, "rebuild at tip 102");
            assert_eq!(live, after_request);
        }

        /// L1 (d): rows written under an older `version` are cleared and
        /// derived again at startup.
        #[tokio::test]
        async fn test_dao_live_agg_version_bump_rebuilds_the_rows() {
            let _detectors =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let (store, indexer) = live_dao_fixture_store();
            write_live_blocks_with_parser_script_deltas(
                &indexer,
                phase_setup_blocks()[..2].to_vec(),
            )
            .await
            .unwrap();
            crate::derive::derive_to_completion(store.as_ref()).unwrap();
            let expected = dao_live_agg_rows(&store);
            assert_eq!(expected.len(), 3, "{expected:?}");
            let mut meta = dao_live_agg_meta(&store);
            meta.version -= 1;
            let mut batch = StoreBatch::new(store.as_ref());
            batch.put_derive_meta(ckbadger_store::derive_ops::DAO_LIVE_AGG.name, &meta);
            batch
                .put_derived_value(ckbadger_store::CF_DAO_LIVE_AGG, &[0x01; 33], Some(&[5, 5]))
                .unwrap();
            batch.commit().unwrap();
            crate::derive::derive_to_completion(store.as_ref()).unwrap();
            assert_eq!(dao_live_agg_rows(&store), expected);
            assert_eq!(
                dao_live_agg_meta(&store).version,
                ckbadger_store::derive_ops::DAO_LIVE_AGG.version
            );
        }

        /// The incident's shape: the deposit is committed by an earlier batch,
        /// then the withdraw request (block 102) and the withdrawal completion
        /// (block 103) are written by one batch. The completion must move the
        /// deposit to status 2 with its claimed compensation, and the
        /// completion tx must carry its true fee.
        #[tokio::test]
        async fn test_live_batch_completes_withdrawal_requested_in_same_batch() {
            let (store, indexer) = live_dao_fixture_store();
            let mut setup = phase_setup_blocks();
            let block_102 = setup.pop().unwrap();
            for setup_block in setup {
                write_live_block(&indexer, setup_block).await.unwrap();
            }
            let expected_fee: i64 = 527;
            write_live_blocks_with_entity_changes(
                &indexer,
                vec![block_102, completion_block(expected_fee)],
                TokenDailyChanges::new(),
            )
            .await
            .unwrap();

            let entry = stored_dao_entry(&store, [0xd1; 32], 0);
            assert_eq!(
                entry.status, 2,
                "a completion of a request written earlier in the same batch must complete the deposit: {entry:?}"
            );
            assert_eq!(entry.withdraw_request_block, Some(102));
            assert_eq!(entry.withdraw_request_tx, Some(vec![0xd2; 32]));
            assert_eq!(entry.withdraw_request_output_index, Some(0));
            assert_eq!(entry.withdraw_block, Some(103));
            assert_eq!(entry.withdraw_tx, Some(vec![0xd3; 32]));
            assert_eq!(entry.compensation, Some(DAO_COMPENSATION));
            assert_eq!(
                stored_fee(&store, [0xd3; 32]),
                expected_fee,
                "the completion's fee must include the compensation of a same-batch request"
            );
            let latest = store
                .get_latest_dao_statistics()
                .unwrap()
                .expect("DAO latest statistics are refreshed after the batch");
            assert_eq!(latest.active_deposits, 0, "{latest:?}");
            assert_eq!(latest.pending_withdrawal_capacity, 0, "{latest:?}");
            assert_eq!(latest.total_compensation_paid, i128::from(DAO_COMPENSATION));
            assert_eq!(latest.unclaimed_compensation, 0, "{latest:?}");
        }

        /// The store shape the 2026-10-23 incident left behind: the request
        /// cell is spent (the cell layer saw the completion) while the
        /// lifecycle still says phase 1. The next live batch must refuse to
        /// commit on top of it, as a pre-commit invariant, naming both counts.
        #[tokio::test]
        async fn test_live_batch_refuses_to_commit_over_a_lost_dao_completion() {
            let (store, indexer) = live_dao_fixture_store();
            let mut blocks = phase_setup_blocks();
            blocks.push(completion_block(527));
            for single in blocks {
                write_live_block(&indexer, single).await.unwrap();
            }
            assert_eq!(store.get_live_cell_summary().unwrap().unwrap().dao, 0);

            // Put the deposit back at phase 1, the way the pre-fix writer
            // left it.
            let completed = stored_dao_entry(&store, [0xd1; 32], 0);
            let lost = ckbadger_store::types::DaoDepositCacheEntry {
                status: 1,
                withdraw_block: None,
                withdraw_tx: None,
                withdraw_to_output_index: None,
                compensation: None,
                ..completed
            };
            let mut corrupt = ckbadger_store::batch::StoreBatch::new(store.as_ref());
            corrupt.put_dao_deposit(&keys::encode_outpoint(&[0xd1; 32], 0), &lost);
            corrupt.commit().unwrap();

            let err = write_live_block(
                &indexer,
                block(
                    104,
                    10_200_000_000_000_000,
                    vec![cellbase_tx(0xc4, 500_00000000)],
                ),
            )
            .await
            .unwrap_err();
            let invariant = err
                .downcast_ref::<PreCommitInvariantError>()
                .unwrap_or_else(|| panic!("expected a pre-commit invariant, got {err:#}"));
            assert_eq!(invariant.component, "DAO lifecycle vs live DAO cells");
            let msg = format!("{err:#}");
            assert!(msg.contains("at block 104"), "{msg}");
            assert!(msg.contains("committed requests=1"), "{msg}");
            assert!(msg.contains("live DAO-typed cells=0"), "{msg}");
            assert_eq!(
                store
                    .get_live_cell_summary()
                    .unwrap()
                    .unwrap()
                    .tip_block_number,
                103,
                "nothing of block 104 may commit"
            );
        }

        /// Every DAO-derived row the live path writes, plus the tx rows whose
        /// fee and activity depend on it, in key order.
        fn dao_rows(store: &CkbadgerStore) -> Vec<(&'static str, Vec<u8>, Vec<u8>)> {
            let mut rows = Vec::new();
            for (name, cf) in [
                ("dao_deposits", store.cf_dao_deposits()),
                ("dao_by_withdraw_tx", store.cf_dao_by_withdraw_tx()),
                ("dao_by_block", store.cf(ckbadger_store::CF_DAO_BY_BLOCK)),
                ("dao_by_lock_block", store.cf_dao_by_lock_block()),
                ("dao_by_status_block", store.cf_dao_by_status_block()),
                ("stats_dao", store.cf(ckbadger_store::CF_STATS_DAO)),
                ("stats_chain", store.cf_stats_chain()),
                ("stats_hodl", store.cf_stats_hodl()),
                ("stats_script", store.cf_stats_script()),
                ("stats_token", store.cf_stats_token()),
                ("stats_spore", store.cf_stats_spore()),
                ("stats_mnft", store.cf_stats_mnft()),
                ("stats_identity", store.cf_stats_identity()),
                // The completion's fee and its DAO activity classification
                // come from the same resolution.
                ("tx_index", store.cf_tx_index()),
                ("tx_actions", store.cf_tx_actions()),
            ] {
                for item in store.iterator_cf(cf, rocksdb::IteratorMode::Start) {
                    let (key, value) = item.expect("iterate DAO CF");
                    rows.push((name, key.to_vec(), value.to_vec()));
                }
            }
            rows
        }

        fn modeled_domain_rows(store: &CkbadgerStore) -> Vec<(&'static str, Vec<u8>, Vec<u8>)> {
            let mut rows = Vec::new();
            for &name in ckbadger_store::DOMAIN_CFS {
                // Sync progress includes wall-clock write times. Undo records
                // are keyed by the write batch's pre-images, so single and
                // multi-block commits legitimately encode different histories.
                // Both are exercised by the rollback/replay assertion below.
                if name == ckbadger_store::CF_SYNC_META
                    || name == ckbadger_store::CF_REORG_UNDO_LOG_BY_BLOCK
                {
                    continue;
                }
                for item in store.iterator_cf(store.cf(name), rocksdb::IteratorMode::Start) {
                    let (key, value) = item.expect("iterate domain CF");
                    rows.push((name, key.to_vec(), value.to_vec()));
                }
            }
            rows
        }

        fn assert_same_modeled_domain_rows(
            left: &CkbadgerStore,
            right: &CkbadgerStore,
            phase: &str,
        ) {
            let left = modeled_domain_rows(left);
            let right = modeled_domain_rows(right);
            for (left_row, right_row) in left.iter().zip(right.iter()) {
                assert_eq!(
                    left_row,
                    right_row,
                    "{phase}: first domain difference: left={}:0x{} ({} bytes), right={}:0x{} ({} bytes)",
                    left_row.0, hex::encode(&left_row.1), left_row.2.len(),
                    right_row.0, hex::encode(&right_row.1), right_row.2.len(),
                );
            }
            assert_eq!(left.len(), right.len(), "{phase}: domain row count differs");
        }

        /// The class assertion: one batch over blocks 100-103 (deposit,
        /// request AND completion inside it) must leave exactly the rows four
        /// single-block batches leave. Batch boundaries are an artefact of
        /// how fast the indexer caught up; no DAO fact may depend on them.
        #[tokio::test]
        async fn test_live_dao_rows_do_not_depend_on_batch_boundaries() {
            // `tx_actions` carries participants, which a concurrently
            // installed test detector would otherwise add to one store only.
            let _detectors =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let expected_fee: i64 = 527;
            let mut blocks = phase_setup_blocks();
            blocks.push(completion_block(expected_fee));
            // Two backward raw timestamps, including a completion whose raw
            // time crosses back over midnight. Canonical t* assigns that
            // completion to the request's new UTC+8 day on every batch shape.
            for (block, raw_ms) in blocks.iter_mut().zip([
                1_700_063_999_000u64,
                1_700_063_998_000,
                1_700_064_001_000,
                1_700_063_997_000,
            ]) {
                block.block.header.timestamp = format!("0x{raw_ms:x}");
            }

            let (unbatched, unbatched_indexer) = live_dao_fixture_store();
            for single in blocks.clone() {
                write_live_blocks_with_parser_script_deltas(&unbatched_indexer, vec![single])
                    .await
                    .unwrap();
            }
            let (batched, batched_indexer) = live_dao_fixture_store();
            write_live_blocks_with_parser_script_deltas(&batched_indexer, blocks.clone())
                .await
                .unwrap();

            for store in [&unbatched, &batched] {
                let before_midnight = store
                    .get_daily_block_stats("20231115")
                    .unwrap()
                    .expect("pre-midnight bucket");
                let after_midnight = store
                    .get_daily_block_stats("20231116")
                    .unwrap()
                    .expect("post-midnight bucket");
                assert_eq!(before_midnight.block_count, 2);
                assert_eq!(after_midnight.block_count, 2);
                let request = store.get_block_header(102).unwrap().unwrap();
                let completion = store.get_block_header(103).unwrap().unwrap();
                assert!(completion.timestamp < request.timestamp);
                assert_eq!(completion.chain_time_ms, request.chain_time_ms);
            }

            assert_eq!(stored_dao_entry(&unbatched, [0xd1; 32], 0).status, 2);
            assert_same_modeled_domain_rows(&unbatched, &batched, "live batch shapes");
            let unbatched_rows = dao_rows(&unbatched);
            let batched_rows = dao_rows(&batched);
            for (left, right) in unbatched_rows.iter().zip(batched_rows.iter()) {
                assert_eq!(
                    left,
                    right,
                    "DAO row differs between per-block and one-batch writes: cf={} key=0x{}",
                    left.0,
                    hex::encode(&left.1)
                );
            }
            assert_eq!(
                unbatched_rows.len(),
                batched_rows.len(),
                "DAO row sets differ in size: per-block={:?} one-batch={:?}",
                unbatched_rows
                    .iter()
                    .map(|(cf, key, _)| format!("{cf}:{}", hex::encode(key)))
                    .collect::<Vec<_>>(),
                batched_rows
                    .iter()
                    .map(|(cf, key, _)| format!("{cf}:{}", hex::encode(key)))
                    .collect::<Vec<_>>()
            );
            assert_eq!(stored_fee(&batched, [0xd3; 32]), expected_fee);
            assert_eq!(stored_fee(&unbatched, [0xd3; 32]), expected_fee);

            let cell_payloads = |store: &CkbadgerStore| {
                store
                    .iterator_cf(store.cf_cells(), rocksdb::IteratorMode::Start)
                    .map(|entry| {
                        let (key, value) = entry.unwrap();
                        (key.to_vec(), value.to_vec())
                    })
                    .collect::<Vec<_>>()
            };
            let immutable_cells_before = cell_payloads(&batched);
            assert!(!immutable_cells_before.is_empty());
            batched_indexer
                .writer
                .cleanup_batch_range(102, 103)
                .expect("roll back request and backward-time completion");
            let dao_code =
                hex::decode(crate::parser::dao::DAO_CODE_HASH.trim_start_matches("0x")).unwrap();
            // The DAO type script's usage is its pair's reference row (lane
            // rd/api-lock-names: the lumped `script_info` counters, seeded here
            // with 1,000 cells, are gone).
            let script_after_rollback = batched
                .get_script_reference_info(1, &dao_code)
                .unwrap()
                .unwrap();
            assert_eq!(
                script_after_rollback.type_live_cells_count, 1,
                "deposit is the sole surviving DAO type cell after rollback"
            );
            assert_eq!(cell_payloads(&batched), immutable_cells_before);
            batched_indexer
                .reconcile_hodl_tracker_with_tip(101)
                .unwrap();
            batched_indexer
                .reconcile_cell_dist_tracker_with_tip(101)
                .unwrap();
            batched_indexer.cell_cache.clear();
            write_live_blocks_with_parser_script_deltas(&batched_indexer, blocks[2..].to_vec())
                .await
                .expect("replay request and completion");
            let replayed_rows = dao_rows(&batched);
            for (replayed, expected) in replayed_rows.iter().zip(&unbatched_rows) {
                assert_eq!(
                    replayed,
                    expected,
                    "rollback/replay changed cf={} key=0x{}",
                    expected.0,
                    hex::encode(&expected.1)
                );
            }
            assert_eq!(replayed_rows.len(), unbatched_rows.len());
            assert_same_modeled_domain_rows(&unbatched, &batched, "rollback/replay");
            assert_eq!(cell_payloads(&batched), immutable_cells_before);
        }

        /// A day the live batch seals is written in its sealer block's scope
        /// (the next UTC+8 day's first block), so the block journal holds the
        /// row's previous value at that block; the batch writes nothing for
        /// its still-open last day, whose row is the DAO tip summary, written
        /// after the commit outside the journal.
        #[tokio::test]
        async fn a_sealed_dao_day_is_journaled_at_its_sealer_block() {
            let _detectors =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let mut blocks = phase_setup_blocks();
            blocks.push(completion_block(527));
            // Blocks 100-101 on 2023-11-15 UTC+8, 102-103 on 2023-11-16.
            for (block, raw_ms) in blocks.iter_mut().zip([
                1_700_063_998_000u64,
                1_700_063_999_000,
                1_700_064_001_000,
                1_700_064_002_000,
            ]) {
                block.block.header.timestamp = format!("0x{raw_ms:x}");
            }
            let (store, indexer) = live_dao_fixture_store();
            let day_key =
                |day: &[u8]| keys::encode_stats_key(keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT, day);
            let stats_dao = store.cf(ckbadger_store::CF_STATS_DAO);
            let open_at_99 = store.get_cf(stats_dao, &day_key(b"20231115")).unwrap();
            assert!(
                open_at_99.is_some(),
                "the fixture's tip summary wrote its open day at block 99"
            );

            write_live_blocks_with_parser_script_deltas(&indexer, blocks)
                .await
                .unwrap();

            assert_eq!(
                crate::db::writer::journal_test_support::journal_entries(
                    &store,
                    ckbadger_store::CF_STATS_DAO
                ),
                vec![(102, day_key(b"20231115"), open_at_99)],
                "the sealed day at its sealer block, nothing for the open day"
            );
            let open_day = store
                .get_cf(stats_dao, &day_key(b"20231116"))
                .unwrap()
                .expect("the tip summary's open-day row");
            let open_day_row: ckbadger_store::types::DaoDailySnapshot =
                bincode::deserialize(&open_day).unwrap();
            assert_eq!(open_day_row.withdrawals, 1, "the completion at 103");
            indexer.writer.refresh_latest_dao_statistics().unwrap();
            assert_eq!(
                store.get_cf(stats_dao, &day_key(b"20231116")).unwrap(),
                Some(open_day),
                "the open day's row is a function of the tip"
            );
        }

        /// A live batch continues the open-day row the DAO tip summary left
        /// at the store tip; a latest row observed at another block (a tip
        /// summary that did not run) fails the batch before anything commits.
        #[tokio::test]
        async fn live_dao_snapshot_rejects_an_open_day_row_not_observed_at_the_tip() {
            let (store, indexer) = live_dao_fixture_store();
            let stats_dao = store.cf(ckbadger_store::CF_STATS_DAO);
            let key = keys::encode_stats_key(keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT, b"20231115");
            let mut row: ckbadger_store::types::DaoDailySnapshot =
                bincode::deserialize(&store.get_cf(stats_dao, &key).unwrap().unwrap()).unwrap();
            row.total_issuance -= 1;
            store
                .put_cf(stats_dao, &key, &bincode::serialize(&row).unwrap())
                .unwrap();
            let error = write_live_block(
                &indexer,
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
            )
            .await
            .unwrap_err();
            assert!(
                format!("{error:#}").contains("is not the DAO tip summary of the store tip 99"),
                "{error:#}"
            );
            assert_eq!(
                store.get_sync_status().unwrap().tip_block_number,
                99,
                "nothing of block 100 may commit"
            );
        }

        #[tokio::test]
        async fn live_dao_snapshot_rejects_missing_prior_row() {
            let (store, indexer) = live_dao_fixture_store();
            let prior_date = ckbadger_common::stats_bucket::stats_day(1_699_999_999_000).unwrap();
            let key = ckbadger_store::keys::encode_stats_key(
                ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
                prior_date.format("%Y%m%d").to_string().as_bytes(),
            );
            store
                .delete_cf(store.cf(ckbadger_store::CF_STATS_DAO), &key)
                .unwrap();
            let earlier_date = ckbadger_common::stats_bucket::stats_day(1_699_900_000_000).unwrap();
            let earlier_key = ckbadger_store::keys::encode_stats_key(
                ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
                earlier_date.format("%Y%m%d").to_string().as_bytes(),
            );
            store
                .delete_cf(store.cf(ckbadger_store::CF_STATS_DAO), &earlier_key)
                .unwrap();
            let error = write_live_block(
                &indexer,
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
            )
            .await
            .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("missing prior DAO daily snapshot"),
                "{error:#}"
            );
        }

        #[tokio::test]
        async fn test_backward_midnight_live_stats_are_batch_independent() {
            assert_backward_midnight_live_stats(
                [-10_000, 2_000, -2_000, 10_000],
                [-10_000, 2_000, 2_000, 10_000],
                Some(1),
                3,
            )
            .await;
        }

        #[tokio::test]
        async fn quiet_block_advances_live_dao_day_before_backward_target_event() {
            assert_backward_midnight_live_stats(
                [2_000, -2_000, -1_000, 10_000],
                [2_000, 2_000, 2_000, 10_000],
                None,
                4,
            )
            .await;
        }

        async fn assert_backward_midnight_live_stats(
            raw_offsets: [i64; 4],
            expected_clock_offsets: [i64; 4],
            previous_day_blocks: Option<i32>,
            next_day_blocks: i32,
        ) {
            let _detectors =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let mut blocks = phase_setup_blocks();
            blocks.push(completion_block(527));
            let midnight = chrono::DateTime::parse_from_rfc3339("2026-10-23T16:00:00Z")
                .unwrap()
                .timestamp_millis();
            // Block 100 is funding-only: it has no DAO input or output. In
            // the quiet-block case it alone crosses midnight; the later DAO
            // deposit's raw timestamp still belongs to the preceding day.
            assert_eq!(blocks[0].block.transactions.len(), 1);
            assert_eq!(blocks[0].block.transactions[0].inputs.len(), 1);
            assert_eq!(
                blocks[0].block.transactions[0].inputs[0]
                    .previous_output
                    .index,
                "0xffffffff"
            );
            assert!(blocks[0].block.transactions[0]
                .outputs
                .iter()
                .all(|output| output.type_.is_none()));
            assert!(blocks[1]
                .block
                .transactions
                .iter()
                .flat_map(|tx| &tx.outputs)
                .any(|output| output
                    .type_
                    .as_ref()
                    .is_some_and(|script| script.code_hash == DAO_CODE_HASH)));
            for (block, offset) in blocks.iter_mut().zip(raw_offsets) {
                block.block.header.timestamp = format!("0x{:x}", midnight + offset);
            }

            let (single_store, single_indexer) = live_dao_fixture_store();
            for block in blocks.clone() {
                write_live_block(&single_indexer, block).await.unwrap();
            }
            let (batch_store, batch_indexer) = live_dao_fixture_store();
            // The rollback DAO boundary search spans genesis..tip. This live
            // fixture normally starts at block 99, so fill its earlier
            // canonical headers before exercising rollback/replay.
            let mut earlier = ckbadger_store::batch::StoreBatch::new(batch_store.as_ref());
            let parent = batch_store.get_block_header(99).unwrap().unwrap();
            for number in 0i64..99 {
                let mut header = parent.clone();
                header.hash = vec![number as u8; 32];
                earlier.put_block_header(number, &header);
            }
            earlier.commit().unwrap();
            write_live_blocks_with_entity_changes(
                &batch_indexer,
                blocks.clone(),
                TokenDailyChanges::new(),
            )
            .await
            .unwrap();

            let assert_clocks_and_dao_bucket = |store: &CkbadgerStore| {
                for (index, (&raw_offset, &clock_offset)) in
                    raw_offsets.iter().zip(&expected_clock_offsets).enumerate()
                {
                    let number = 100 + index as i64;
                    let header = store.get_block_header(number).unwrap().unwrap();
                    assert_eq!(
                        header.timestamp,
                        midnight + raw_offset,
                        "raw header time at {number}"
                    );
                    assert_eq!(
                        header.chain_time_ms,
                        midnight + clock_offset,
                        "canonical clock at {number}"
                    );
                }
                let deposit = stored_dao_entry(store, [0xd1; 32], 0);
                assert_eq!(
                    deposit.deposit_chain_time_ms,
                    midnight + expected_clock_offsets[1]
                );
                let day = store.get_dao_daily_snapshot("20261024").unwrap().unwrap();
                assert_eq!(
                    day.new_deposits, 1,
                    "the deposit belongs to the clock's day"
                );
                assert_eq!(day.cumulative_deposit_amount, i128::from(DEPOSIT_CAPACITY));
            };
            assert_clocks_and_dao_bucket(&single_store);
            assert_clocks_and_dao_bucket(&batch_store);

            let rows = |store: &CkbadgerStore| {
                [
                    (
                        ckbadger_store::CF_STATS_CHAIN,
                        store.cf(ckbadger_store::CF_STATS_CHAIN),
                    ),
                    (
                        ckbadger_store::CF_STATS_DAO,
                        store.cf(ckbadger_store::CF_STATS_DAO),
                    ),
                ]
                .into_iter()
                .flat_map(|(name, cf)| {
                    store
                        .iterator_cf(cf, rocksdb::IteratorMode::Start)
                        .map(|row| {
                            let (key, value) = row.unwrap();
                            ((name, key.to_vec()), value.to_vec())
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
            };
            let single_rows = rows(&single_store)
                .into_iter()
                .collect::<std::collections::BTreeMap<_, _>>();
            let batch_rows = rows(&batch_store)
                .into_iter()
                .collect::<std::collections::BTreeMap<_, _>>();
            for (key, single_value) in &single_rows {
                if Some(single_value) != batch_rows.get(key)
                    && key.0 == ckbadger_store::CF_STATS_DAO
                {
                    panic!(
                        "DAO differential at key 0x{}: per_block={:?} one_batch={:?}",
                        hex::encode(&key.1),
                        single_store.get_dao_daily_snapshot("20261024").unwrap(),
                        batch_store.get_dao_daily_snapshot("20261024").unwrap()
                    );
                }
                assert_eq!(
                    Some(single_value),
                    batch_rows.get(key),
                    "different stats row: cf={} key=0x{}",
                    key.0,
                    hex::encode(&key.1)
                );
            }
            assert_eq!(
                single_rows.len(),
                batch_rows.len(),
                "different stats row count"
            );
            assert_eq!(
                single_store
                    .get_daily_block_stats("20261023")
                    .unwrap()
                    .map(|day| day.block_count),
                previous_day_blocks
            );
            assert_eq!(
                single_store
                    .get_daily_block_stats("20261024")
                    .unwrap()
                    .unwrap()
                    .block_count,
                next_day_blocks
            );

            let cells = |store: &CkbadgerStore| {
                store
                    .iterator_cf(store.cf_cells(), rocksdb::IteratorMode::Start)
                    .map(|row| {
                        let (key, value) = row.unwrap();
                        (key.to_vec(), value.to_vec())
                    })
                    .collect::<Vec<_>>()
            };
            let append_before = cells(&batch_store);
            batch_store.rollback_to_block(101).unwrap();
            assert_eq!(
                cells(&batch_store),
                append_before,
                "rollback must preserve CF_CELLS bytes"
            );
            batch_indexer.reconcile_hodl_tracker_with_tip(101).unwrap();
            batch_indexer
                .reconcile_cell_dist_tracker_with_tip(101)
                .unwrap();
            batch_indexer.cell_cache.clear();
            write_live_blocks_with_entity_changes(
                &batch_indexer,
                blocks[2..].to_vec(),
                TokenDailyChanges::new(),
            )
            .await
            .unwrap();
            assert_eq!(
                cells(&batch_store),
                append_before,
                "replay must preserve existing CF_CELLS bytes"
            );
            assert_clocks_and_dao_bucket(&batch_store);
            let replayed_rows = rows(&batch_store)
                .into_iter()
                .collect::<std::collections::BTreeMap<_, _>>();
            for (key, expected) in &single_rows {
                assert_eq!(
                    replayed_rows.get(key),
                    Some(expected),
                    "rollback/replay stats differ: cf={} key=0x{}",
                    key.0,
                    hex::encode(&key.1)
                );
            }
            assert_eq!(replayed_rows.len(), single_rows.len());
        }

        // ---- Phase 1a: participant-derived addr_txs rows ----

        pub(super) fn lock_script_b() -> Script {
            Script {
                code_hash: SECP_CODE_HASH.to_string(),
                hash_type: "type".to_string(),
                args: format!("0x{}", "02".repeat(20)),
            }
        }

        pub(super) fn lock_script_c() -> Script {
            Script {
                code_hash: SECP_CODE_HASH.to_string(),
                hash_type: "type".to_string(),
                args: format!("0x{}", "03".repeat(20)),
            }
        }

        /// Spend `prev_tx`'s output 0 into `to`, keeping a 1 CKB fee.
        pub(super) fn transfer_tx(
            hash_byte: u8,
            prev_tx_hash_byte: u8,
            capacity: u64,
            to: Script,
        ) -> TransactionView {
            TransactionView {
                hash: format!("0x{}", hex::encode([hash_byte; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![CellInput {
                    since: "0x0".to_string(),
                    previous_output: OutPoint {
                        tx_hash: format!("0x{}", hex::encode([prev_tx_hash_byte; 32])),
                        index: "0x0".to_string(),
                    },
                }],
                outputs: vec![CellOutput {
                    capacity: format!("0x{:x}", capacity),
                    lock: to,
                    type_: None,
                }],
                outputs_data: vec!["0x".to_string()],
                witnesses: vec![],
            }
        }

        /// The prefix the injected detector names. Deliberately unrelated to any
        /// lock in the fixtures, so it stays a standalone participant.
        pub(super) const NAMED_PREFIX: [u8; 20] = [0x77; 20];

        pub(super) fn naming_detectors(
        ) -> Vec<Box<dyn crate::db::writer::activities::ProtocolDetector>> {
            vec![Box::new(
                crate::db::writer::activities::test_detectors::NamingDetector {
                    id: ckbadger_store::types::ParticipantId::LockPrefix(NAMED_PREFIX),
                    delta_negative: false,
                    roles: ckbadger_store::types::participant_roles::OWNER_TO,
                },
            )]
        }

        fn addr_tx_keys(store: &CkbadgerStore) -> Vec<(Vec<u8>, i64, i32)> {
            let mut out = Vec::new();
            for item in store.iterator_cf(store.cf_addr_txs(), rocksdb::IteratorMode::Start) {
                let (key, _) = item.unwrap();
                let (lock_hash, block_num, tx_idx) =
                    ckbadger_store::keys::decode_addr_tx_key(&key).unwrap();
                out.push((lock_hash.to_vec(), block_num, tx_idx));
            }
            out.sort();
            out
        }

        pub(super) fn prefix_rows(
            store: &CkbadgerStore,
        ) -> Vec<([u8; 20], i64, i32, ckbadger_store::types::AddrTxValue)> {
            let mut out = Vec::new();
            for item in
                store.iterator_cf(store.cf_addr_txs_by_prefix(), rocksdb::IteratorMode::Start)
            {
                let (key, value) = item.unwrap();
                let (prefix, block_num, tx_idx) =
                    ckbadger_store::keys::decode_addr_tx_by_prefix_key(&key).unwrap();
                out.push((
                    prefix,
                    block_num,
                    tx_idx,
                    bincode::deserialize(&value).unwrap(),
                ));
            }
            out.sort_by_key(|(p, b, t, _)| (*p, *b, *t));
            out
        }

        /// Every `CF_ADDR_PREFIX_STATS` block journal entry, as (block,
        /// previous_value).
        fn prefix_stats_journal_entries(store: &CkbadgerStore) -> Vec<(i64, Option<Vec<u8>>)> {
            crate::db::writer::journal_test_support::journal_entries(
                store,
                ckbadger_store::CF_ADDR_PREFIX_STATS,
            )
            .into_iter()
            .map(|(block, key, previous)| {
                assert_eq!(key, NAMED_PREFIX.to_vec());
                (block, previous)
            })
            .collect()
        }

        /// A detector that names lock A's 20-byte prefix in every non-cellbase
        /// transaction, whether or not A holds a cell there.
        fn naming_lock_a_detectors() -> Vec<Box<dyn crate::db::writer::activities::ProtocolDetector>>
        {
            let lock_a = crate::parser::ScriptParser::compute_script_hash(&lock_script());
            vec![Box::new(
                crate::db::writer::activities::test_detectors::NamingDetector {
                    id: ckbadger_store::types::ParticipantId::prefix(&lock_a[..20])
                        .expect("20-byte prefix"),
                    delta_negative: false,
                    roles: ckbadger_store::types::participant_roles::OWNER_TO,
                },
            )]
        }

        /// R2 forward pin (plan Task 1.4): `addr_balance.last_activity` moves only
        /// on cell participation. Being NAMED by a protocol in a transaction in
        /// which the address holds no cell leaves it where it was — the rule the
        /// stage 9a rollback repair must reproduce. (The address deltas come
        /// from the harness's mirror of the parser's cell-derived pass; what
        /// this pins is that the write path adds nothing from named rows.)
        #[tokio::test]
        async fn named_only_participation_does_not_move_last_activity() {
            let _guard = crate::db::writer::activities::test_detector_override::install(
                naming_lock_a_detectors,
            );
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            let lock_a = crate::parser::ScriptParser::compute_script_hash(&lock_script());
            let prefix_a: [u8; 20] = lock_a[..20].try_into().unwrap();

            // Block 100: the cellbase funds A, and A's cell moves on to B.
            write_live_block(
                &indexer,
                block(
                    100,
                    AR_DEPOSIT,
                    vec![
                        cellbase_tx(0xc0, FUNDING_CAPACITY),
                        transfer_tx(0xd0, 0xc0, FUNDING_CAPACITY - 100_000_000, lock_script_b()),
                    ],
                ),
            )
            .await
            .unwrap();
            // Block 101: the cellbase pays A (a cell participation, tx 0); then
            // B -> C, where A holds no cell but is named by the detector (tx 1).
            write_live_block(
                &indexer,
                block(
                    101,
                    AR_DEPOSIT,
                    vec![
                        cellbase_tx(0xc1, 100_000_000),
                        transfer_tx(0xd1, 0xd0, FUNDING_CAPACITY - 200_000_000, lock_script_c()),
                    ],
                ),
            )
            .await
            .unwrap();

            assert!(
                prefix_rows(&store)
                    .iter()
                    .any(|(p, b, t, _)| (*p, *b, *t) == (prefix_a, 101, 1)),
                "A is a named participant of 0xd1: {:?}",
                prefix_rows(&store)
            );
            let balance = store.get_addr_balance(&lock_a).unwrap().expect("A");
            // 0xc1 is block 101's cellbase (tx 0); the naming tx 0xd1 is tx 1.
            assert_eq!(
                (balance.last_activity_block, balance.last_activity_tx_idx),
                (101, 0),
                "last_activity is A's last CELL participation, not the naming tx 0xd1"
            );
            assert_ne!(balance.last_activity_tx_idx, 1);
            assert_eq!(
                balance.txs_count, 3,
                "txs_count counts cell participations only"
            );
        }

        /// Plan Task 5.7: a `cleanup_batch_range` (CleanupAndRetry) once fell
        /// back to whole-CF scans of `addr_txs`. The journal rollback reads no
        /// `addr_txs` row at all: the rolled-back block's rows go with its
        /// journal entries.
        #[tokio::test]
        async fn cleanup_batch_range_reads_no_addr_txs_rows() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            seed_pre_parent_header(store.as_ref());

            // Address history the cleanup has no business reading: 300 rows of
            // unrelated locks, all below the cleanup range.
            const NOISE: u64 = 300;
            {
                let mut batch = ckbadger_store::batch::StoreBatch::new(store.as_ref());
                for i in 0..NOISE {
                    let mut lock = [0x90u8; 32];
                    lock[..8].copy_from_slice(&i.to_le_bytes());
                    batch.put_addr_tx(
                        &lock,
                        50,
                        0,
                        &ckbadger_store::types::AddrTxValue::new(1, false, true, 0),
                    );
                }
                batch.commit().unwrap();
            }

            for b in [
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                block(
                    101,
                    AR_DEPOSIT,
                    vec![
                        cellbase_tx(0xc1, 100_000_000),
                        transfer_tx(0xd1, 0xc0, FUNDING_CAPACITY - 100_000_000, lock_script_b()),
                    ],
                ),
                block(
                    102,
                    AR_DEPOSIT,
                    vec![
                        cellbase_tx(0xc2, 100_000_000),
                        transfer_tx(0xd2, 0xd1, FUNDING_CAPACITY - 200_000_000, lock_script_c()),
                    ],
                ),
            ] {
                write_live_block(&indexer, b).await.unwrap();
            }

            store.reset_read_call_counters();
            let result = indexer
                .writer
                .cleanup_batch_range(102, 102)
                .expect("cleanup of the last batch");
            assert_eq!(result.blocks_removed, 1);
            let scanned = store.iterated_rows(ckbadger_store::CF_ADDR_TXS);
            assert!(
                scanned < NOISE,
                "the cleanup read {scanned} CF_ADDR_TXS rows; it must not scan the {NOISE} \
                 unrelated ones"
            );
            assert!(
                !addr_tx_keys(&store)
                    .iter()
                    .any(|(_, block, _)| *block > 101),
                "block 102's rows are gone"
            );
        }

        /// Lane rd/api-lock-names (domain store): CKB names a script by the pair
        /// (code hash, hash type). A live batch used to sum every cell of a code
        /// hash into one `script_info` row, whatever its hash type, so a cell
        /// locked by the default lock's code hash by `data` was counted as the
        /// default lock's. Live sync writes no `script_info` row now (the row is
        /// the registry's label of one pair, label import's alone), and each
        /// pair's usage is its own `script_reference_info` row.
        #[tokio::test]
        async fn live_batch_writes_no_script_info_row_and_counts_each_pair_apart() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            seed_pre_parent_header(store.as_ref());
            let by_data = Script {
                code_hash: SECP_CODE_HASH.to_string(),
                hash_type: "data".to_string(),
                args: format!("0x{}", "04".repeat(20)),
            };
            for b in [
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                block(
                    101,
                    AR_DEPOSIT,
                    vec![
                        cellbase_tx(0xc1, FUNDING_CAPACITY),
                        transfer_tx(0xd1, 0xc0, FUNDING_CAPACITY - 100_000_000, by_data),
                    ],
                ),
            ] {
                write_live_block(&indexer, b).await.unwrap();
            }

            let rows = store
                .iterator_cf(store.cf_script_info(), rocksdb::IteratorMode::Start)
                .count();
            assert_eq!(rows, 0, "live sync writes no script_info row");
            let secp = hex::decode(SECP_CODE_HASH.trim_start_matches("0x")).unwrap();
            let by_type = store.get_script_reference_info(1, &secp).unwrap().unwrap();
            assert_eq!(
                (by_type.lock_cells_count, by_type.lock_live_cells_count),
                (2, 1),
                "the default lock: two cellbase outputs, one spent"
            );
            let by_data = store.get_script_reference_info(0, &secp).unwrap().unwrap();
            assert_eq!(
                (by_data.lock_cells_count, by_data.lock_live_cells_count),
                (1, 1),
                "the code hash by data: its one output, counted as itself"
            );
            assert_eq!(
                by_data.lock_owned_capacity_sum,
                i128::from(FUNDING_CAPACITY - 100_000_000)
            );
        }

        /// A lock the injected detector names by its FULL hash. Deliberately a
        /// lock no fixture cell uses.
        fn lock_named_hash() -> [u8; 32] {
            [0x7b; 32]
        }

        fn naming_full_lock_detectors(
        ) -> Vec<Box<dyn crate::db::writer::activities::ProtocolDetector>> {
            vec![Box::new(
                crate::db::writer::activities::test_detectors::NamingDetector {
                    id: ckbadger_store::types::ParticipantId::Lock(lock_named_hash()),
                    delta_negative: false,
                    roles: ckbadger_store::types::participant_roles::OWNER_TO,
                },
            )]
        }

        /// Plan Task 5.4 — ANALYSIS ONLY, pins today's behaviour (no protocol
        /// names a party by its full lock hash yet; `.cell` uses prefixes).
        ///
        /// A party named as `ParticipantId::Lock(X)` that holds no cell in the
        /// transaction becomes a standalone `Lock` participant with a zero CKB
        /// position, and gets a `CF_ADDR_TXS` row — while nothing counts that
        /// participation: `addr_balance(X)` does not exist (address deltas are
        /// cell-derived) and `addr_prefix_stats` counts `LockPrefix` rows only.
        /// Rolling the block back then reverses X's `txs_count` by the deleted
        /// `CF_ADDR_TXS` row, which the forward path never added: see the
        /// report for the proposed rule.
        #[tokio::test]
        async fn a_lock_named_party_with_no_cell_gets_an_uncounted_addr_tx_row() {
            let _guard = crate::db::writer::activities::test_detector_override::install(
                naming_full_lock_detectors,
            );
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            seed_pre_parent_header(store.as_ref());
            write_live_block(
                &indexer,
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
            )
            .await
            .unwrap();
            write_live_block(
                &indexer,
                block(
                    101,
                    AR_DEPOSIT,
                    vec![
                        cellbase_tx(0xc1, 100_000_000),
                        transfer_tx(0xd1, 0xc0, FUNDING_CAPACITY - 100_000_000, lock_script_b()),
                    ],
                ),
            )
            .await
            .unwrap();

            let named = lock_named_hash().to_vec();
            let actions = store
                .get_tx_actions(101, 1, &[0xd1u8; 32])
                .unwrap()
                .expect("tx actions");
            let party = actions
                .participants
                .iter()
                .find(|p| p.id == ckbadger_store::types::ParticipantId::Lock(lock_named_hash()))
                .expect("the named lock is a standalone participant");
            assert_eq!(party.ckb_delta, 0);
            assert!(
                addr_tx_keys(&store).contains(&(named.clone(), 101, 1)),
                "it gets a CF_ADDR_TXS row"
            );
            assert!(
                store.get_addr_balance(&named).unwrap().is_none(),
                "no addr_balance counts that row"
            );
            assert!(prefix_rows(&store).is_empty(), "and it is not a prefix row");

            // The defect this test pinned (the old rollback derived the
            // CF_ADDR_TXS keys to delete from the rolled-back cells' locks, so
            // a row of a lock that holds no cell outlived its block) is gone:
            // the row is journaled in its block like every addr_txs row.
            store.rollback_to_block(100).unwrap();
            assert!(
                !addr_tx_keys(&store).contains(&(named.clone(), 101, 1)),
                "the Lock-named row goes with the rollback of its block"
            );
            assert!(store.get_addr_balance(&named).unwrap().is_none());
        }

        #[tokio::test]
        async fn live_writes_rows_for_every_participant_and_counts_prefix_participations() {
            let _guard =
                crate::db::writer::activities::test_detector_override::install(naming_detectors);
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();

            let lock_a = crate::parser::ScriptParser::compute_script_hash(&lock_script());
            let lock_b = crate::parser::ScriptParser::compute_script_hash(&lock_script_b());

            // Block 100 funds lock A through its cellbase.
            write_live_block(
                &indexer,
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
            )
            .await
            .unwrap();

            // Block 101: cellbase + a transfer A -> B. The injected detector
            // names a party that holds no cell anywhere in the transaction.
            write_live_block(
                &indexer,
                block(
                    101,
                    AR_DEPOSIT,
                    vec![
                        cellbase_tx(0xc1, 100_000_000),
                        transfer_tx(0xd1, 0xc0, FUNDING_CAPACITY - 100_000_000, lock_script_b()),
                    ],
                ),
            )
            .await
            .unwrap();

            assert_eq!(
                addr_tx_keys(&store),
                vec![
                    (lock_a.clone(), 100, 0),
                    (lock_a.clone(), 101, 0),
                    (lock_a.clone(), 101, 1),
                    (lock_b.clone(), 101, 1),
                ],
                "one addr_txs row per cell participant, cellbase included"
            );

            let prefix = prefix_rows(&store);
            assert_eq!(prefix.len(), 1, "exactly the named party's row: {prefix:?}");
            assert_eq!(
                (prefix[0].0, prefix[0].1, prefix[0].2),
                (NAMED_PREFIX, 101, 1)
            );
            assert_eq!(
                prefix[0].3.flags,
                ckbadger_store::types::AddrTxValue::TX_TYPE_NAMED
            );
            assert_eq!(prefix[0].3.capacity_change, 0);
            assert_ne!(prefix[0].3.tags & ckbadger_store::types::TAG_IDENTITY, 0);
            assert_ne!(prefix[0].3.tags & ckbadger_store::types::TAG_PROTOCOL, 0);

            assert_eq!(
                store
                    .get_addr_prefix_stats(&NAMED_PREFIX)
                    .unwrap()
                    .unwrap()
                    .txs_count,
                1
            );
            assert_eq!(
                store.get_addr_balance(&lock_a).unwrap().unwrap().txs_count,
                3,
                "addr_balance keeps counting only cell participations"
            );
            assert_eq!(
                store
                    .address_tx_count(&lock_a.clone().try_into().unwrap())
                    .unwrap(),
                3
            );

            // Unique-address sets never carry a named prefix.
            let date =
                ckbadger_store::keys::timestamp_ms_to_date(1_700_000_000_000i64 + 101 * 1000)
                    .to_string();
            // The day's addresses: live writes one row per address.
            let set = store
                .get_activity_bucket_addrs(ckbadger_store::keys::ActivityBucketKind::Daily, &date)
                .unwrap();
            let mut expected = std::collections::BTreeSet::new();
            expected.insert(<[u8; 32]>::try_from(lock_a.as_slice()).unwrap());
            expected.insert(<[u8; 32]>::try_from(lock_b.as_slice()).unwrap());
            assert_eq!(set, expected);

            assert_eq!(
                prefix_stats_journal_entries(&store),
                vec![(101, None)],
                "the block journal records the counter's creation in the naming block"
            );
        }

        #[tokio::test]
        async fn live_second_block_increments_prefix_stats() {
            let _guard =
                crate::db::writer::activities::test_detector_override::install(naming_detectors);
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();

            write_live_block(
                &indexer,
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
            )
            .await
            .unwrap();
            write_live_block(
                &indexer,
                block(
                    101,
                    AR_DEPOSIT,
                    vec![
                        cellbase_tx(0xc1, 100_000_000),
                        transfer_tx(0xd1, 0xc0, FUNDING_CAPACITY - 100_000_000, lock_script_b()),
                    ],
                ),
            )
            .await
            .unwrap();
            write_live_block(
                &indexer,
                block(
                    102,
                    AR_DEPOSIT,
                    vec![
                        cellbase_tx(0xc2, 100_000_000),
                        transfer_tx(0xd2, 0xd1, FUNDING_CAPACITY - 200_000_000, lock_script_c()),
                    ],
                ),
            )
            .await
            .unwrap();

            assert_eq!(
                store
                    .get_addr_prefix_stats(&NAMED_PREFIX)
                    .unwrap()
                    .unwrap()
                    .txs_count,
                2
            );
            assert_eq!(
                prefix_stats_journal_entries(&store),
                vec![
                    (101, None),
                    (
                        102,
                        Some(
                            bincode::serialize(&ckbadger_store::types::AddrPrefixStats {
                                txs_count: 1
                            })
                            .unwrap()
                        )
                    ),
                ],
                "the block journal holds the counter's value at the end of the previous block"
            );
        }

        /// One batch, three blocks: the prefix is named in block 1 and block 3.
        /// Rolling back into the middle of that batch must leave the counter
        /// equal to the prefix rows that survive — a batch-granular undo
        /// pre-image (recorded on the batch's FIRST touching block) is never
        /// replayed for a fork point above that block, so it cannot do this.
        #[tokio::test]
        async fn rollback_into_a_multi_block_batch_leaves_prefix_stats_equal_to_surviving_rows() {
            let _guard =
                crate::db::writer::activities::test_detector_override::install(naming_detectors);
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            seed_pre_parent_header(store.as_ref());

            // Funding batch: cellbase only, so no participant is named yet.
            write_live_block(
                &indexer,
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
            )
            .await
            .unwrap();

            // ONE batch covering blocks 101..103. Block 102 carries a cellbase
            // only, so the injected detector names the prefix exactly twice:
            // once in the batch's first block, once in its last.
            write_live_blocks_with_entity_changes(
                &indexer,
                vec![
                    block(
                        101,
                        AR_DEPOSIT,
                        vec![
                            cellbase_tx(0xc1, 100_000_000),
                            transfer_tx(
                                0xd1,
                                0xc0,
                                FUNDING_CAPACITY - 100_000_000,
                                lock_script_b(),
                            ),
                        ],
                    ),
                    block(102, AR_DEPOSIT, vec![cellbase_tx(0xc2, 100_000_000)]),
                    block(
                        103,
                        AR_DEPOSIT,
                        vec![
                            cellbase_tx(0xc3, 100_000_000),
                            transfer_tx(
                                0xd3,
                                0xd1,
                                FUNDING_CAPACITY - 300_000_000,
                                lock_script_c(),
                            ),
                        ],
                    ),
                ],
                TokenDailyChanges::new(),
            )
            .await
            .unwrap();

            assert_eq!(
                store
                    .get_addr_prefix_stats(&NAMED_PREFIX)
                    .unwrap()
                    .unwrap()
                    .txs_count,
                2,
                "both named participations are counted"
            );
            assert_eq!(
                prefix_rows(&store)
                    .iter()
                    .map(|(p, b, t, _)| (*p, *b, *t))
                    .collect::<Vec<_>>(),
                vec![(NAMED_PREFIX, 101, 1), (NAMED_PREFIX, 103, 1)]
            );

            // Fork at 102: block 103's row goes, block 101's stays.
            store.rollback_to_block(102).unwrap();

            assert_eq!(
                prefix_rows(&store)
                    .iter()
                    .map(|(p, b, t, _)| (*p, *b, *t))
                    .collect::<Vec<_>>(),
                vec![(NAMED_PREFIX, 101, 1)],
                "only the rolled-back block's prefix row is deleted"
            );
            assert_eq!(
                store
                    .get_addr_prefix_stats(&NAMED_PREFIX)
                    .unwrap()
                    .unwrap()
                    .txs_count,
                1,
                "the counter must equal the surviving prefix rows"
            );

            // Fork at 100: the last row goes, and a zero counter is no row.
            store.rollback_to_block(100).unwrap();
            assert!(
                prefix_rows(&store).is_empty(),
                "every prefix row is rolled back"
            );
            assert_eq!(
                store.get_addr_prefix_stats(&NAMED_PREFIX).unwrap(),
                None,
                "a counter that reaches zero is deleted, not stored as 0"
            );
        }
    }

    /// `.cell` names through the real live write path.
    ///
    /// The registration is the testnet transaction 0x89191ea4… replayed as a
    /// two-block chain: block 101 creates the ring predecessor `maria`, block
    /// 102 is the registration that relinks it and creates `joaom`. Every name
    /// cell's data and its own-index witness are the bytes the node served.
    pub(crate) mod dotcell_live {
        use super::live_dao_fee::{
            block, cellbase_tx, lock_script, prefix_rows, AR_DEPOSIT, FUNDING_CAPACITY,
        };
        use super::*;
        use crate::parser::test_helpers::real_dotcell as fixture;
        use crate::parser::DotCellParser;
        use crate::rpc::{CellInput, CellOutput, OutPoint, Script, TransactionView};

        pub(crate) fn account_type_script() -> Script {
            Script {
                code_hash: fixture::ACCOUNT_TYPE_CODE_HASH_TESTNET.to_string(),
                hash_type: "type".to_string(),
                args: fixture::NAMESPACE_ARGS_TESTNET.to_string(),
            }
        }

        fn account_lock_script() -> Script {
            Script {
                code_hash: fixture::ACCOUNT_LOCK_CODE_HASH_TESTNET.to_string(),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            }
        }

        fn name_output(capacity: u64) -> CellOutput {
            CellOutput {
                capacity: format!("0x{capacity:x}"),
                lock: account_lock_script(),
                type_: Some(account_type_script()),
            }
        }

        fn plain_output(capacity: u64) -> CellOutput {
            CellOutput {
                capacity: format!("0x{capacity:x}"),
                lock: lock_script(),
                type_: None,
            }
        }

        fn input(prev_hash_byte: u8, index: u32) -> CellInput {
            CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: format!("0x{}", hex::encode([prev_hash_byte; 32])),
                    index: format!("0x{index:x}"),
                },
            }
        }

        const NAME_CAPACITY: u64 = 240_00000000;

        /// The pre-state of `maria`, exactly as the node served the input cell
        /// the registration consumed.
        fn maria_pre_data() -> &'static str {
            fixture::T2_REGISTER_JOAOM.inputs[0].data
        }

        pub(crate) fn dotcell_registration_blocks() -> Vec<BlockResponseWithCycles> {
            // 100: cellbase funds the secp lock that pays for everything.
            let funding = block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]);

            // 101: create `maria` with its own records witness.
            let create_maria = TransactionView {
                hash: format!("0x{}", hex::encode([0xd1u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xc0, 0)],
                outputs: vec![
                    name_output(NAME_CAPACITY),
                    plain_output(FUNDING_CAPACITY - NAME_CAPACITY - 100_000_000),
                ],
                outputs_data: vec![maria_pre_data().to_string(), "0x".to_string()],
                witnesses: vec![fixture::T2_WITNESS_0.to_string(), "0x".to_string()],
            };

            // 102: the registration itself — `maria` relinks, `joaom` is born.
            let register_joaom = TransactionView {
                hash: format!("0x{}", hex::encode([0xd2u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xd1, 0), input(0xd1, 1)],
                outputs: vec![
                    name_output(NAME_CAPACITY),
                    name_output(NAME_CAPACITY),
                    plain_output(FUNDING_CAPACITY - 3 * NAME_CAPACITY - 300_000_000),
                ],
                outputs_data: vec![
                    fixture::T2_OUT0_DATA.to_string(),
                    fixture::T2_OUT1_DATA.to_string(),
                    "0x".to_string(),
                ],
                witnesses: vec![
                    fixture::T2_WITNESS_0.to_string(),
                    fixture::T2_WITNESS_1.to_string(),
                    "0x".to_string(),
                ],
            };

            vec![
                funding,
                block(
                    101,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc1, 100_000_000), create_maria],
                ),
                block(
                    102,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc2, 100_000_000), register_joaom],
                ),
            ]
        }

        pub(crate) fn maria_id() -> [u8; 20] {
            DotCellParser::derive_id("maria")
        }

        pub(crate) fn joaom_id() -> [u8; 20] {
            DotCellParser::derive_id("joaom")
        }

        /// Same chain plus the namespace's ring root, so a rollback has a
        /// `dotcell_ring` row to restore as well.
        pub(crate) fn dotcell_rollback_blocks() -> Vec<BlockResponseWithCycles> {
            let funding = block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]);

            // 101: the ring root and `maria`, each with its own-index witness.
            let create_root_and_maria = TransactionView {
                hash: format!("0x{}", hex::encode([0xe1u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xc0, 0)],
                outputs: vec![
                    name_output(192_00000000),
                    name_output(NAME_CAPACITY),
                    plain_output(FUNDING_CAPACITY - 192_00000000 - NAME_CAPACITY - 100_000_000),
                ],
                outputs_data: vec![
                    fixture::T1_RING_ROOT.outputs[0].data.to_string(),
                    fixture::T2_REGISTER_JOAOM.inputs[0].data.to_string(),
                    "0x".to_string(),
                ],
                witnesses: vec![
                    fixture::T1_RING_ROOT.witnesses[0].to_string(),
                    fixture::T2_WITNESS_0.to_string(),
                    "0x".to_string(),
                ],
            };

            // 102: the registration.
            let register_joaom = TransactionView {
                hash: format!("0x{}", hex::encode([0xe2u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xe1, 1), input(0xe1, 2)],
                outputs: vec![
                    name_output(NAME_CAPACITY),
                    name_output(NAME_CAPACITY),
                    plain_output(FUNDING_CAPACITY - 192_00000000 - 3 * NAME_CAPACITY - 300_000_000),
                ],
                outputs_data: vec![
                    fixture::T2_OUT0_DATA.to_string(),
                    fixture::T2_OUT1_DATA.to_string(),
                    "0x".to_string(),
                ],
                witnesses: vec![
                    fixture::T2_WITNESS_0.to_string(),
                    fixture::T2_WITNESS_1.to_string(),
                    "0x".to_string(),
                ],
            };

            vec![
                funding,
                block(
                    101,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc1, 100_000_000), create_root_and_maria],
                ),
                block(
                    102,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc2, 100_000_000), register_joaom],
                ),
            ]
        }

        #[tokio::test]
        async fn rollback_restores_dotcell_identity_owner_index_and_ring_after_fork() {
            use ckbadger_store::types::{IdentityExtra, DOTCELL_SENTINEL_COLLECTION};

            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = super::live_dao_fee::indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            // The post-rollback DAO snapshot recompute reads block N-1 of the
            // affected day's first block; date it a day earlier so block 99
            // stays that first block.
            super::live_dao_fee::seed_pre_parent_header(store.as_ref());
            for block in dotcell_rollback_blocks() {
                super::live_dao_fee::write_live_block(&indexer, block)
                    .await
                    .unwrap();
            }

            let namespace: [u8; 20] =
                crate::rpc::parse_hex_to_bytes(fixture::NAMESPACE_ARGS_TESTNET)
                    .try_into()
                    .unwrap();
            let maria_owner: [u8; 20] =
                crate::rpc::parse_hex_to_bytes("0x58e6c6f873af57732daae458be3c56c2c847b141")
                    .try_into()
                    .unwrap();
            let joaom_owner: [u8; 20] =
                crate::rpc::parse_hex_to_bytes("0x69e8165efb4cb3b2cd62300e7d16f41a1c65ceab")
                    .try_into()
                    .unwrap();
            assert!(store.get_identity(&joaom_id()).unwrap().is_some());
            assert!(store.get_dotcell_ring(&namespace).unwrap().is_some());

            // Fork at 101: the registration is undone, the predecessor goes
            // back to the `next` it had before it was relinked.
            store.rollback_to_block(101).unwrap();

            assert!(
                store.get_identity(&joaom_id()).unwrap().is_none(),
                "the registered name is gone"
            );
            let maria = store.get_identity(&maria_id()).unwrap().expect("maria");
            assert!(maria.is_live);
            match &maria.extra {
                IdentityExtra::DotCell {
                    next_id,
                    owner_hash20,
                    ..
                } => {
                    assert_eq!(
                        next_id.to_vec(),
                        crate::rpc::parse_hex_to_bytes(
                            "0x2cf2cdac7ab0e7b97f4b50475fb5ce1b32dfe711"
                        ),
                        "the ring relink is undone"
                    );
                    assert_eq!(*owner_hash20, maria_owner);
                }
                other => panic!("{other:?}"),
            }
            assert_eq!(
                store
                    .list_dotcell_names_by_owner20(&maria_owner, None, 10)
                    .unwrap(),
                vec![maria_id()]
            );
            assert!(
                store
                    .list_dotcell_names_by_owner20(&joaom_owner, None, 10)
                    .unwrap()
                    .is_empty(),
                "the rolled-back owner holds nothing"
            );
            assert_eq!(
                store
                    .get_dotcell_owner20_count(&DOTCELL_SENTINEL_COLLECTION, &maria_owner)
                    .unwrap(),
                1
            );
            assert_eq!(
                store
                    .get_dotcell_owner20_count(&DOTCELL_SENTINEL_COLLECTION, &joaom_owner)
                    .unwrap(),
                0
            );
            let agg = store
                .get_identity_collection_aggregate(&DOTCELL_SENTINEL_COLLECTION)
                .unwrap()
                .expect("aggregate survives");
            assert_eq!(agg.total_count, 1);
            assert_eq!(agg.live_count, 1);
            assert_eq!(agg.holders_count, 1);
            assert_eq!(agg.activities_count, 1);
            assert_eq!(
                store
                    .list_identity_collection_activities(
                        &DOTCELL_SENTINEL_COLLECTION,
                        10,
                        None,
                        None
                    )
                    .unwrap()
                    .len(),
                1
            );
            assert!(
                store
                    .get_spore_id_by_outpoint(&[0xe2u8; 32], 1)
                    .unwrap()
                    .is_none(),
                "the rolled-back name's outpoint row is gone"
            );
            let ring = store
                .get_dotcell_ring(&namespace)
                .unwrap()
                .expect("the ring root was created at 101 and survives");
            assert_eq!(ring.created_at_block, 101);

            // Fork at 100: nothing `.cell` is left.
            store.rollback_to_block(100).unwrap();
            assert!(store.get_identity(&maria_id()).unwrap().is_none());
            assert!(store
                .list_dotcell_names_by_owner20(&maria_owner, None, 10)
                .unwrap()
                .is_empty());
            assert_eq!(
                store.get_dotcell_ring(&namespace).unwrap(),
                None,
                "the ring row is deleted with the root cell that created it"
            );
            let agg = store
                .get_identity_collection_aggregate(&DOTCELL_SENTINEL_COLLECTION)
                .unwrap();
            assert!(
                agg.as_ref().is_none_or(|a| a.total_count == 0
                    && a.live_count == 0
                    && a.holders_count == 0
                    && a.activities_count == 0),
                "{agg:?}"
            );
        }

        /// PROTO-007/009: a from-genesis rebuild and an incremental sync must
        /// leave the same rows. Same blocks, both paths, byte-for-byte.
        #[tokio::test]
        async fn bulk_and_live_write_identical_dotcell_rows_for_real_registration() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let mut blocks = dotcell_registration_blocks();
            for (block, raw_ms) in
                blocks
                    .iter_mut()
                    .zip([1_700_000_001_000u64, 1_699_996_400_000, 1_700_003_601_000])
            {
                block.block.header.timestamp = format!("0x{raw_ms:x}");
            }

            let bulk = crate::sync::materialize_bulk_artifacts_for_test(&blocks)
                .expect("bulk build must index the registration");

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = super::live_dao_fee::indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            for block in blocks {
                super::live_dao_fee::write_live_block(&indexer, block)
                    .await
                    .unwrap();
            }
            let live = crate::sync::bulk_build::collect_dotcell_artifacts(store.as_ref())
                .expect("live rows");

            assert!(
                !live.identity_data.is_empty(),
                "the fixture must actually index names"
            );
            assert_eq!(
                live.identity_data, bulk.dotcell.identity_data,
                "identity_data rows differ between the two sync paths"
            );
            assert_eq!(
                live.identity_by_collection, bulk.dotcell.identity_by_collection,
                "identity_by_collection rows differ"
            );
            assert_eq!(
                live.identity_agg, bulk.dotcell.identity_agg,
                "aggregate differs"
            );
            assert_eq!(
                live.stats_identity, bulk.dotcell.stats_identity,
                "per-owner counters differ"
            );
            assert!(
                !live.stats_identity.is_empty(),
                "hourly .cell rows must be exercised"
            );
            assert_eq!(
                live.name_by_owner, bulk.dotcell.name_by_owner,
                "dotcell_name_by_owner rows differ"
            );
            assert_eq!(live.ring, bulk.dotcell.ring, "dotcell_ring rows differ");
            assert_eq!(
                live.outpoint_reverse_index, bulk.dotcell.outpoint_reverse_index,
                "outpoint reverse index rows differ"
            );
            assert_eq!(
                live.collection_activities, bulk.dotcell.collection_activities,
                "the .cell collection feed differs"
            );
        }

        /// The registration chain, with two Sale-Lock-coded outputs whose args
        /// are not a sale's 40 bytes appended to the registration. The chain
        /// accepts them: a lock script does not run when a cell is created.
        fn registration_blocks_with_junk_sale_lock_outputs() -> Vec<BlockResponseWithCycles> {
            let mut blocks = dotcell_registration_blocks();
            let register = &mut blocks[2].block.transactions[1];
            assert_eq!(register.hash, format!("0x{}", hex::encode([0xd2u8; 32])));
            for args in [String::from("0x"), format!("0x{}", "5a".repeat(39))] {
                register.outputs.push(CellOutput {
                    capacity: format!("0x{:x}", 61_00000000u64),
                    lock: Script {
                        code_hash: fixture::SALE_LOCK_CODE_HASH_TESTNET.to_string(),
                        hash_type: "type".to_string(),
                        args,
                    },
                    type_: None,
                });
                register.outputs_data.push("0x".to_string());
            }
            blocks
        }

        /// PROTO-011: a junk Sale Lock output halted both sync paths at its
        /// block, forever, on every node. Both must index the block, and agree.
        #[tokio::test]
        async fn junk_sale_lock_outputs_index_identically_on_both_paths() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = registration_blocks_with_junk_sale_lock_outputs();

            let bulk = crate::sync::materialize_bulk_artifacts_for_test(&blocks)
                .expect("bulk build must index a block with junk Sale Lock outputs");

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = super::live_dao_fee::indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            for block in blocks {
                super::live_dao_fee::write_live_block(&indexer, block)
                    .await
                    .expect("live sync must index a block with junk Sale Lock outputs");
            }

            let live_actions = store
                .get_tx_actions(102, 1, &[0xd2u8; 32])
                .unwrap()
                .expect("live tx actions for the registration");
            let bulk_actions = bulk
                .tx_actions_map
                .values()
                .find(|actions| actions.tx_hash == [0xd2u8; 32])
                .expect("bulk tx actions for the registration");
            assert_eq!(
                bincode::serialize(&live_actions).unwrap(),
                bincode::serialize(bulk_actions).unwrap(),
                "the two sync paths must write the same tx_actions row"
            );
            let register: Vec<_> = live_actions
                .protocol_actions
                .iter()
                .filter(|a| a.protocol == "dotcell")
                .map(|a| a.action.clone())
                .collect();
            assert_eq!(register, vec!["register".to_string()]);

            let (live_by_lock, live_by_prefix) =
                super::participant_rows_parity::live_rows(store.as_ref());
            assert_eq!(live_by_lock, bulk.addr_txs, "addr_txs rows differ");
            assert_eq!(
                live_by_prefix, bulk.addr_txs_by_prefix,
                "addr_txs_by_prefix rows differ"
            );
        }

        /// The registration chain with the new name's own-index witness
        /// dropped: a name cell whose records the strict decoder cannot find.
        fn registration_blocks_missing_the_new_names_witness() -> Vec<BlockResponseWithCycles> {
            let mut blocks = dotcell_registration_blocks();
            let register = &mut blocks[2].block.transactions[1];
            assert_eq!(register.hash, format!("0x{}", hex::encode([0xd2u8; 32])));
            register.witnesses.truncate(1);
            blocks
        }

        /// #10: a DotCell parse failure is deterministic. Live must stop the way
        /// bulk does — a pre-commit invariant, no cleanup, no retry — and both
        /// must say where: the same tx/output locator.
        #[tokio::test]
        async fn a_dotcell_parse_error_stops_live_like_bulk_with_the_same_locator() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = registration_blocks_missing_the_new_names_witness();
            let locator = format!("tx=0x{}, output_index=1", hex::encode([0xd2u8; 32]));

            let bulk_err = crate::sync::materialize_bulk_artifacts_for_test(&blocks)
                .expect_err("bulk build must stop on the malformed name cell");
            let bulk_msg = format!("{bulk_err:#}");
            assert!(bulk_msg.contains(&locator), "bulk: {bulk_msg}");

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = super::live_dao_fee::indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            let mut blocks = blocks.into_iter();
            for block in blocks.by_ref().take(2) {
                super::live_dao_fee::write_live_block(&indexer, block)
                    .await
                    .unwrap();
            }
            let live_err = super::live_dao_fee::write_live_block(&indexer, blocks.next().unwrap())
                .await
                .expect_err("live sync must stop on the malformed name cell");
            assert!(
                live_err.downcast_ref::<PreCommitInvariantError>().is_some(),
                "a deterministic parse failure must be a pre-commit invariant: {live_err:#}"
            );
            assert_eq!(
                crate::sync::pipeline::classify_batch_write_failure(&live_err),
                crate::sync::pipeline::BatchWriteFailurePolicy::FailFastPreCommitInvariant,
                "live must not clean up and retry a block bulk rejects"
            );
            let live_msg = format!("{live_err:#}");
            assert!(live_msg.contains(&locator), "live: {live_msg}");
            assert!(live_msg.contains("block=102"), "live: {live_msg}");
            assert_eq!(
                store.get_sync_status().unwrap().tip_block_number,
                101,
                "nothing of the rejected block was committed"
            );
        }

        /// `dotcell_rollback_blocks` plus block 103, which consumes the ring
        /// root and re-creates it byte-identical.
        fn ring_root_recreation_blocks() -> Vec<BlockResponseWithCycles> {
            let mut blocks = dotcell_rollback_blocks();
            let recreate_root = TransactionView {
                hash: format!("0x{}", hex::encode([0xe7u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xe1, 0)],
                outputs: vec![name_output(192_00000000 - 100_000)],
                outputs_data: vec![fixture::T1_RING_ROOT.outputs[0].data.to_string()],
                witnesses: vec![fixture::T1_RING_ROOT.witnesses[0].to_string()],
            };
            blocks.push(block(
                103,
                AR_DEPOSIT,
                vec![cellbase_tx(0xc3, 100_000_000), recreate_root],
            ));
            blocks
        }

        /// 5.2: bulk sees the consumed root's state, live does not; the tx must
        /// still mean the same thing on both paths (ring infrastructure: no
        /// action, no feed entry, no participant row).
        #[tokio::test]
        async fn ring_root_recreation_indexes_identically_on_both_paths() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = ring_root_recreation_blocks();
            let bulk = crate::sync::materialize_bulk_artifacts_for_test(&blocks).expect("bulk");

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = super::live_dao_fee::indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            for block in blocks {
                super::live_dao_fee::write_live_block(&indexer, block)
                    .await
                    .unwrap();
            }

            let live_actions = store
                .get_tx_actions(103, 1, &[0xe7u8; 32])
                .unwrap()
                .expect("live tx actions");
            let bulk_actions = bulk
                .tx_actions_map
                .values()
                .find(|actions| actions.tx_hash == [0xe7u8; 32])
                .expect("bulk tx actions");
            assert!(
                bulk_actions
                    .protocol_actions
                    .iter()
                    .all(|a| a.protocol != "dotcell"),
                "the ring root emits no .cell action: {:?}",
                bulk_actions.protocol_actions
            );
            assert_eq!(
                bincode::serialize(&live_actions).unwrap(),
                bincode::serialize(bulk_actions).unwrap()
            );
            let live = crate::sync::bulk_build::collect_dotcell_artifacts(store.as_ref()).unwrap();
            assert_eq!(
                live.collection_activities,
                bulk.dotcell.collection_activities
            );
            assert_eq!(live.identity_agg, bulk.dotcell.identity_agg);
            assert_eq!(live.ring, bulk.dotcell.ring);
        }

        /// A name cell's data from parts, with an empty records payload.
        fn synthetic_name_data(label: &str, owner: [u8; 20], expiry: u64) -> String {
            let mut data = vec![3u8];
            data.extend_from_slice(&DotCellParser::records_hash(&[0, 0]));
            data.extend_from_slice(&[0u8; 20]);
            data.extend_from_slice(&expiry.to_le_bytes()[..5]);
            data.extend_from_slice(&owner);
            data.extend_from_slice(&owner);
            data.extend_from_slice(label.as_bytes());
            format!("0x{}", hex::encode(data))
        }

        /// `WitnessArgs { lock: None, input_type: None, output_type: payload }`.
        fn witness_with_records(payload: &[u8]) -> String {
            let total = 16 + 4 + payload.len();
            let mut witness = Vec::with_capacity(total);
            witness.extend_from_slice(&(total as u32).to_le_bytes());
            for _ in 0..3 {
                witness.extend_from_slice(&16u32.to_le_bytes());
            }
            witness.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            witness.extend_from_slice(payload);
            format!("0x{}", hex::encode(witness))
        }

        /// 101 registers `lapsed` with an expiry long past (plus grace) by
        /// block 102's time; 102 hands it to a new owner: a takeover.
        fn takeover_blocks() -> Vec<BlockResponseWithCycles> {
            let lapsed_owner = [0x44u8; 20];
            let taker = [0x55u8; 20];
            let register = TransactionView {
                hash: format!("0x{}", hex::encode([0xe5u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xc0, 0)],
                outputs: vec![
                    name_output(NAME_CAPACITY),
                    plain_output(FUNDING_CAPACITY - NAME_CAPACITY - 100_000_000),
                ],
                outputs_data: vec![
                    synthetic_name_data("lapsed", lapsed_owner, 1_000_000),
                    "0x".to_string(),
                ],
                witnesses: vec![witness_with_records(&[0, 0]), "0x".to_string()],
            };
            let take = TransactionView {
                hash: format!("0x{}", hex::encode([0xe6u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xe5, 0), input(0xe5, 1)],
                outputs: vec![
                    name_output(NAME_CAPACITY),
                    plain_output(FUNDING_CAPACITY - NAME_CAPACITY - 200_000_000),
                ],
                outputs_data: vec![
                    synthetic_name_data("lapsed", taker, 1_900_000_000),
                    "0x".to_string(),
                ],
                witnesses: vec![witness_with_records(&[0, 0]), "0x".to_string()],
            };
            vec![
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                block(
                    101,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc1, 100_000_000), register],
                ),
                block(102, AR_DEPOSIT, vec![cellbase_tx(0xc2, 100_000_000), take]),
            ]
        }

        /// R7: a takeover is a new holding. Both paths record `takeover`, feed a
        /// Mint, and restart the name's `created_at` at the takeover.
        #[tokio::test]
        async fn takeover_restarts_created_at_on_both_paths() {
            use ckbadger_store::types::AssetAction;

            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = takeover_blocks();
            let bulk = crate::sync::materialize_bulk_artifacts_for_test(&blocks).expect("bulk");

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = super::live_dao_fee::indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            for block in blocks {
                super::live_dao_fee::write_live_block(&indexer, block)
                    .await
                    .unwrap();
            }

            let id = DotCellParser::derive_id("lapsed");
            let entry = store.get_identity(&id).unwrap().expect("lapsed.cell");
            assert_eq!(
                entry.created_at_block, 102,
                "a takeover starts a new holding"
            );
            assert_eq!(entry.created_at_tx, vec![0xe6u8; 32]);
            let actions = store
                .get_tx_actions(102, 1, &[0xe6u8; 32])
                .unwrap()
                .expect("takeover tx actions");
            assert_eq!(
                actions
                    .protocol_actions
                    .iter()
                    .filter(|a| a.protocol == "dotcell")
                    .map(|a| a.action.as_str())
                    .collect::<Vec<_>>(),
                vec!["takeover"]
            );
            let feed = store
                .list_identity_collection_activities(&DOTCELL_SENTINEL_COLLECTION, 10, None, None)
                .unwrap();
            assert!(
                feed.iter()
                    .all(|(_, _, entry)| entry.actions == vec![AssetAction::Mint]),
                "{feed:?}"
            );

            let live = crate::sync::bulk_build::collect_dotcell_artifacts(store.as_ref()).unwrap();
            assert_eq!(live.identity_data, bulk.dotcell.identity_data);
            assert_eq!(
                live.collection_activities,
                bulk.dotcell.collection_activities
            );
            assert_eq!(live.identity_agg, bulk.dotcell.identity_agg);
        }

        /// The persisted identity delta says which standard it belongs to, on
        /// both sync paths: an API reading the row can link the item without a
        /// store lookup that a pending registration would not satisfy.
        #[tokio::test]
        async fn persisted_dotcell_item_deltas_carry_their_standard_on_both_paths() {
            use ckbadger_store::types::{IdentityStandard, ItemKind, TxActions};

            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = dotcell_registration_blocks();
            let bulk = crate::sync::materialize_bulk_artifacts_for_test(&blocks).expect("bulk");

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = super::live_dao_fee::indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            for block in blocks {
                super::live_dao_fee::write_live_block(&indexer, block)
                    .await
                    .unwrap();
            }

            let identity_kinds = |actions: &TxActions| -> Vec<(Vec<u8>, ItemKind)> {
                actions
                    .participants
                    .iter()
                    .flat_map(|p| p.item_deltas.iter())
                    .map(|d| (d.item_id.clone(), d.kind))
                    .collect()
            };
            let expected = vec![(
                joaom_id().to_vec(),
                ItemKind::Identity(IdentityStandard::DotCell),
            )];
            let live = store
                .get_tx_actions(102, 1, &[0xd2u8; 32])
                .unwrap()
                .expect("live tx actions");
            assert_eq!(identity_kinds(&live), expected, "live row");
            let bulk_actions = bulk
                .tx_actions_map
                .values()
                .find(|actions| actions.tx_hash == [0xd2u8; 32])
                .expect("bulk tx actions");
            assert_eq!(identity_kinds(bulk_actions), expected, "bulk row");
        }

        /// In bulk, an input cell reaches the activity builder with `data: &[]`.
        /// The consumed name's state has to come from the protocol facts the
        /// creating cell stored, or every relink reads as a fresh registration.
        #[test]
        fn bulk_input_view_carries_dotcell_prev_state_from_resolved_inputs() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let bulk =
                crate::sync::materialize_bulk_artifacts_for_test(&dotcell_registration_blocks())
                    .expect("bulk build");

            let tx_actions = bulk
                .tx_actions_map
                .values()
                .find(|actions| actions.tx_hash == [0xd2u8; 32])
                .expect("the registration tx has actions");
            let dotcell_actions: Vec<_> = tx_actions
                .protocol_actions
                .iter()
                .filter(|a| a.protocol == "dotcell")
                .collect();
            assert_eq!(
                dotcell_actions.len(),
                1,
                "the ring relink must be suppressed in bulk too: {dotcell_actions:?}"
            );
            assert_eq!(dotcell_actions[0].action, "register");
            assert_eq!(
                dotcell_actions[0].metadata.to_value().unwrap()["label"],
                serde_json::json!("joaom")
            );
        }

        #[tokio::test]
        async fn live_sync_indexes_a_real_dotcell_registration() {
            use ckbadger_store::types::{
                AssetAction, IdentityExtra, IdentityStandard, DOTCELL_SENTINEL_COLLECTION,
            };

            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = super::live_dao_fee::indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();

            for block in dotcell_registration_blocks() {
                super::live_dao_fee::write_live_block(&indexer, block)
                    .await
                    .unwrap();
            }

            // Both names are identities of the `.cell` collection.
            let maria = store
                .get_identity(&maria_id())
                .unwrap()
                .expect("maria.cell indexed");
            assert_eq!(maria.standard, IdentityStandard::DotCell);
            assert_eq!(maria.name.as_deref(), Some("maria.cell"));
            assert!(maria.is_live);
            let (maria_owner, maria_records, maria_next) = match &maria.extra {
                IdentityExtra::DotCell {
                    owner_hash20,
                    records,
                    next_id,
                    ..
                } => (*owner_hash20, records.len(), *next_id),
                other => panic!("{other:?}"),
            };
            assert_eq!(
                maria_owner.to_vec(),
                crate::rpc::parse_hex_to_bytes("0x58e6c6f873af57732daae458be3c56c2c847b141")
            );
            assert_eq!(maria_records, 6, "records come from the own-index witness");
            assert_eq!(
                maria_next,
                joaom_id(),
                "the registration relinked the ring predecessor"
            );

            let joaom = store
                .get_identity(&joaom_id())
                .unwrap()
                .expect("joaom.cell indexed");
            let joaom_owner = match &joaom.extra {
                IdentityExtra::DotCell { owner_hash20, .. } => *owner_hash20,
                other => panic!("{other:?}"),
            };
            assert_eq!(
                joaom_owner.to_vec(),
                crate::rpc::parse_hex_to_bytes("0x69e8165efb4cb3b2cd62300e7d16f41a1c65ceab")
            );

            // Aggregate, owner index and per-owner counters.
            let agg = store
                .get_identity_collection_aggregate(&DOTCELL_SENTINEL_COLLECTION)
                .unwrap()
                .expect("dotcell aggregate");
            assert_eq!(agg.total_count, 2);
            assert_eq!(agg.live_count, 2);
            assert_eq!(agg.holders_count, 2);
            assert_eq!(
                store
                    .list_dotcell_names_by_owner20(&maria_owner, None, 10)
                    .unwrap(),
                vec![maria_id()]
            );
            assert_eq!(
                store
                    .list_dotcell_names_by_owner20(&joaom_owner, None, 10)
                    .unwrap(),
                vec![joaom_id()]
            );
            assert_eq!(
                store
                    .get_dotcell_owner20_count(&DOTCELL_SENTINEL_COLLECTION, &joaom_owner)
                    .unwrap(),
                1
            );

            // The collection feed is derived from the protocol actions, one
            // Mint per registering transaction — the ring relink adds nothing.
            let feed = store
                .list_identity_collection_activities(&DOTCELL_SENTINEL_COLLECTION, 10, None, None)
                .unwrap();
            assert_eq!(feed.len(), 2, "{feed:?}");
            for (_, _, entry) in &feed {
                assert_eq!(entry.actions, vec![AssetAction::Mint]);
            }
            assert_eq!(agg.activities_count, 2);

            // The registrant holds no cell in this transaction, so it is a
            // standalone prefix participant with a prefix row of its own.
            let prefix_positions: Vec<([u8; 20], i64, i32)> = prefix_rows(&store)
                .iter()
                .map(|(p, b, t, _)| (*p, *b, *t))
                .collect();
            assert!(
                prefix_positions.contains(&(joaom_owner, 102, 1)),
                "the registrant must have an addr_txs_by_prefix row: {prefix_positions:?}"
            );
            assert_eq!(
                store
                    .get_addr_prefix_stats(&joaom_owner)
                    .unwrap()
                    .unwrap()
                    .txs_count,
                1
            );

            // The Account Lock holds every name cell and owns none of them.
            let account_lock =
                crate::parser::ScriptParser::compute_script_hash(&account_lock_script());
            let tx_actions = store
                .get_tx_actions(102, 1, &[0xd2u8; 32])
                .unwrap()
                .expect("tx actions for the registration");
            // Exactly ONE action: `maria` only relinked the ring. Getting two
            // here means the consumed name's prior state never reached the
            // classifier, so every touch would read as a fresh registration.
            let dotcell_actions: Vec<_> = tx_actions
                .protocol_actions
                .iter()
                .filter(|a| a.protocol == "dotcell")
                .collect();
            assert_eq!(
                dotcell_actions.len(),
                1,
                "the ring relink must be suppressed: {dotcell_actions:?}"
            );
            let register = dotcell_actions[0];
            assert_eq!(register.action, "register");
            assert_eq!(
                register.metadata.to_value().unwrap()["label"],
                serde_json::json!("joaom")
            );
            // And the relinked predecessor names nobody: its owner gets no
            // second participation out of this transaction.
            assert!(
                !prefix_positions.contains(&(maria_owner, 102, 1)),
                "a ring relink is infrastructure, not a party's activity: {prefix_positions:?}"
            );
            let account_lock_party = tx_actions
                .participants
                .iter()
                .find(|p| p.id.as_bytes() == account_lock.as_slice())
                .expect("the Account Lock participates");
            assert!(
                account_lock_party.item_deltas.is_empty(),
                "the protocol's own lock never owns the names it holds"
            );
        }
    }

    /// IV-26: a token's metadata provenance — which source wrote the stored
    /// name / symbol / decimals, and the bound Unique Cell's own values — is
    /// persisted identically by the live writer and the bulk snapshot writer,
    /// and a shallow rollback takes the chain observation back out.
    mod token_metadata_provenance_parity {
        use super::live_dao_fee::{
            block, cellbase_tx, indexer_for_live_write_test, lock_script, write_live_block,
            write_live_blocks_with_parser_token_daily, AR_DEPOSIT, FUNDING_CAPACITY,
        };
        use super::*;
        use crate::rpc::{CellInput, CellOutput, OutPoint, Script, TransactionView};
        use ckbadger_store::types::{
            ChainTokenMetadata, OnchainInfoBinding, TokenInfo, TokenMetadataSource,
        };

        /// The mainnet RGB++_Jump xUDT (`docs/metadata/tokens/rgb-jump.toml`):
        /// plain owner-hash args, so its Unique Cell binds by issuance
        /// co-occurrence.
        const RGBPP_JUMP_ARGS: &str =
            "0x2402ef1d9813a71e3b20c8c8d54e3ef1d752a06b546bd4f274f47380ecd341ca";
        /// A Unique Cell calling itself decimals 18, name "RGB++ Protocol",
        /// symbol "RGB++" — what the RGB++_Jump issuance's own cell says.
        const IMPERSONATING_UNIQUE_CELL_DATA: &str =
            "0x120e5247422b2b2050726f746f636f6c055247422b2b";

        fn rgbpp_jump_label() -> crate::label_import::TokenMetadata {
            crate::label_import::bundled::udt_labels()
                .into_iter()
                .find(|token| {
                    token
                        .mainnet
                        .as_ref()
                        .is_some_and(|d| d.args.eq_ignore_ascii_case(RGBPP_JUMP_ARGS))
                })
                .expect("the bundled labels carry RGB++_Jump")
        }

        fn import_label(store: &CkbadgerStore) -> Result<()> {
            let result = crate::label_import::import_all(
                store,
                "mainnet",
                std::slice::from_ref(&rgbpp_jump_label()),
                &[],
            )?;
            anyhow::ensure!(result.errors.is_empty(), "{:?}", result.errors);
            Ok(())
        }

        fn xudt_type() -> Script {
            Script {
                code_hash: crate::parser::udt::XUDT_CODE_HASH_DATA1.to_string(),
                hash_type: "data1".to_string(),
                args: RGBPP_JUMP_ARGS.to_string(),
            }
        }

        /// 100 funds the issuer; 101 issues `[Unique Cell, xUDT cell, change]`.
        fn blocks() -> Vec<BlockResponseWithCycles> {
            let unique_type = Script {
                code_hash: crate::sync::token_helpers::UNIQUE_CELL_CODE_HASH_MAINNET.to_string(),
                hash_type: "data1".to_string(),
                args: format!("0x{}", "98".repeat(20)),
            };
            let issuance = TransactionView {
                hash: format!("0x{}", hex::encode([0xe1u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![CellInput {
                    since: "0x0".to_string(),
                    previous_output: OutPoint {
                        tx_hash: format!("0x{}", hex::encode([0xc0u8; 32])),
                        index: "0x0".to_string(),
                    },
                }],
                outputs: vec![
                    CellOutput {
                        capacity: format!("0x{:x}", 300_00000000u64),
                        lock: lock_script(),
                        type_: Some(unique_type),
                    },
                    CellOutput {
                        capacity: format!("0x{:x}", 300_00000000u64),
                        lock: lock_script(),
                        type_: Some(xudt_type()),
                    },
                    CellOutput {
                        capacity: format!("0x{:x}", FUNDING_CAPACITY - 601_00000000),
                        lock: lock_script(),
                        type_: None,
                    },
                ],
                outputs_data: vec![
                    IMPERSONATING_UNIQUE_CELL_DATA.to_string(),
                    format!("0x{}", hex::encode(2_724_885u128.to_le_bytes())),
                    "0x".to_string(),
                ],
                witnesses: vec![],
            };
            vec![
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                block(
                    101,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc1, 100_000_000), issuance],
                ),
            ]
        }

        /// resync fix round 2, B (logic SHOULD-2, tests SHOULD-1): a token row
        /// holds what the chain says, whatever labels exist. With the label
        /// imported before the first block or not at all, bulk and live write
        /// the same `tokens` bytes, the chain's (the Unique Cell's name by
        /// co-occurrence, `Chain`, no icon); label import run again (it runs
        /// at every indexer start) changes nothing. The label is joined when
        /// the row is read (the API).
        #[tokio::test]
        async fn a_label_changes_no_stored_token_row_on_either_path() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = blocks();
            let type_hash = crate::parser::ScriptParser::compute_script_hash(&xudt_type());
            fn no_label(_: &CkbadgerStore) -> Result<()> {
                Ok(())
            }
            let bulk = |seed: fn(&CkbadgerStore) -> Result<()>| {
                crate::sync::bulk_build::materialize_bulk_artifacts_with_seed_for_test(
                    &blocks, seed,
                )
                .expect("bulk")
                .token_rows
                .tokens
                .get(&type_hash)
                .expect("bulk writes the token row")
                .clone()
            };
            let bulk_with_label = bulk(import_label);
            let bulk_without_label = bulk(no_label);

            let mut live = Vec::new();
            for labelled in [true, false] {
                let dir = tempfile::tempdir().unwrap();
                let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
                let indexer = indexer_for_live_write_test(store.clone());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                if labelled {
                    import_label(store.as_ref()).unwrap();
                }
                write_live_block(&indexer, blocks[0].clone()).await.unwrap();
                write_live_blocks_with_parser_token_daily(&indexer, vec![blocks[1].clone()])
                    .await
                    .unwrap();
                let bytes = crate::sync::bulk_build::collect_token_raw_rows(store.as_ref())
                    .unwrap()
                    .tokens
                    .get(&type_hash)
                    .unwrap()
                    .clone();
                live.push((dir, store, bytes));
            }
            let (live_with_label, live_without_label) = (live[0].2.clone(), live[1].2.clone());

            assert_eq!(
                bulk_with_label, bulk_without_label,
                "bulk: a label changes no row"
            );
            assert_eq!(
                live_with_label, live_without_label,
                "live: a label changes no row"
            );
            assert_eq!(live_with_label, bulk_with_label, "bulk and live");

            let labelled_store = live[0].1.clone();
            import_label(labelled_store.as_ref()).unwrap();
            assert_eq!(
                crate::sync::bulk_build::collect_token_raw_rows(labelled_store.as_ref())
                    .unwrap()
                    .tokens
                    .get(&type_hash)
                    .unwrap(),
                &live_with_label,
                "label import again changes no row"
            );
            // resync fix round 3, tests NOTE-10: a CHANGED label (another
            // name, symbol, decimals, standard, icon and description) changes
            // no row either
            let mut changed = rgbpp_jump_label();
            changed.name = "Renamed".to_string();
            changed.symbol = "RNM".to_string();
            changed.decimals = 6;
            changed.standard = "sudt".to_string();
            changed.icon = Some("https://example.invalid/icon.png".to_string());
            changed.description = Some("another description".to_string());
            let result = crate::label_import::import_all(
                labelled_store.as_ref(),
                "mainnet",
                std::slice::from_ref(&changed),
                &[],
            )
            .unwrap();
            assert!(result.errors.is_empty(), "{:?}", result.errors);
            assert_eq!(
                crate::sync::bulk_build::collect_token_raw_rows(labelled_store.as_ref())
                    .unwrap()
                    .tokens
                    .get(&type_hash)
                    .unwrap(),
                &live_with_label,
                "a changed label changes no row"
            );

            let row: TokenInfo = bincode::deserialize(&live_with_label).unwrap();
            assert_eq!(
                (
                    row.name.as_deref(),
                    row.symbol.as_deref(),
                    row.decimals,
                    row.metadata_source,
                    row.icon_url.as_deref(),
                    row.standard.as_str()
                ),
                (
                    Some("RGB++ Protocol"),
                    Some("RGB++"),
                    Some(18),
                    Some(TokenMetadataSource::Chain),
                    None,
                    "xudt"
                ),
                "the chain's row"
            );
        }

        #[tokio::test]
        async fn label_and_chain_metadata_persist_identically_on_both_paths() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = blocks();
            let type_hash = crate::parser::ScriptParser::compute_script_hash(&xudt_type());

            let bulk = crate::sync::bulk_build::materialize_bulk_artifacts_with_seed_for_test(
                &blocks,
                import_label,
            )
            .expect("bulk");
            let bulk_bytes = bulk
                .token_rows
                .tokens
                .get(&type_hash)
                .expect("bulk writes the token row")
                .clone();

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            import_label(store.as_ref()).unwrap();
            // resync fix round M1: label import stores the label and writes
            // no token row for a token the chain does not hold yet.
            assert_eq!(store.get_token(&type_hash).unwrap(), None);
            let label = store.get_token_label(&type_hash).unwrap().unwrap();
            write_live_block(&indexer, blocks[0].clone()).await.unwrap();
            write_live_blocks_with_parser_token_daily(&indexer, vec![blocks[1].clone()])
                .await
                .unwrap();
            let live_rows =
                crate::sync::bulk_build::collect_token_raw_rows(store.as_ref()).unwrap();
            let live_bytes = live_rows.tokens.get(&type_hash).unwrap().clone();

            let chain = ChainTokenMetadata {
                name: Some("RGB++ Protocol".to_string()),
                symbol: Some("RGB++".to_string()),
                decimals: 18,
                binding: OnchainInfoBinding::IssuanceCooccurrence,
            };
            // Re-pinned in resync fix round 2, B: the stored row is the
            // chain's on both paths (the Unique Cell's own name, `Chain`);
            // the label stays in `token_labels` and the API joins it when it
            // reads the token. It was the label's fields, `Label`, conflict.
            for (path, bytes) in [("bulk", &bulk_bytes), ("live", &live_bytes)] {
                let row: TokenInfo = bincode::deserialize(bytes).unwrap();
                assert_eq!(
                    (row.name.as_deref(), row.symbol.as_deref(), row.decimals),
                    (Some("RGB++ Protocol"), Some("RGB++"), Some(18)),
                    "{path}: the chain's fields"
                );
                assert_eq!(
                    row.metadata_source,
                    Some(TokenMetadataSource::Chain),
                    "{path}"
                );
                assert_eq!(row.chain_metadata.as_ref(), Some(&chain), "{path}");
                assert!(!row.chain_metadata_conflict(), "{path}");
            }
            let live: TokenInfo = bincode::deserialize(&live_bytes).unwrap();
            let bulk_row: TokenInfo = bincode::deserialize(&bulk_bytes).unwrap();
            // resync fix round M1: one first block on both paths, the block
            // of the token's first cell (the issuance), whether or not label
            // import named the token first (it pinned live's label
            // placeholder 0 against bulk's 101 as a known divergence).
            assert_eq!(
                (live.first_seen_block, bulk_row.first_seen_block),
                (101, 101)
            );
            assert_eq!(live, bulk_row, "live and bulk CF_TOKENS rows");
            assert_eq!(live_bytes, bulk_bytes, "live and bulk CF_TOKENS rows, raw");
            // The label import stored stays in `token_labels`, beside the row.
            assert_eq!(store.get_token_label(&type_hash).unwrap(), Some(label));
            assert_eq!(live.icon_url, None);
        }
    }

    /// `TOKEN_DAILY` membership (#11, R3): every cell of the token's type
    /// script counts toward its capacity history, amount or not, on both paths.
    mod token_daily_parity {
        use super::live_dao_fee::{
            block, cellbase_tx, indexer_for_live_write_test, lock_script, lock_script_b,
            write_live_block, write_live_blocks_with_parser_token_daily, AR_DEPOSIT,
            FUNDING_CAPACITY,
        };
        use super::*;
        use crate::parser::udt::XUDT_CODE_HASH_TYPE;
        use crate::rpc::{CellInput, CellOutput, OutPoint, Script, TransactionView};
        use ckbadger_store::TokenDailyDelta;

        fn xudt_type() -> Script {
            Script {
                code_hash: XUDT_CODE_HASH_TYPE.to_string(),
                hash_type: "type".to_string(),
                args: format!("0x{}", "5c".repeat(32)),
            }
        }

        fn input(prev_hash_byte: u8, index: u32) -> CellInput {
            CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: format!("0x{}", hex::encode([prev_hash_byte; 32])),
                    index: format!("0x{index:x}"),
                },
            }
        }

        fn xudt_output(capacity: u64, lock: Script) -> CellOutput {
            CellOutput {
                capacity: format!("0x{capacity:x}"),
                lock,
                type_: Some(xudt_type()),
            }
        }

        fn amount_data(amount: u128) -> String {
            format!("0x{}", hex::encode(amount.to_le_bytes()))
        }

        /// An owner-mode xUDT cell: 8 bytes of data, too short for an amount.
        const OWNER_MODE_DATA: &str = "0x0102030405060708";

        /// 100 funds lock A; 101 mints 1000 units to A beside an owner-mode
        /// cell of the same token; 102 moves both to B.
        pub(super) fn blocks() -> Vec<BlockResponseWithCycles> {
            let mint = TransactionView {
                hash: format!("0x{}", hex::encode([0xf1u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xc0, 0)],
                outputs: vec![
                    xudt_output(200_00000000, lock_script()),
                    xudt_output(150_00000000, lock_script()),
                    CellOutput {
                        capacity: format!("0x{:x}", FUNDING_CAPACITY - 351_00000000),
                        lock: lock_script(),
                        type_: None,
                    },
                ],
                outputs_data: vec![
                    amount_data(1000),
                    OWNER_MODE_DATA.to_string(),
                    "0x".to_string(),
                ],
                witnesses: vec![],
            };
            let transfer = TransactionView {
                hash: format!("0x{}", hex::encode([0xf2u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xf1, 0), input(0xf1, 1)],
                outputs: vec![
                    xudt_output(199_00000000, lock_script_b()),
                    xudt_output(150_00000000, lock_script_b()),
                ],
                outputs_data: vec![amount_data(1000), OWNER_MODE_DATA.to_string()],
                witnesses: vec![],
            };
            vec![
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                block(101, AR_DEPOSIT, vec![cellbase_tx(0xc1, 100_000_000), mint]),
                block(
                    102,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc2, 100_000_000), transfer],
                ),
            ]
        }

        fn token_daily_rows(rows: &crate::sync::bulk_build::TokenRawRows) -> Vec<TokenDailyDelta> {
            rows.stats_token
                .iter()
                .filter(|(key, _)| {
                    key.first() == Some(&ckbadger_store::keys::STATS_PREFIX_TOKEN_DAILY)
                })
                .map(|(_, value)| bincode::deserialize(value).unwrap())
                .collect()
        }

        /// W3: `TokenDailyDelta.tx_count` is the number of transactions that
        /// day that created or consumed a cell of the token — the mint (two
        /// token cells) and the transfer (two in, two out) are one each —
        /// identically on the live writer and in bulk build, and a shallow
        /// rollback of the transfer's block takes its count back out.
        /// resync fix round 4, item 1 (the lead's ruling): a token's standard
        /// is a chain fact, the deployment its type script's pair runs, by
        /// the registry: `xudt` under the canonical xUDT pair,
        /// `xudt_compatible` under a pair of the registry's compatible list.
        /// The stored row says it, on bulk and on live, byte-equal.
        #[tokio::test]
        async fn a_tokens_standard_is_the_deployment_its_pair_runs_on_both_paths() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let (code, hash_type) = crate::parser::registry::a_compatible_pair_for_test();
            let compatible = Script {
                code_hash: format!("0x{}", hex::encode(code)),
                hash_type: ckbadger_common::hash_type_label(hash_type)
                    .expect("a CKB hash type")
                    .to_string(),
                args: xudt_type().args,
            };
            for (script, standard) in [(xudt_type(), "xudt"), (compatible, "xudt_compatible")] {
                let mut blocks = blocks();
                for block in &mut blocks {
                    for tx in &mut block.block.transactions {
                        for output in &mut tx.outputs {
                            if output.type_ == Some(xudt_type()) {
                                output.type_ = Some(script.clone());
                            }
                        }
                    }
                }
                let type_hash = crate::parser::ScriptParser::compute_script_hash(&script);

                let bulk = crate::sync::materialize_bulk_artifacts_for_test(&blocks).expect("bulk");
                let bulk_bytes = bulk
                    .token_rows
                    .tokens
                    .get(&type_hash)
                    .expect("bulk writes the token row")
                    .clone();

                let dir = tempfile::tempdir().unwrap();
                let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
                let indexer = indexer_for_live_write_test(store.clone());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                write_live_block(&indexer, blocks[0].clone()).await.unwrap();
                write_live_blocks_with_parser_token_daily(&indexer, vec![blocks[1].clone()])
                    .await
                    .unwrap();
                write_live_blocks_with_parser_token_daily(&indexer, vec![blocks[2].clone()])
                    .await
                    .unwrap();
                let live_bytes = crate::sync::bulk_build::collect_token_raw_rows(store.as_ref())
                    .unwrap()
                    .tokens
                    .get(&type_hash)
                    .expect("live writes the token row")
                    .clone();

                let row: ckbadger_store::types::TokenInfo =
                    bincode::deserialize(&bulk_bytes).unwrap();
                assert_eq!(row.standard, standard, "bulk");
                assert_eq!(
                    live_bytes, bulk_bytes,
                    "{standard}: live and bulk, byte-equal"
                );
            }
        }

        /// A token under a pair of the registry's compatible list (lane
        /// "compatible amount"): 100 funds A; 101 mints 1000 units to A beside
        /// an owner-mode cell; 102 consumes A's cell into 600 for B and 400
        /// back to A; 103 consumes A's last amount cell (a burn of 400). The
        /// blocks and the token's type script.
        fn compatible_token_blocks() -> (Vec<BlockResponseWithCycles>, Script) {
            let (code, hash_type) = crate::parser::registry::a_compatible_pair_for_test();
            let compatible = Script {
                code_hash: format!("0x{}", hex::encode(code)),
                hash_type: ckbadger_common::hash_type_label(hash_type)
                    .expect("a CKB hash type")
                    .to_string(),
                args: xudt_type().args,
            };
            let token_output = |capacity: u64, lock: Script| CellOutput {
                capacity: format!("0x{capacity:x}"),
                lock,
                type_: Some(compatible.clone()),
            };
            let tx = |hash_byte: u8, inputs: Vec<CellInput>, outputs: Vec<(CellOutput, String)>| {
                let (outputs, outputs_data) = outputs.into_iter().unzip();
                TransactionView {
                    hash: format!("0x{}", hex::encode([hash_byte; 32])),
                    version: "0x0".to_string(),
                    cell_deps: vec![],
                    header_deps: vec![],
                    inputs,
                    outputs,
                    outputs_data,
                    witnesses: vec![],
                }
            };
            let plain = |capacity: u64, lock: Script| CellOutput {
                capacity: format!("0x{capacity:x}"),
                lock,
                type_: None,
            };
            let mint = tx(
                0xf1,
                vec![input(0xc0, 0)],
                vec![
                    (token_output(400_00000000, lock_script()), amount_data(1000)),
                    (
                        token_output(150_00000000, lock_script()),
                        OWNER_MODE_DATA.to_string(),
                    ),
                    (
                        plain(FUNDING_CAPACITY - 551_00000000, lock_script()),
                        "0x".to_string(),
                    ),
                ],
            );
            let transfer = tx(
                0xf2,
                vec![input(0xf1, 0)],
                vec![
                    (
                        token_output(200_00000000, lock_script_b()),
                        amount_data(600),
                    ),
                    (token_output(199_00000000, lock_script()), amount_data(400)),
                ],
            );
            let burn = tx(
                0xf3,
                vec![input(0xf2, 1)],
                vec![(plain(198_00000000, lock_script()), "0x".to_string())],
            );
            let blocks = vec![
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                block(101, AR_DEPOSIT, vec![cellbase_tx(0xc1, 100_000_000), mint]),
                block(
                    102,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc2, 100_000_000), transfer],
                ),
                block(103, AR_DEPOSIT, vec![cellbase_tx(0xc3, 100_000_000), burn]),
            ];
            (blocks, compatible)
        }

        /// Lane "compatible amount" (1b): [`compatible_token_blocks`] through
        /// the bulk build a bulk sync runs (the blocks as the node's molecule
        /// blocks) and through the live writer. Both paths write the same cell
        /// payloads (the append-only store: each compatible cell's payload
        /// carries its amount, round 2, A1), token row (standard
        /// `xudt_compatible`), holders, transfers, token statistics and
        /// activity rows, and the activity rows carry the consumed amounts: A
        /// -600 and B +600 in 102, A -400 in 103. The bulk path recorded no
        /// amount for a compatible cell (`parse_binary_udt_amount`'s `_` arm):
        /// no amount in the payload, no token row, no holder, no transfer, and
        /// a transfer read as a mint.
        #[tokio::test]
        async fn a_compatible_tokens_rows_are_the_same_on_the_bulk_sync_and_the_live_path() {
            use ckbadger_store::types::ItemKind;
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let (blocks, compatible) = compatible_token_blocks();
            let type_hash = crate::parser::ScriptParser::compute_script_hash(&compatible);
            let lock_a = crate::parser::ScriptParser::compute_script_hash(&lock_script());
            let lock_b = crate::parser::ScriptParser::compute_script_hash(&lock_script_b());

            let bulk =
                crate::sync::bulk_build::materialize_bulk_artifacts_from_node_blocks_for_test(
                    &blocks,
                )
                .expect("bulk");

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            write_live_block(&indexer, blocks[0].clone()).await.unwrap();
            for block in &blocks[1..] {
                write_live_blocks_with_parser_token_daily(&indexer, vec![block.clone()])
                    .await
                    .unwrap();
            }
            let live_tokens =
                crate::sync::bulk_build::collect_token_raw_rows(store.as_ref()).unwrap();
            let live_activity =
                crate::sync::bulk_build::collect_activity_rows_for_test(store.as_ref()).unwrap();

            // What the live path writes: the token row, B the one holder.
            let row: ckbadger_store::types::TokenInfo = bincode::deserialize(
                live_tokens
                    .tokens
                    .get(&type_hash)
                    .expect("live writes the token row"),
            )
            .unwrap();
            assert_eq!(row.standard, "xudt_compatible");
            assert_eq!(
                store
                    .list_token_holders(&type_hash, 10)
                    .unwrap()
                    .into_iter()
                    .map(|(lock, balance)| (lock, balance.to_u128()))
                    .collect::<Vec<_>>(),
                vec![(lock_b.clone(), Some(600))],
                "B holds 600; A's last amount cell is consumed"
            );

            // The bulk sync writes the same rows, byte for byte.
            assert_eq!(bulk.token_rows.tokens, live_tokens.tokens, "CF_TOKENS");
            assert_eq!(
                bulk.token_rows.token_holders, live_tokens.token_holders,
                "CF_TOKEN_HOLDERS"
            );
            assert_eq!(
                bulk.token_rows.token_holders_by_balance, live_tokens.token_holders_by_balance,
                "CF_TOKEN_HOLDERS_BY_BALANCE"
            );
            assert_eq!(
                bulk.token_rows.addr_tokens_by_balance, live_tokens.addr_tokens_by_balance,
                "CF_ADDR_TOKENS_BY_BALANCE"
            );
            assert_eq!(
                bulk.token_rows.token_transfers, live_tokens.token_transfers,
                "CF_TOKEN_TRANSFERS"
            );
            assert_eq!(
                bulk.token_rows.stats_token, live_tokens.stats_token,
                "CF_STATS_TOKEN"
            );
            assert_eq!(bulk.activity_rows, live_activity, "the activity rows");

            // Round 2, A1: the cell payloads (`CF_CELLS`, the append-only
            // store), the same on both paths, each compatible cell with its
            // amount: the payload the live path reads back for a consumed
            // input after the bulk sync hands the store over.
            let live_payloads = store
                .iterator_cf(store.cf_cells(), rocksdb::IteratorMode::Start)
                .map(|row| {
                    let (key, value) = row.unwrap();
                    (
                        key.to_vec(),
                        ckbadger_store::types::LiveCellInfo::decode(&value).unwrap(),
                    )
                })
                .collect::<std::collections::HashMap<_, _>>();
            assert_eq!(bulk.cell_payloads, live_payloads, "CF_CELLS");
            let payload_amount = |tx_byte: u8, index: i16| {
                bulk.cell_payloads
                    [ckbadger_store::keys::encode_outpoint(&[tx_byte; 32], index).as_slice()]
                .udt_amount
            };
            assert_eq!(payload_amount(0xf1, 0), Some(1000), "the minted cell");
            assert_eq!(payload_amount(0xf1, 1), None, "the owner-mode cell");
            assert_eq!(payload_amount(0xf2, 0), Some(600), "B's cell");
            assert_eq!(payload_amount(0xf2, 1), Some(400), "A's last cell");

            // The activity rows carry the consumed amounts.
            let token_delta = |tx_byte: u8, lock: &[u8]| -> Option<(u128, bool)> {
                let actions = bulk
                    .tx_actions_map
                    .values()
                    .find(|actions| actions.tx_hash == [tx_byte; 32])
                    .unwrap_or_else(|| panic!("tx 0x{tx_byte:02x} has its activity row"));
                let party = actions
                    .participants
                    .iter()
                    .find(|party| {
                        party.id == ckbadger_store::types::ParticipantId::lock(lock).unwrap()
                    })
                    .unwrap_or_else(|| panic!("tx 0x{tx_byte:02x} names the party"));
                party
                    .item_deltas
                    .iter()
                    .find(|delta| delta.kind == ItemKind::Token && delta.item_id == type_hash)
                    .map(|delta| {
                        (
                            delta
                                .magnitude
                                .to_u128()
                                .expect("a token delta of these fixtures fits u128"),
                            delta.negative,
                        )
                    })
            };
            assert_eq!(token_delta(0xf1, &lock_a), Some((1000, false)), "the mint");
            assert_eq!(token_delta(0xf2, &lock_a), Some((600, true)), "A sends 600");
            assert_eq!(
                token_delta(0xf2, &lock_b),
                Some((600, false)),
                "B receives 600"
            );
            assert_eq!(token_delta(0xf3, &lock_a), Some((400, true)), "A burns 400");
        }

        /// Lane "compatible amount", round 2 (D): the append-only invariant on
        /// the path the fix touched. The bulk sync streams each cell's payload
        /// (`CF_CELLS`) once, in the batch of the block that creates the cell,
        /// and never again: not when a later block consumes it (102 and 103
        /// consume the minted cell and A's last cell), not as a sealed row, and
        /// finalize cannot (its sinks refuse an append-only CF,
        /// `materialize`'s `materializer_rejects_append_only_rows_in_final_snapshot`
        /// and `bounded_sink_push_decides_each_row_from_its_cf_spec`). A
        /// compatible cell's one payload carries its amount, so a layout-9
        /// payload without it is never rewritten: only a re-sync repairs it.
        #[test]
        fn a_bulk_sync_writes_each_cell_payload_once_when_the_cell_is_created() {
            let (blocks, _) = compatible_token_blocks();
            let writes =
                crate::sync::bulk_build::cell_payload_writes_from_node_blocks_for_test(&blocks)
                    .expect("bulk");
            let mut created = Vec::new();
            for block in &blocks {
                let number = i64::from_str_radix(&block.block.header.number[2..], 16).unwrap();
                for tx in &block.block.transactions {
                    let hash = crate::rpc::parse_hex_to_bytes(&tx.hash);
                    for index in 0..tx.outputs.len() {
                        created.push((
                            number,
                            ckbadger_store::keys::encode_outpoint(&hash, index as i16).to_vec(),
                        ));
                    }
                }
            }
            assert_eq!(
                writes
                    .iter()
                    .map(|(block, key, _)| (*block, key.clone()))
                    .collect::<Vec<_>>(),
                created,
                "one payload per created cell, in its creation block, none at consumption"
            );
            let amount = |tx_byte: u8, index: i16| {
                let key = ckbadger_store::keys::encode_outpoint(&[tx_byte; 32], index).to_vec();
                let (_, _, value) = writes.iter().find(|(_, k, _)| *k == key).unwrap();
                ckbadger_store::types::LiveCellInfo::decode(value)
                    .unwrap()
                    .udt_amount
            };
            assert_eq!(amount(0xf1, 0), Some(1000));
            assert_eq!(amount(0xf1, 1), None, "owner-mode data holds no amount");
            assert_eq!(amount(0xf2, 0), Some(600));
            assert_eq!(amount(0xf2, 1), Some(400));
        }

        /// Lane "amount fail fast": the live path on a store whose cell payload
        /// lost its amount. The store is the live path's own after 100 and 101
        /// of [`compatible_token_blocks`], with the minted cell's payload (16
        /// bytes of data) as layout 9's bulk sync wrote every xUDT-compatible
        /// cell's: without its amount. 102 consumes that cell. The live batch
        /// stops there, naming the cell, and commits nothing: with the token's
        /// row in the store and without it (layout 9 wrote no row either). It
        /// went on in silence, and wrote the transfer as a mint of 600 to B
        /// and of 400 to A beside A's 1,000 still held.
        #[tokio::test]
        async fn the_live_batch_stops_at_a_consumed_token_cell_whose_stored_amount_is_lost() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let (blocks, compatible) = compatible_token_blocks();
            let type_hash = crate::parser::ScriptParser::compute_script_hash(&compatible);
            for token_row in [true, false] {
                let dir = tempfile::tempdir().unwrap();
                let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
                let indexer = indexer_for_live_write_test(store.clone());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                write_live_block(&indexer, blocks[0].clone()).await.unwrap();
                write_live_blocks_with_parser_token_daily(&indexer, vec![blocks[1].clone()])
                    .await
                    .unwrap();

                let minted = store
                    .get_cell(&[0xf1; 32], 0, &store)
                    .unwrap()
                    .expect("the minted cell is live");
                assert_eq!((minted.udt_amount, minted.data_size), (Some(1000), 16));
                let mut lost = minted.cell.clone();
                lost.udt_amount = None;
                let mut batch = StoreBatch::new(&store);
                batch
                    .put_cell_payload_by_outpoint(&[0xf1; 32], 0, &lost)
                    .unwrap();
                batch.commit().unwrap();
                if !token_row {
                    store.delete_cf(store.cf_tokens(), &type_hash).unwrap();
                }

                // The live path takes a store over in a process of its own
                // (BULK_SYNC.md, rule 10): it holds no amount of an earlier
                // batch in memory, and reads the consumed input from the store.
                indexer.udt_cell_cache.clear();
                let written =
                    write_live_blocks_with_parser_token_daily(&indexer, vec![blocks[2].clone()])
                        .await;
                let error = match written {
                    Ok(_) => panic!(
                        "the live batch went on over a consumed token cell whose amount is \
                         lost (token row in the store: {token_row})"
                    ),
                    Err(error) => format!("{error:#}"),
                };
                for part in [
                    "the amount written when the cell was created is lost",
                    &format!("prev_outpoint=0x{}:0", hex::encode([0xf1; 32])),
                    "data_size=16",
                ] {
                    assert!(
                        error.contains(part),
                        "the error names {part} (token row in the store: {token_row}): {error}"
                    );
                }
                // Nothing of the batch is committed.
                assert!(
                    store.get_cell(&[0xf1; 32], 0, &store).unwrap().is_some(),
                    "the consumed cell is still live"
                );
                assert!(
                    store.get_tx_by_hash(&[0xf2; 32]).unwrap().is_none(),
                    "102's transfer is not written"
                );
            }
        }

        /// What the live batch of block 102 answers on the store of
        /// [`the_live_batch_stops_at_a_consumed_token_cell_whose_stored_amount_is_lost`]:
        /// the live path's own after 100 and 101 of
        /// [`compatible_token_blocks`], the minted cell's payload (16 bytes of
        /// data) without its amount, the token's row there or deleted. The
        /// live token writer refuses the cell either way (the UDT stage runs
        /// first, and reads a cell under a UDT pair by the amount rule
        /// before it asks for the token's row).
        async fn the_live_batch_over_a_lost_stored_amount(
            token_row: bool,
        ) -> (tempfile::TempDir, Arc<CkbadgerStore>, anyhow::Error) {
            the_live_batch_over_a_lost_stored_amount_read_by(token_row, false).await
        }

        /// [`the_live_batch_over_a_lost_stored_amount`], with the amounts the
        /// process holds of earlier batches dropped (a process of its own
        /// that takes the store over) or kept (`amount_in_memory`: the UDT
        /// stage then finds the consumed cell's amount in its cache and does
        /// not ask the token writer, and the activity builder, which reads
        /// the stored payload, is the reader that meets the lost amount).
        async fn the_live_batch_over_a_lost_stored_amount_read_by(
            token_row: bool,
            amount_in_memory: bool,
        ) -> (tempfile::TempDir, Arc<CkbadgerStore>, anyhow::Error) {
            let (blocks, compatible) = compatible_token_blocks();
            let type_hash = crate::parser::ScriptParser::compute_script_hash(&compatible);
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            write_live_block(&indexer, blocks[0].clone()).await.unwrap();
            write_live_blocks_with_parser_token_daily(&indexer, vec![blocks[1].clone()])
                .await
                .unwrap();
            let mut lost = store
                .get_cell(&[0xf1; 32], 0, &store)
                .unwrap()
                .expect("the minted cell is live")
                .cell;
            assert_eq!((lost.udt_amount, lost.data_size), (Some(1000), 16));
            lost.udt_amount = None;
            let mut batch = StoreBatch::new(&store);
            batch
                .put_cell_payload_by_outpoint(&[0xf1; 32], 0, &lost)
                .unwrap();
            batch.commit().unwrap();
            if !token_row {
                store.delete_cf(store.cf_tokens(), &type_hash).unwrap();
            }
            if !amount_in_memory {
                // A process of its own takes the store over: no amount in memory.
                indexer.udt_cell_cache.clear();
            }
            let error =
                write_live_blocks_with_parser_token_daily(&indexer, vec![blocks[2].clone()])
                    .await
                    .err()
                    .unwrap_or_else(|| {
                        panic!(
                            "the live batch went on over a consumed token cell whose amount \
                             is lost (token row in the store: {token_row})"
                        )
                    });
            (dir, store, error)
        }

        /// Lane "amount fail fast", round 3 (1): on the live path a lost
        /// amount is a stored payload another rule wrote (an older build past
        /// its layout stamp, a registry that grew without a new layout,
        /// corruption): it is the same at every attempt and after every
        /// restart, and only a rebuild repairs it. So the live batch ends
        /// rebuild-required (`RebuildRequiredError`, the class of a corrupt
        /// stored row), which the writer loop answers by returning at once
        /// (`classify_batch_write_failure`: no cleanup, no retry) and the
        /// process by exit 78, which the supervisor does not restart. It was
        /// a plain error: cleaned up and retried three times, exit 1, and
        /// restarted into the same block. With the token's row in the store
        /// or without it (the token writer refuses the cell either way; the
        /// activity builder's refusal, met when the process still holds the
        /// amount, is the next test's third case), and nothing of the batch
        /// is committed.
        #[tokio::test]
        async fn a_lost_stored_amount_ends_the_live_batch_rebuild_required_and_unretried() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            for token_row in [true, false] {
                let (_dir, store, error) =
                    the_live_batch_over_a_lost_stored_amount(token_row).await;
                let at = format!("token row in the store: {token_row}");
                assert!(
                    crate::lifecycle::is_rebuild_required(&error),
                    "a lost stored amount is rebuild-required ({at}): {error:#}"
                );
                assert_eq!(
                    crate::sync::pipeline::classify_batch_write_failure(&error),
                    crate::sync::pipeline::BatchWriteFailurePolicy::FailFastRebuildRequired,
                    "the writer loop must not clean up and retry it ({at}): {error:#}"
                );
                // What the process reports: the writer loop's context around
                // it and the entry point's naming of the stores. The class
                // the exit code is read from (`is_rebuild_required`: 78)
                // survives both, and the words say what is lost, where, and
                // what to do.
                let reported = crate::lifecycle::annotate_rebuild_required(
                    error.context("live sync fail-fast: range 102-102"),
                    &crate::lifecycle::StoreLocation::new("mainnet", "/d", "/a"),
                );
                assert!(crate::lifecycle::is_rebuild_required(&reported), "{at}");
                let words = format!("{reported:#}");
                for part in [
                    "the amount written when the cell was created is lost",
                    &format!("prev_outpoint=0x{}:0", hex::encode([0xf1; 32])),
                    "data_size=16",
                    "delete the RocksDB data for network=mainnet, domain_store=/d, \
                     append_only_store=/a and re-sync from genesis",
                ] {
                    assert!(
                        words.contains(part),
                        "the error names {part} ({at}): {words}"
                    );
                }
                // Nothing of the batch is committed.
                assert_eq!(
                    store.get_sync_status().unwrap().tip_block_number,
                    101,
                    "the tip stays below the refused block ({at})"
                );
                assert!(
                    store.get_cell(&[0xf1; 32], 0, &store).unwrap().is_some(),
                    "the consumed cell is still live ({at})"
                );
                assert!(
                    store.get_tx_by_hash(&[0xf2; 32]).unwrap().is_none(),
                    "102's transfer is not written ({at})"
                );
                for index in [0, 1] {
                    assert!(
                        store
                            .get_cf(
                                store.cf_cells(),
                                &ckbadger_store::keys::encode_outpoint(&[0xf2; 32], index)
                            )
                            .unwrap()
                            .is_none(),
                        "no payload of 102's cells is written ({at})"
                    );
                }
            }
        }

        /// Lane "amount fail fast", round 3 (2): both live refusals name the
        /// transaction that spends the cell. The token writer reads the
        /// batch's consumed cells by their out points and knows no consumer,
        /// so with the token's row in the store the operator had the out
        /// point, the block that created the cell, the type script hash and
        /// the data size, and a batch range of up to 5,000 blocks to search.
        /// Its caller knows the consumer and names it: the block, the
        /// transaction hash and index, and the input.
        #[tokio::test]
        async fn both_live_refusals_of_a_lost_amount_name_the_transaction_that_spends_the_cell() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            // Which reader meets the cell (re-pinned by lane "token row and
            // delta order", A.3): the token writer reads every consumed cell
            // under a UDT pair that the batch reads from the store, with its
            // token's row there or not (it asked the row what the cell is,
            // and passed a row-less token's cell on to the builder); the
            // builder is the one that meets the lost amount when the process
            // still holds the cell's amount in memory.
            for (token_row, amount_in_memory, reader) in [
                (true, false, "live token writer: consumed cell of a token"),
                (false, false, "live token writer: consumed cell of a token"),
                (true, true, "activity builder: consumed UDT cell"),
            ] {
                let (_dir, _store, error) =
                    the_live_batch_over_a_lost_stored_amount_read_by(token_row, amount_in_memory)
                        .await;
                let words = format!("{error:#}");
                for part in [
                    reader,
                    "the amount written when the cell was created is lost",
                    "block=102",
                    &format!("tx_hash=0x{}", hex::encode([0xf2; 32])),
                    // the transfer follows the block's cellbase
                    "tx_index=1",
                    "input_index=0",
                    &format!("prev_outpoint=0x{}:0", hex::encode([0xf1; 32])),
                    "data_size=16",
                ] {
                    assert!(
                        words.contains(part),
                        "the error names {part} (token row in the store: {token_row}, the \
                         amount in memory: {amount_in_memory}): {words}"
                    );
                }
                assert!(
                    crate::lifecycle::is_rebuild_required(&error),
                    "rebuild-required (token row in the store: {token_row}, the amount in \
                     memory: {amount_in_memory}): {words}"
                );
            }
        }

        /// A transaction of the two chains below: its hash byte, its inputs and
        /// its outputs with their data.
        fn tx_of(
            hash_byte: u8,
            inputs: Vec<CellInput>,
            outputs: Vec<(CellOutput, String)>,
        ) -> TransactionView {
            let (outputs, outputs_data) = outputs.into_iter().unzip();
            TransactionView {
                hash: format!("0x{}", hex::encode([hash_byte; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs,
                outputs,
                outputs_data,
                witnesses: vec![],
            }
        }

        /// A lock of the two chains below, by the 20 bytes of its args. Each
        /// token's cells have locks of their own: one transaction moves at
        /// most one token of a lock, so each party's activity row carries one
        /// token delta.
        fn lock_of(args: [u8; 20]) -> Script {
            Script {
                code_hash: lock_script().code_hash,
                hash_type: "type".to_string(),
                args: format!("0x{}", hex::encode(args)),
            }
        }

        fn cell_of(capacity: u64, lock: Script, type_: Option<Script>) -> CellOutput {
            CellOutput {
                capacity: format!("0x{capacity:x}"),
                lock,
                type_,
            }
        }

        /// The store the live path writes for `blocks`, a block a batch. Before
        /// each batch but the first two the amounts the process holds of
        /// earlier batches are dropped, so every consumed input is read from
        /// the store, as after a take-over.
        async fn live_store_of(
            blocks: &[BlockResponseWithCycles],
        ) -> (tempfile::TempDir, Arc<CkbadgerStore>) {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            write_live_block(&indexer, blocks[0].clone()).await.unwrap();
            for (place, block) in blocks.iter().enumerate().skip(1) {
                if place > 1 {
                    indexer.udt_cell_cache.clear();
                }
                write_live_blocks_with_parser_token_daily(&indexer, vec![block.clone()])
                    .await
                    .unwrap_or_else(|error| {
                        panic!("the live path stopped at block {}: {error:#}", 100 + place)
                    });
            }
            (dir, store)
        }

        /// Every row of the token column families, the activity rows and the
        /// cell payloads are the same on the store the live path wrote and in
        /// what the bulk sync writes; the live store's payloads by out point.
        pub(super) fn assert_both_paths_wrote_alike(
            bulk: &crate::sync::bulk_build::BulkArtifactSnapshot,
            live: &CkbadgerStore,
        ) -> std::collections::HashMap<Vec<u8>, ckbadger_store::types::LiveCellInfo> {
            let live_tokens = crate::sync::bulk_build::collect_token_raw_rows(live).unwrap();
            assert_eq!(bulk.token_rows.tokens, live_tokens.tokens, "CF_TOKENS");
            assert_eq!(
                bulk.token_rows.token_holders, live_tokens.token_holders,
                "CF_TOKEN_HOLDERS"
            );
            assert_eq!(
                bulk.token_rows.token_holders_by_balance, live_tokens.token_holders_by_balance,
                "CF_TOKEN_HOLDERS_BY_BALANCE"
            );
            assert_eq!(
                bulk.token_rows.addr_tokens_by_balance, live_tokens.addr_tokens_by_balance,
                "CF_ADDR_TOKENS_BY_BALANCE"
            );
            assert_eq!(
                bulk.token_rows.token_transfers, live_tokens.token_transfers,
                "CF_TOKEN_TRANSFERS"
            );
            assert_eq!(
                bulk.token_rows.stats_token, live_tokens.stats_token,
                "CF_STATS_TOKEN"
            );
            assert_eq!(
                bulk.activity_rows,
                crate::sync::bulk_build::collect_activity_rows_for_test(live).unwrap(),
                "the activity rows"
            );
            let live_payloads = live
                .iterator_cf(live.cf_cells(), rocksdb::IteratorMode::Start)
                .map(|row| {
                    let (key, value) = row.unwrap();
                    (
                        key.to_vec(),
                        ckbadger_store::types::LiveCellInfo::decode(&value).unwrap(),
                    )
                })
                .collect::<std::collections::HashMap<_, _>>();
            assert_eq!(bulk.cell_payloads, live_payloads, "CF_CELLS");
            // … and raw: the append-only store's keys and values, byte for
            // byte (round 6, C7). The decoded comparison above cannot see
            // two encodings of one payload; this one names the first key
            // whose bytes differ, with both values.
            let live_rows = live
                .iterator_cf(live.cf_cells(), rocksdb::IteratorMode::Start)
                .map(|row| {
                    let (key, value) = row.unwrap();
                    (key.to_vec(), value.to_vec())
                })
                .collect::<std::collections::BTreeMap<_, _>>();
            if bulk.cell_payload_rows != live_rows {
                let keys: std::collections::BTreeSet<&Vec<u8>> = bulk
                    .cell_payload_rows
                    .keys()
                    .chain(live_rows.keys())
                    .collect();
                let hex = |value: Option<&Vec<u8>>| match value {
                    Some(value) => format!("0x{}", hex::encode(value)),
                    None => "no row".to_string(),
                };
                let differing: Vec<String> = keys
                    .into_iter()
                    .filter(|key| bulk.cell_payload_rows.get(*key) != live_rows.get(*key))
                    .map(|key| {
                        format!(
                            "key 0x{}\n  bulk: {}\n  live: {}",
                            hex::encode(key),
                            hex(bulk.cell_payload_rows.get(key)),
                            hex(live_rows.get(key))
                        )
                    })
                    .collect();
                panic!(
                    "CF_CELLS, raw: {} of {} rows differ between the bulk sync and the live \
                     path; the first:\n{}",
                    differing.len(),
                    bulk.cell_payload_rows.len().max(live_rows.len()),
                    differing[0]
                );
            }
            live_payloads
        }

        /// Lane "amount fail fast": the rule that stops a sync at a lost amount
        /// (`UdtParser::recorded_amount`) does not stop a correct chain, on
        /// either path. A token under a pair of each standard (sUDT, xUDT, a
        /// compatible deployment). 101 creates cells of each whose data is 0,
        /// 8, 15, 16 and 48 bytes long (the last an amount and extension
        /// data). 102 consumes every one of them and creates, of each token,
        /// a cell with the amounts and a cell too short for one; a second
        /// transaction of 102 consumes those: cells created and consumed in
        /// one block. The bulk sync (the blocks as the node's molecule blocks)
        /// and the live path (a block a batch, every consumed input read from
        /// the store) both run to the end and write the same payloads (an
        /// amount exactly for 16 bytes and more, the true data length), token
        /// rows, holders, transfers, token statistics and activity rows.
        #[tokio::test]
        async fn a_chain_consuming_udt_cells_of_every_data_length_stops_neither_path() {
            const LENGTHS: [usize; 5] = [0, 8, 15, 16, 48];
            const FUNDING: u64 = 20000_00000000;
            const CELL: u64 = 200_00000000;
            const FEE: u64 = 1_00000000;
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let (code, hash_type) = crate::parser::registry::a_compatible_pair_for_test();
            let tokens = [
                Script {
                    code_hash: crate::parser::udt::SUDT_CODE_HASH.to_string(),
                    hash_type: "type".to_string(),
                    args: format!("0x{}", "5a".repeat(32)),
                },
                xudt_type(),
                Script {
                    code_hash: format!("0x{}", hex::encode(code)),
                    hash_type: ckbadger_common::hash_type_label(hash_type)
                        .expect("a CKB hash type")
                        .to_string(),
                    args: xudt_type().args,
                },
            ];
            // Data of `len` bytes: `amount` in its first 16 where they fit.
            let data = |len: usize, amount: u128| {
                let mut bytes = amount.to_le_bytes().to_vec();
                bytes.resize(48, 0xD7);
                bytes.truncate(len);
                if len < 16 {
                    bytes = vec![0xD7; len];
                }
                format!("0x{}", hex::encode(bytes))
            };

            // Token t's cells are A_t's, then B_t's.
            let lock_a = |token: usize| lock_of([0xa0 + token as u8; 20]);
            let lock_b = |token: usize| lock_of([0xb0 + token as u8; 20]);

            // 101: of each token, a cell of each length (1,000 units in the
            // 16-byte cell, 500 in the 48-byte one).
            let mut created = Vec::new();
            for (place, token) in tokens.iter().enumerate() {
                for len in LENGTHS {
                    let amount = if len == 16 { 1000 } else { 500 };
                    created.push((
                        cell_of(CELL, lock_a(place), Some(token.clone())),
                        data(len, amount),
                    ));
                }
            }
            let created_count = created.len() as u64;
            created.push((
                cell_of(FUNDING - created_count * CELL - FEE, lock_script(), None),
                "0x".to_string(),
            ));
            let create = tx_of(0xf1, vec![input(0xc0, 0)], created);

            // 102, first transaction: every one of them consumed; of each
            // token the 1,500 units to its B in one cell, beside a cell of 8
            // bytes.
            let mut moved = Vec::new();
            for (place, token) in tokens.iter().enumerate() {
                moved.push((
                    cell_of(CELL, lock_b(place), Some(token.clone())),
                    data(16, 1500),
                ));
                moved.push((
                    cell_of(CELL, lock_b(place), Some(token.clone())),
                    data(8, 0),
                ));
            }
            let moved_count = moved.len() as u64;
            moved.push((
                cell_of(
                    (created_count - moved_count) * CELL - FEE,
                    lock_script(),
                    None,
                ),
                "0x".to_string(),
            ));
            let move_all = tx_of(
                0xf2,
                (0..created_count as u32)
                    .map(|index| input(0xf1, index))
                    .collect(),
                moved,
            );

            // 102, second transaction: the cells the first one created,
            // consumed in the block that created them; the units back to
            // each token's A.
            let mut returned = Vec::new();
            for (place, token) in tokens.iter().enumerate() {
                returned.push((
                    cell_of(CELL, lock_a(place), Some(token.clone())),
                    data(16, 1500),
                ));
            }
            let returned_count = returned.len() as u64;
            returned.push((
                cell_of(
                    (moved_count - returned_count) * CELL - FEE,
                    lock_script_b(),
                    None,
                ),
                "0x".to_string(),
            ));
            let return_all = tx_of(
                0xf3,
                (0..moved_count as u32)
                    .map(|index| input(0xf2, index))
                    .collect(),
                returned,
            );

            let blocks = vec![
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING)]),
                block(
                    101,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc1, 100_000_000), create],
                ),
                block(
                    102,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc2, 100_000_000), move_all, return_all],
                ),
            ];

            let bulk =
                crate::sync::bulk_build::materialize_bulk_artifacts_from_node_blocks_for_test(
                    &blocks,
                )
                .expect("the bulk sync runs to the end");
            let (_dir, store) = live_store_of(&blocks).await;
            let payloads = assert_both_paths_wrote_alike(&bulk, &store);

            // Each created cell's payload: its true data length, and an amount
            // exactly when the data holds one.
            let payload = |tx_byte: u8, index: usize| {
                let cell =
                    &payloads[ckbadger_store::keys::encode_outpoint(&[tx_byte; 32], index as i16)
                        .as_slice()];
                (cell.data_size, cell.udt_amount)
            };
            for token in 0..tokens.len() {
                for (place, len) in LENGTHS.into_iter().enumerate() {
                    let amount = match len {
                        16 => Some(1000),
                        48 => Some(500),
                        _ => None,
                    };
                    assert_eq!(
                        payload(0xf1, token * LENGTHS.len() + place),
                        (len as i32, amount),
                        "token {token}, {len} bytes"
                    );
                }
                assert_eq!(payload(0xf2, token * 2), (16, Some(1500)), "token {token}");
                assert_eq!(payload(0xf2, token * 2 + 1), (8, None), "token {token}");
                assert_eq!(payload(0xf3, token), (16, Some(1500)), "token {token}");
            }

            // Each token has its row, and its A holds its 1,500 units again.
            let mut standards = Vec::new();
            for (place, token) in tokens.iter().enumerate() {
                let holder = crate::parser::ScriptParser::compute_script_hash(&lock_a(place));
                let type_hash = crate::parser::ScriptParser::compute_script_hash(token);
                let row = store
                    .get_token(&type_hash)
                    .unwrap()
                    .expect("the token's row");
                standards.push(row.standard);
                assert_eq!(
                    store
                        .list_token_holders(&type_hash, 10)
                        .unwrap()
                        .into_iter()
                        .map(|(lock, balance)| (lock, balance.to_u128()))
                        .collect::<Vec<_>>(),
                    vec![(holder, Some(1500))],
                    "the token's A holds its 1,500 units"
                );
            }
            assert_eq!(standards, vec!["sudt", "xudt", "xudt_compatible"]);
        }

        /// Lane "token row and delta order" (A): the tokens of the zero-first
        /// chains below, one under a pair of each standard (sUDT, xUDT, an
        /// xUDT-compatible deployment), each with its standard's name in a
        /// token row.
        fn a_token_of_each_standard() -> [(Script, &'static str); 3] {
            let (code, hash_type) = crate::parser::registry::a_compatible_pair_for_test();
            [
                (
                    Script {
                        code_hash: crate::parser::udt::SUDT_CODE_HASH.to_string(),
                        hash_type: "type".to_string(),
                        args: format!("0x{}", "5a".repeat(32)),
                    },
                    "sudt",
                ),
                (xudt_type(), "xudt"),
                (
                    Script {
                        code_hash: format!("0x{}", hex::encode(code)),
                        hash_type: ckbadger_common::hash_type_label(hash_type)
                            .expect("a CKB hash type")
                            .to_string(),
                        args: xudt_type().args,
                    },
                    "xudt_compatible",
                ),
            ]
        }

        const ZERO_FIRST_FUNDING: u64 = 20000_00000000;
        const ZERO_FIRST_CELL: u64 = 200_00000000;
        const ZERO_FIRST_FEE: u64 = 1_00000000;
        /// What a cellbase of blocks 101 and later pays its miner: above the
        /// 61 CKB its output occupies (8 bytes of capacity and a secp lock
        /// of 53), as a node requires of every output.
        const ZERO_FIRST_CELLBASE: u64 = 500_00000000;

        /// A transaction of the zero-first chains. It spends `inputs`, which
        /// hold `capacity_in`, and creates `cells` in their order (a token of
        /// [`a_token_of_each_standard`] by its place, the cell's lock, and
        /// its amount in 16 bytes of data), then one plain change cell.
        fn zero_first_tx(
            hash_byte: u8,
            inputs: Vec<CellInput>,
            capacity_in: u64,
            cells: &[(usize, Script, u128)],
        ) -> TransactionView {
            let tokens = a_token_of_each_standard();
            let mut outputs: Vec<(CellOutput, String)> = cells
                .iter()
                .map(|(token, lock, amount)| {
                    (
                        cell_of(
                            ZERO_FIRST_CELL,
                            lock.clone(),
                            Some(tokens[*token].0.clone()),
                        ),
                        amount_data(*amount),
                    )
                })
                .collect();
            outputs.push((
                cell_of(
                    capacity_in - cells.len() as u64 * ZERO_FIRST_CELL - ZERO_FIRST_FEE,
                    lock_script(),
                    None,
                ),
                "0x".to_string(),
            ));
            tx_of(hash_byte, inputs, outputs)
        }

        /// Token t's first holder and its second, locks of the token's own.
        fn zero_first_a(token: usize) -> Script {
            lock_of([0xa0 + token as u8; 20])
        }
        fn zero_first_b(token: usize) -> Script {
            lock_of([0xb0 + token as u8; 20])
        }

        /// Transaction 0xf1 of every zero-first chain but one: of each token
        /// a cell that carries the amount zero, its first cell, to its A
        /// (outputs 0 to 2), and the change (output 3) with what is left.
        fn zero_first_cells() -> (TransactionView, u64) {
            let cells: Vec<_> = (0..3)
                .map(|token| (token, zero_first_a(token), 0))
                .collect();
            (
                zero_first_tx(0xf1, vec![input(0xc0, 0)], ZERO_FIRST_FUNDING, &cells),
                ZERO_FIRST_FUNDING - 3 * ZERO_FIRST_CELL - ZERO_FIRST_FEE,
            )
        }

        /// A zero-first chain: block 100 funds it, and each further block
        /// (101, 102, …) holds the transactions given for it.
        ///
        /// Against a node's rules (round 6, E): every cellbase output holds
        /// at least what it occupies ([`ZERO_FIRST_CELLBASE`]; those of
        /// blocks 101 and later held 1 CKB, under the 61 a secp output
        /// occupies). ONE departure is left, stated here and not repaired:
        /// the funding is block 100's cellbase output, and block 101 spends
        /// it, which a node refuses until the cellbase has matured (four
        /// epochs on mainnet). The indexer reads neither rule, and no
        /// assertion rests on either; a funding cell from an ordinary
        /// transaction would need a chain before block 100 that these
        /// fixtures do not have.
        fn zero_first_chain(later: Vec<Vec<TransactionView>>) -> Vec<BlockResponseWithCycles> {
            let mut blocks = vec![block(
                100,
                AR_DEPOSIT,
                vec![cellbase_tx(0xc0, ZERO_FIRST_FUNDING)],
            )];
            for (place, txs) in later.into_iter().enumerate() {
                let mut all = vec![cellbase_tx(0xc1 + place as u8, ZERO_FIRST_CELLBASE)];
                all.extend(txs);
                blocks.push(block(101 + place as u64, AR_DEPOSIT, all));
            }
            blocks
        }

        /// The store the live path writes for `blocks` with every block after
        /// the first in ONE batch.
        async fn live_store_of_one_batch(
            blocks: &[BlockResponseWithCycles],
        ) -> (tempfile::TempDir, Arc<CkbadgerStore>) {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            write_live_block(&indexer, blocks[0].clone()).await.unwrap();
            write_live_blocks_with_parser_token_daily(&indexer, blocks[1..].to_vec())
                .await
                .unwrap_or_else(|error| panic!("the live path stopped: {error:#}"));
            (dir, store)
        }

        /// What both paths must write for a zero-first chain. A token has its
        /// row from its first cell that carries an amount, the amount zero
        /// included: the row says the block of that cell (`first_seen_block`,
        /// 101 in every chain below) and the standard of its pair. The bulk
        /// sync is the reference (every such cell makes the token's
        /// `TokenAccum`); the live path is held to it, a block a batch (each
        /// consumed input read from the store, as after a take-over) and with
        /// all the blocks in one batch, by the row's named fields first and
        /// then by every row of the token column families, the activity rows
        /// and the cell payloads, byte for byte. `holders` is who holds which
        /// amount of each token at the end (in a token's own order).
        async fn assert_a_zero_first_token_has_its_row_on_both_paths(
            chain: &str,
            blocks: &[BlockResponseWithCycles],
            transfers: i64,
            holders: impl Fn(usize) -> Vec<(Script, u128)>,
        ) {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let bulk =
                crate::sync::bulk_build::materialize_bulk_artifacts_from_node_blocks_for_test(
                    blocks,
                )
                .expect("the bulk sync runs to the end");
            for one_batch in [false, true] {
                let (_dir, store) = if one_batch {
                    live_store_of_one_batch(blocks).await
                } else {
                    live_store_of(blocks).await
                };
                let batches = if one_batch {
                    "all blocks in one live batch"
                } else {
                    "a block a live batch"
                };
                for (place, (token, standard)) in a_token_of_each_standard().into_iter().enumerate()
                {
                    let type_hash = crate::parser::ScriptParser::compute_script_hash(&token);
                    let bulk_row: ckbadger_store::types::TokenInfo = bincode::deserialize(
                        bulk.token_rows.tokens.get(&type_hash).unwrap_or_else(|| {
                            panic!("{chain}: the bulk sync writes the {standard} token's row")
                        }),
                    )
                    .unwrap();
                    assert_eq!(
                        (
                            bulk_row.first_seen_block,
                            bulk_row.standard.as_str(),
                            bulk_row.transfers_count
                        ),
                        (101, standard, transfers),
                        "{chain}: the bulk sync's row of the {standard} token"
                    );
                    let live_row = store.get_token(&type_hash).unwrap().unwrap_or_else(|| {
                        panic!(
                            "{chain} ({batches}): the live path wrote no row for the {standard} \
                             token, whose first cell with an amount (zero) is created in block \
                             101; the bulk sync's row: first_seen_block={}, transfers_count={}",
                            bulk_row.first_seen_block, bulk_row.transfers_count
                        )
                    });
                    assert_eq!(
                        (
                            live_row.first_seen_block,
                            live_row.standard.as_str(),
                            live_row.transfers_count
                        ),
                        (101, standard, transfers),
                        "{chain} ({batches}): the live path's row of the {standard} token is \
                         dated from the token's first cell with an amount, as the bulk sync's"
                    );
                    assert_eq!(
                        store
                            .list_token_holders(&type_hash, 10)
                            .unwrap()
                            .into_iter()
                            .map(|(lock, balance)| (lock, balance.to_u128()))
                            .collect::<Vec<_>>(),
                        holders(place)
                            .into_iter()
                            .map(|(lock, amount)| (
                                crate::parser::ScriptParser::compute_script_hash(&lock),
                                Some(amount)
                            ))
                            .collect::<Vec<_>>(),
                        "{chain} ({batches}): the holders of the {standard} token"
                    );
                }
                assert_both_paths_wrote_alike(&bulk, &store);
            }
        }

        /// A token whose first cell carries the amount zero, and nothing
        /// moves after it. The bulk sync writes its row; the live path wrote
        /// none (its row came from a transfer, and an amount of zero is no
        /// transfer), and the API answers 500 for every such cell of an
        /// indexed store ("missing indexed token metadata").
        #[tokio::test]
        async fn a_token_whose_first_cell_holds_zero_and_never_moves_has_its_row_on_both_paths() {
            let (zero_cells, _) = zero_first_cells();
            let blocks = zero_first_chain(vec![vec![zero_cells]]);
            assert_a_zero_first_token_has_its_row_on_both_paths(
                "zero and never moved",
                &blocks,
                0,
                |_| vec![],
            )
            .await;
        }

        /// Zero first (101), then a mint in a later block (102): the row is
        /// the token's from 101, not from the block that first moves an
        /// amount.
        #[tokio::test]
        async fn a_token_minted_a_block_after_its_first_zero_cell_has_its_row_from_that_cell() {
            let (zero_cells, change) = zero_first_cells();
            let minted: Vec<_> = (0..3)
                .map(|token| (token, zero_first_a(token), 1000))
                .collect();
            let mint = zero_first_tx(0xf2, vec![input(0xf1, 3)], change, &minted);
            let blocks = zero_first_chain(vec![vec![zero_cells], vec![mint]]);
            assert_a_zero_first_token_has_its_row_on_both_paths(
                "zero, then a mint in the next block",
                &blocks,
                1,
                |token| vec![(zero_first_a(token), 1000)],
            )
            .await;
        }

        /// Zero first, then a mint by a later transaction of the same block.
        #[tokio::test]
        async fn a_token_minted_in_the_block_of_its_first_zero_cell_has_its_row_from_that_block() {
            let (zero_cells, change) = zero_first_cells();
            let minted: Vec<_> = (0..3)
                .map(|token| (token, zero_first_a(token), 1000))
                .collect();
            let mint = zero_first_tx(0xf2, vec![input(0xf1, 3)], change, &minted);
            let blocks = zero_first_chain(vec![vec![zero_cells, mint]]);
            assert_a_zero_first_token_has_its_row_on_both_paths(
                "zero, then a mint in the same block",
                &blocks,
                1,
                |token| vec![(zero_first_a(token), 1000)],
            )
            .await;
        }

        /// One transaction creates a token's zero cell (to its A) and, after
        /// it, a cell with 1,000 units (to its B).
        #[tokio::test]
        async fn a_token_minted_in_the_transaction_of_its_first_zero_cell_has_its_row_on_both_paths(
        ) {
            let cells: Vec<_> = (0..3)
                .flat_map(|token| {
                    [
                        (token, zero_first_a(token), 0),
                        (token, zero_first_b(token), 1000),
                    ]
                })
                .collect();
            let both = zero_first_tx(0xf1, vec![input(0xc0, 0)], ZERO_FIRST_FUNDING, &cells);
            let blocks = zero_first_chain(vec![vec![both]]);
            assert_a_zero_first_token_has_its_row_on_both_paths(
                "zero and a mint in one transaction",
                &blocks,
                1,
                |token| vec![(zero_first_b(token), 1000)],
            )
            .await;
        }

        /// A token's zero cell moves from its A to its B (102): no amount
        /// moves, no transfer, and the token has its row from 101.
        #[tokio::test]
        async fn a_token_whose_zero_cell_moves_to_another_lock_has_its_row_on_both_paths() {
            let (zero_cells, change) = zero_first_cells();
            let moved: Vec<_> = (0..3)
                .map(|token| (token, zero_first_b(token), 0))
                .collect();
            let move_all = zero_first_tx(
                0xf2,
                (0..4).map(|index| input(0xf1, index)).collect(),
                3 * ZERO_FIRST_CELL + change,
                &moved,
            );
            let blocks = zero_first_chain(vec![vec![zero_cells], vec![move_all]]);
            assert_a_zero_first_token_has_its_row_on_both_paths(
                "a zero cell moved to another lock",
                &blocks,
                0,
                |_| vec![],
            )
            .await;
        }

        /// A token's zero cell is consumed and none of the token is created
        /// (102): the token keeps the row its first cell gave it.
        #[tokio::test]
        async fn a_token_whose_zero_cell_is_consumed_with_nothing_created_keeps_its_row_on_both_paths(
        ) {
            let (zero_cells, change) = zero_first_cells();
            let consume_all = zero_first_tx(
                0xf2,
                (0..4).map(|index| input(0xf1, index)).collect(),
                3 * ZERO_FIRST_CELL + change,
                &[],
            );
            let blocks = zero_first_chain(vec![vec![zero_cells], vec![consume_all]]);
            assert_a_zero_first_token_has_its_row_on_both_paths(
                "a zero cell consumed, nothing created",
                &blocks,
                0,
                |_| vec![],
            )
            .await;
        }

        /// Lane "token row and delta order", round 2 (1): the usual live
        /// batch. One block in which ANOTHER token moves (1,000 units of an
        /// xUDT of its own are minted: a mint is a transfer) and which
        /// creates the first cell of a new token, holding zero, with no
        /// transfer of its own. The live token writer then has transfers to
        /// write, and the new token's row is the work of its step for a
        /// token no transfer of the batch touches (the others took the
        /// writer's no-transfer branch, or had every token moving): the step
        /// had no test, and without it the suite stayed green while such a
        /// token got no row. (Round 2 (5) made the writer's four places one
        /// loop over every token the batch names; this is still the shape
        /// that reaches a new token with no transfer beside one with.) Each
        /// new token is under a pair of each standard; both paths, a block a
        /// batch and all blocks in one.
        #[tokio::test]
        async fn a_new_tokens_first_zero_cell_beside_another_tokens_transfer_has_its_row_on_both_paths(
        ) {
            let other = Script {
                args: format!("0x{}", "7c".repeat(32)),
                ..xudt_type()
            };
            let mut outputs = vec![(
                cell_of(ZERO_FIRST_CELL, lock_of([0x9c; 20]), Some(other.clone())),
                amount_data(1000),
            )];
            outputs.extend((0..3).map(|token| {
                (
                    cell_of(
                        ZERO_FIRST_CELL,
                        zero_first_a(token),
                        Some(a_token_of_each_standard()[token].0.clone()),
                    ),
                    amount_data(0),
                )
            }));
            outputs.push((
                cell_of(
                    ZERO_FIRST_FUNDING - 4 * ZERO_FIRST_CELL - ZERO_FIRST_FEE,
                    lock_script(),
                    None,
                ),
                "0x".to_string(),
            ));
            let one_block = tx_of(0xf1, vec![input(0xc0, 0)], outputs);
            let blocks = zero_first_chain(vec![vec![one_block]]);

            // The batch is one with a transfer: the other token's mint.
            let bulk =
                crate::sync::bulk_build::materialize_bulk_artifacts_from_node_blocks_for_test(
                    &blocks,
                )
                .expect("the bulk sync runs to the end");
            let other_row: ckbadger_store::types::TokenInfo = bincode::deserialize(
                &bulk.token_rows.tokens[&crate::parser::ScriptParser::compute_script_hash(&other)],
            )
            .unwrap();
            assert_eq!(
                (other_row.first_seen_block, other_row.transfers_count),
                (101, 1),
                "the other token is minted in the block of the new tokens' first cells"
            );

            assert_a_zero_first_token_has_its_row_on_both_paths(
                "zero, beside another token's mint in the same block",
                &blocks,
                0,
                |_| vec![],
            )
            .await;
        }

        /// A token's first cell, holding zero, is created and consumed in
        /// one block (two transactions of 101), and none of the token is
        /// left: the token has its row from that block all the same.
        #[tokio::test]
        async fn a_token_whose_first_zero_cell_is_consumed_in_its_own_block_has_its_row_on_both_paths(
        ) {
            let (zero_cells, change) = zero_first_cells();
            let consume_all = zero_first_tx(
                0xf2,
                (0..4).map(|index| input(0xf1, index)).collect(),
                3 * ZERO_FIRST_CELL + change,
                &[],
            );
            let blocks = zero_first_chain(vec![vec![zero_cells, consume_all]]);
            assert_a_zero_first_token_has_its_row_on_both_paths(
                "a zero cell created and consumed in one block",
                &blocks,
                0,
                |_| vec![],
            )
            .await;
        }

        // ── Round 5: sums above u128 (a valid transaction stops no sync) ──

        /// 2 × `u128::MAX` and 3 × `u128::MAX`, in decimal.
        const TWICE_MAX: &str = "680564733841876926926749214863536422910";
        const THRICE_MAX: &str = "1020847100762815390390123822295304634365";
        const ONCE_MAX: &str = "340282366920938463463374607431768211455";

        /// A token of each standard whose OWNER is the funding lock
        /// ([`lock_script`], the lock of block 100's cellbase cell): its args
        /// are that lock's hash. Why a node would serve the transactions
        /// below (the chain's one departure from a node's rules, the
        /// funding's maturity, is stated at [`zero_first_chain`]): every one
        /// of them has an input under that lock, which is owner mode. For sUDT (`c/simple_udt.c`) owner mode is "an input's
        /// lock hash equals the script's args", and the script returns
        /// success there before it reads any amount; for xUDT (RFC 52, no
        /// flags) it is "an input's lock hash equals the first 32 bytes of
        /// the args", and the amount check is skipped. Outside owner mode
        /// either script sums a transaction's cells in u128 and fails on
        /// overflow, so only the owner can make these. The compatible pair
        /// is given the xUDT rule, the layout this code reads it by; what
        /// that deployment's own script admits is not known from here.
        fn owner_mode_tokens() -> [(Script, &'static str); 3] {
            let owner = crate::parser::ScriptParser::compute_script_hash(&lock_script());
            let args = format!("0x{}", hex::encode(owner));
            a_token_of_each_standard().map(|(script, standard)| {
                (
                    Script {
                        args: args.clone(),
                        ..script
                    },
                    standard,
                )
            })
        }

        /// The owner's mint: for each of the three tokens, one cell per
        /// `(lock, amount)` of `cells`, and the change back to the owner.
        /// Its one input is the funding cell (owner mode).
        fn wide_mint(hash_byte: u8, cells: &[(Script, u128)]) -> TransactionView {
            let mut outputs = Vec::new();
            for (token, _) in owner_mode_tokens() {
                for (lock, amount) in cells {
                    outputs.push((
                        cell_of(ZERO_FIRST_CELL, lock.clone(), Some(token.clone())),
                        amount_data(*amount),
                    ));
                }
            }
            let used = ZERO_FIRST_CELL * outputs.len() as u64;
            outputs.push((
                cell_of(
                    ZERO_FIRST_FUNDING - used - ZERO_FIRST_FEE,
                    lock_script(),
                    None,
                ),
                "0x".to_string(),
            ));
            tx_of(hash_byte, vec![input(0xc0, 0)], outputs)
        }

        /// A transaction that consumes every token cell of `mint` and its
        /// change (the owner's: owner mode) and creates, for each token, one
        /// cell per `(lock, amount)` of `cells` (none: a burn), and the
        /// change.
        fn wide_spend(
            hash_byte: u8,
            mint_byte: u8,
            minted_cells: u32,
            cells: &[(Script, u128)],
        ) -> TransactionView {
            let mut outputs = Vec::new();
            for (token, _) in owner_mode_tokens() {
                for (lock, amount) in cells {
                    outputs.push((
                        cell_of(ZERO_FIRST_CELL, lock.clone(), Some(token.clone())),
                        amount_data(*amount),
                    ));
                }
            }
            let used = ZERO_FIRST_CELL * outputs.len() as u64;
            outputs.push((
                cell_of(
                    ZERO_FIRST_FUNDING - used - 2 * ZERO_FIRST_FEE,
                    lock_script(),
                    None,
                ),
                "0x".to_string(),
            ));
            tx_of(
                hash_byte,
                (0..=minted_cells)
                    .map(|index| input(mint_byte, index))
                    .collect(),
                outputs,
            )
        }

        /// What both paths must hold of EACH of the three tokens after a
        /// chain: its transfer count, its holders (lock, balance in decimal)
        /// and its transfer rows (amount in decimal, mint, burn). The daily
        /// rows' sums and counts and the hourly rows are held to the same
        /// facts: what the mint rows sum to, what the burn rows sum to and how
        /// many there are of each (the daily rows), the transactions with a
        /// transfer row (`transfer_txs`, the daily rows: a transaction that
        /// mints to two locks is one, with two rows), and a count for every
        /// row (the hourly rows, as `transfers_count`).
        struct WideToken {
            transfers_count: i64,
            transfer_txs: u64,
            holders: Vec<(Script, &'static str)>,
            transfers: Vec<(&'static str, bool, bool)>,
        }

        /// Both paths write a chain whose sums exceed u128, stop nowhere, and
        /// write the same store: the bulk sync and the live path (a block a
        /// batch, each consumed input read from the store; and all blocks in
        /// one batch), by named fields first (the row, the holders, which
        /// are the cells' sums, the transfer rows) and then by every row of
        /// the token column families, the activity rows and the cell
        /// payloads, byte for byte.
        async fn assert_a_wide_chain_is_written_alike_on_both_paths(
            chain: &str,
            blocks: &[BlockResponseWithCycles],
            expect: WideToken,
        ) {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let bulk =
                crate::sync::bulk_build::materialize_bulk_artifacts_from_node_blocks_for_test(
                    blocks,
                )
                .unwrap_or_else(|error| panic!("{chain}: the bulk sync stopped: {error:#}"));
            let mut expected_holders: Vec<(Vec<u8>, String)> = expect
                .holders
                .iter()
                .map(|(lock, balance)| {
                    (
                        crate::parser::ScriptParser::compute_script_hash(lock),
                        balance.to_string(),
                    )
                })
                .collect();
            expected_holders.sort();
            let mut expected_transfers: Vec<(String, bool, bool)> = expect
                .transfers
                .iter()
                .map(|(amount, mint, burn)| (amount.to_string(), *mint, *burn))
                .collect();
            expected_transfers.sort();
            // the day's sums are the rows' own: every mint row, every burn row
            let sum_of = |mint: bool| {
                let mut sum = ckbadger_common::TokenBalance::zero();
                let mut count = 0u64;
                for (amount, is_mint, is_burn) in &expect.transfers {
                    if (mint && *is_mint) || (!mint && *is_burn) {
                        let amount: ckbadger_common::TokenBalance =
                            amount.parse().expect("a decimal amount");
                        sum = sum.checked_add(&amount).expect("fits the wide type");
                        count += 1;
                    }
                }
                (sum.to_string(), count)
            };
            let (expected_minted, expected_mints) = sum_of(true);
            let (expected_burned, expected_burns) = sum_of(false);
            let tip_ms = {
                let timestamp = &blocks.last().expect("a chain").block.header.timestamp;
                i64::from_str_radix(timestamp.trim_start_matches("0x"), 16)
                    .expect("a header timestamp")
            };
            for one_batch in [false, true] {
                let batches = if one_batch {
                    "all blocks in one live batch"
                } else {
                    "a block a live batch"
                };
                let dir = tempfile::tempdir().unwrap();
                let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
                let indexer = indexer_for_live_write_test(store.clone());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                write_live_block(&indexer, blocks[0].clone()).await.unwrap();
                let live_batches: Vec<Vec<BlockResponseWithCycles>> = if one_batch {
                    vec![blocks[1..].to_vec()]
                } else {
                    blocks[1..]
                        .iter()
                        .map(|block| vec![block.clone()])
                        .collect()
                };
                for (place, batch) in live_batches.into_iter().enumerate() {
                    if place > 0 {
                        // every consumed input is read from the store
                        indexer.udt_cell_cache.clear();
                    }
                    write_live_blocks_with_parser_token_daily(&indexer, batch)
                        .await
                        .unwrap_or_else(|error| {
                            panic!(
                                "{chain} ({batches}): the live path stopped at the batch that \
                                 begins with block {}: {error:#}",
                                101 + place
                            )
                        });
                }
                for (token, standard) in owner_mode_tokens() {
                    let type_hash = crate::parser::ScriptParser::compute_script_hash(&token);
                    let row = store.get_token(&type_hash).unwrap().unwrap_or_else(|| {
                        panic!("{chain} ({batches}): no row of the {standard} token")
                    });
                    assert_eq!(
                        (
                            row.first_seen_block,
                            row.standard.as_str(),
                            row.transfers_count
                        ),
                        (101, standard, expect.transfers_count),
                        "{chain} ({batches}): the row of the {standard} token"
                    );
                    let holders: Vec<(Vec<u8>, String)> = store
                        .list_token_holders(&type_hash, 10)
                        .unwrap()
                        .into_iter()
                        .map(|(lock, balance)| (lock, balance.to_string()))
                        .collect();
                    assert_eq!(
                        holders, expected_holders,
                        "{chain} ({batches}): the holders of the {standard} token are its cells' \
                         sums"
                    );
                    let mut transfers: Vec<(String, bool, bool)> = store
                        .list_token_transfers(&type_hash, 20, None)
                        .unwrap()
                        .into_iter()
                        .map(|(_, _, record)| {
                            (record.amount.to_string(), record.is_mint, record.is_burn)
                        })
                        .collect();
                    transfers.sort();
                    assert_eq!(
                        transfers, expected_transfers,
                        "{chain} ({batches}): the transfer rows of the {standard} token (amount, \
                         mint, burn)"
                    );
                    // the daily rows: the exact sums of the mints and of the
                    // burns (wide: a day's sum exceeds u128 as a row's does),
                    // their counts, the transactions with a transfer row
                    let mut minted = ckbadger_common::TokenBalance::zero();
                    let mut burned = ckbadger_common::TokenBalance::zero();
                    let (mut mints, mut burns, mut transfer_txs) = (0u64, 0u64, 0u64);
                    for (_, day) in store.list_token_daily_deltas(&type_hash).unwrap() {
                        minted = minted.checked_add(&day.minted).unwrap();
                        burned = burned.checked_add(&day.burned).unwrap();
                        mints += day.mint_count;
                        burns += day.burn_count;
                        transfer_txs += day.transfer_tx_count;
                    }
                    assert_eq!(
                        (
                            minted.to_string(),
                            burned.to_string(),
                            mints,
                            burns,
                            transfer_txs
                        ),
                        (
                            expected_minted.clone(),
                            expected_burned.clone(),
                            expected_mints,
                            expected_burns,
                            expect.transfer_txs
                        ),
                        "{chain} ({batches}): the daily rows of the {standard} token (minted, \
                         burned, mints, burns, transactions with a transfer)"
                    );
                    // the hourly rows: one count for each transfer row, all
                    // within the tip's last 24 hours
                    assert_eq!(
                        store.get_token_24h_transfers(&type_hash, tip_ms).unwrap(),
                        expect.transfers_count,
                        "{chain} ({batches}): the hourly rows of the {standard} token"
                    );
                }
                assert_both_paths_wrote_alike(&bulk, &store);
            }
        }

        /// The stop this round removes, on the CREATED side. The owner mints
        /// two cells of `u128::MAX` of a new token to one lock, in one
        /// transaction: that lock's cells of the token sum to 2 × u128::MAX.
        /// The chain admits it ([`owner_mode_tokens`]). Both sync paths
        /// stopped at it for good ("udt output delta overflow": a party's
        /// side was summed in u128). A sum is exact now: the row, one mint of
        /// 2 × MAX, the holder with 2 × MAX, and the party's token delta in
        /// its activity row.
        #[tokio::test]
        async fn two_cells_of_u128_max_minted_to_one_lock_stop_neither_path() {
            let holder = lock_of([0x91; 20]);
            let blocks = zero_first_chain(vec![vec![wide_mint(
                0xf1,
                &[(holder.clone(), u128::MAX), (holder.clone(), u128::MAX)],
            )]]);
            assert_a_wide_chain_is_written_alike_on_both_paths(
                "two cells of u128::MAX to one lock",
                &blocks,
                WideToken {
                    transfers_count: 1,
                    transfer_txs: 1,
                    holders: vec![(holder.clone(), TWICE_MAX)],
                    transfers: vec![(TWICE_MAX, true, false)],
                },
            )
            .await;

            // the party's token deltas in the transaction's activity row
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let (_dir, store) = live_store_of(&blocks).await;
            let actions = store
                .get_tx_actions(101, 1, &[0xf1; 32])
                .unwrap()
                .expect("the mint's activity row");
            let holder_hash = crate::parser::ScriptParser::compute_script_hash(&holder);
            let party = actions
                .participants
                .iter()
                .find(|party| {
                    party.id == ckbadger_store::types::ParticipantId::lock(&holder_hash).unwrap()
                })
                .expect("the holder is a party of the mint");
            let deltas: Vec<(String, bool)> = party
                .item_deltas
                .iter()
                .map(|delta| (delta.magnitude.to_string(), delta.negative))
                .collect();
            assert_eq!(
                deltas,
                vec![(TWICE_MAX.to_string(), false); 3],
                "the holder's three token deltas: + 2 × u128::MAX each"
            );
        }

        /// The same mint to TWO locks: each party's side fits u128, the
        /// token's supply (and the day's minted sum) does not.
        #[tokio::test]
        async fn u128_max_minted_to_each_of_two_locks_stops_neither_path() {
            let (first, second) = (lock_of([0x91; 20]), lock_of([0x92; 20]));
            let blocks = zero_first_chain(vec![vec![wide_mint(
                0xf1,
                &[(first.clone(), u128::MAX), (second.clone(), u128::MAX)],
            )]]);
            assert_a_wide_chain_is_written_alike_on_both_paths(
                "u128::MAX to each of two locks",
                &blocks,
                WideToken {
                    transfers_count: 2,
                    transfer_txs: 1,
                    holders: vec![(first, ONCE_MAX), (second, ONCE_MAX)],
                    transfers: vec![(ONCE_MAX, true, false), (ONCE_MAX, true, false)],
                },
            )
            .await;
        }

        /// Three cells of `u128::MAX` to one lock.
        #[tokio::test]
        async fn three_cells_of_u128_max_minted_to_one_lock_stop_neither_path() {
            let holder = lock_of([0x91; 20]);
            let blocks = zero_first_chain(vec![vec![wide_mint(
                0xf1,
                &[
                    (holder.clone(), u128::MAX),
                    (holder.clone(), u128::MAX),
                    (holder.clone(), u128::MAX),
                ],
            )]]);
            assert_a_wide_chain_is_written_alike_on_both_paths(
                "three cells of u128::MAX to one lock",
                &blocks,
                WideToken {
                    transfers_count: 1,
                    transfer_txs: 1,
                    holders: vec![(holder, THRICE_MAX)],
                    transfers: vec![(THRICE_MAX, true, false)],
                },
            )
            .await;
        }

        /// The CONSUMED side: the two cells are spent together in a later
        /// block, by a burn in owner mode (the owner's change is an input).
        /// The consumed side of the holder sums to 2 × u128::MAX ("udt input
        /// delta overflow" before). After it: no holder, a mint and a burn of
        /// 2 × MAX each.
        #[tokio::test]
        async fn two_cells_of_u128_max_burnt_together_in_a_later_block_stop_neither_path() {
            let holder = lock_of([0x91; 20]);
            let blocks = zero_first_chain(vec![
                vec![wide_mint(
                    0xf1,
                    &[(holder.clone(), u128::MAX), (holder.clone(), u128::MAX)],
                )],
                vec![wide_spend(0xf2, 0xf1, 6, &[])],
            ]);
            assert_a_wide_chain_is_written_alike_on_both_paths(
                "two cells of u128::MAX burnt together in a later block",
                &blocks,
                WideToken {
                    transfers_count: 2,
                    transfer_txs: 2,
                    holders: vec![],
                    transfers: vec![(TWICE_MAX, true, false), (TWICE_MAX, false, true)],
                },
            )
            .await;
        }

        /// The same, with the mint and the burn in ONE block.
        #[tokio::test]
        async fn two_cells_of_u128_max_minted_and_burnt_in_one_block_stop_neither_path() {
            let holder = lock_of([0x91; 20]);
            let blocks = zero_first_chain(vec![vec![
                wide_mint(
                    0xf1,
                    &[(holder.clone(), u128::MAX), (holder.clone(), u128::MAX)],
                ),
                wide_spend(0xf2, 0xf1, 6, &[]),
            ]]);
            assert_a_wide_chain_is_written_alike_on_both_paths(
                "two cells of u128::MAX minted and burnt in one block",
                &blocks,
                WideToken {
                    transfers_count: 2,
                    transfer_txs: 2,
                    holders: vec![],
                    transfers: vec![(TWICE_MAX, true, false), (TWICE_MAX, false, true)],
                },
            )
            .await;
        }

        /// A TRANSFER whose netted amount exceeds u128 (the parser's former
        /// skip: "exceeds the u128 emission width, skipping token transfers
        /// for this tx"): the holder's two cells move to another lock in one
        /// transaction (owner mode: the owner's change is an input). It has
        /// its transfer row with the exact amount, it is counted, and the
        /// holders are the cells' sums: the first lock none, the second
        /// 2 × MAX.
        #[tokio::test]
        async fn a_transfer_whose_netted_amount_exceeds_u128_has_its_row_on_both_paths() {
            let (from, to) = (lock_of([0x91; 20]), lock_of([0x92; 20]));
            let blocks = zero_first_chain(vec![
                vec![wide_mint(
                    0xf1,
                    &[(from.clone(), u128::MAX), (from.clone(), u128::MAX)],
                )],
                vec![wide_spend(
                    0xf2,
                    0xf1,
                    6,
                    &[(to.clone(), u128::MAX), (to.clone(), u128::MAX)],
                )],
            ]);
            assert_a_wide_chain_is_written_alike_on_both_paths(
                "a transfer of 2 × u128::MAX",
                &blocks,
                WideToken {
                    transfers_count: 2,
                    transfer_txs: 2,
                    holders: vec![(to, TWICE_MAX)],
                    transfers: vec![(TWICE_MAX, true, false), (TWICE_MAX, false, false)],
                },
            )
            .await;
        }

        /// A reorg over such blocks: 101 (the mint of two cells of
        /// `u128::MAX` to one lock) and 102 (their transfer to another lock)
        /// are written, rolled back to 100 and written again, a block a
        /// batch: the live path stops nowhere and the store is the bulk
        /// sync's, byte for byte.
        #[tokio::test]
        async fn a_reorg_over_sums_above_u128_rolls_back_and_replays_byte_equal() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let (from, to) = (lock_of([0x91; 20]), lock_of([0x92; 20]));
            let blocks = zero_first_chain(vec![
                vec![wide_mint(
                    0xf1,
                    &[(from.clone(), u128::MAX), (from.clone(), u128::MAX)],
                )],
                vec![wide_spend(
                    0xf2,
                    0xf1,
                    6,
                    &[(to.clone(), u128::MAX), (to.clone(), u128::MAX)],
                )],
            ]);
            let bulk =
                crate::sync::bulk_build::materialize_bulk_artifacts_from_node_blocks_for_test(
                    &blocks,
                )
                .unwrap_or_else(|error| panic!("the bulk sync stopped: {error:#}"));
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            write_live_block(&indexer, blocks[0].clone()).await.unwrap();
            let holders = |store: &CkbadgerStore| -> Vec<Vec<String>> {
                owner_mode_tokens()
                    .into_iter()
                    .map(|(token, _)| {
                        store
                            .list_token_holders(
                                &crate::parser::ScriptParser::compute_script_hash(&token),
                                10,
                            )
                            .unwrap()
                            .into_iter()
                            .map(|(_, balance)| balance.to_string())
                            .collect()
                    })
                    .collect()
            };
            for round in ["first", "replayed"] {
                for block in &blocks[1..] {
                    indexer.udt_cell_cache.clear();
                    write_live_blocks_with_parser_token_daily(&indexer, vec![block.clone()])
                        .await
                        .unwrap_or_else(|error| {
                            panic!("the live path stopped ({round} writing): {error:#}")
                        });
                }
                assert_eq!(
                    holders(&store),
                    vec![vec![TWICE_MAX.to_string()]; 3],
                    "{round} writing"
                );
                if round == "first" {
                    indexer.writer.cleanup_batch_range(101, 102).unwrap();
                    // as the writer loop does after a cleanup
                    indexer.reconcile_hodl_tracker_with_tip(100).unwrap();
                    indexer.reconcile_cell_dist_tracker_with_tip(100).unwrap();
                    assert_eq!(
                        holders(&store),
                        vec![Vec::<String>::new(); 3],
                        "the rollback takes the holders with their cells"
                    );
                }
            }
            assert_both_paths_wrote_alike(&bulk, &store);
        }

        /// Lane "token row and delta order" (A.3): a consumed cell under a
        /// UDT pair that carries an amount, zero included, and whose token
        /// has no row. Since a token has its row from its first cell with an
        /// amount on both paths, no store this build wrote holds that state:
        /// the row is lost (a store whose live path made a row from a
        /// transfer only, or corruption). The live token writer passed such
        /// a cell by, as no token's (it asked the row, not the cell's pair,
        /// what the cell is), and the batch went on: with an amount above
        /// zero, to an activity row and holders that never counted it.
        ///
        /// The store is the live path's own after 100 and 101 of the
        /// zero-first chain (101 creates, of each token, a cell holding
        /// zero), with the row of one token deleted; 102 consumes every one
        /// of those cells. The batch ends rebuild-required, unretried, naming
        /// the transaction that spends the cell and the cell, and commits
        /// nothing: for a token under a pair of each standard.
        #[tokio::test]
        async fn a_consumed_cell_with_an_amount_whose_token_row_is_lost_ends_the_live_batch_rebuild_required(
        ) {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let (zero_cells, change) = zero_first_cells();
            let consume_all = zero_first_tx(
                0xf2,
                (0..4).map(|index| input(0xf1, index)).collect(),
                3 * ZERO_FIRST_CELL + change,
                &[],
            );
            let blocks = zero_first_chain(vec![vec![zero_cells], vec![consume_all]]);
            for (place, (token, standard)) in a_token_of_each_standard().into_iter().enumerate() {
                let type_hash = crate::parser::ScriptParser::compute_script_hash(&token);
                let dir = tempfile::tempdir().unwrap();
                let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
                let indexer = indexer_for_live_write_test(store.clone());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                write_live_block(&indexer, blocks[0].clone()).await.unwrap();
                write_live_blocks_with_parser_token_daily(&indexer, vec![blocks[1].clone()])
                    .await
                    .unwrap();
                let cell = store
                    .get_cell(&[0xf1; 32], place as i16, &store)
                    .unwrap()
                    .expect("the token's zero cell is live");
                assert_eq!((cell.udt_amount, cell.data_size), (Some(0), 16));
                assert!(
                    store.get_token(&type_hash).unwrap().is_some(),
                    "the {standard} token has its row from its zero cell"
                );
                store.delete_cf(store.cf_tokens(), &type_hash).unwrap();
                // A process of its own takes the store over: every consumed
                // input is read from the store.
                indexer.udt_cell_cache.clear();

                let error =
                    write_live_blocks_with_parser_token_daily(&indexer, vec![blocks[2].clone()])
                        .await
                        .err()
                        .unwrap_or_else(|| {
                            panic!(
                                "the live batch went on over a consumed {standard} cell that \
                                 carries an amount and whose token has no row"
                            )
                        });
                assert!(
                    crate::lifecycle::is_rebuild_required(&error),
                    "a lost token row is rebuild-required ({standard}): {error:#}"
                );
                assert_eq!(
                    crate::sync::pipeline::classify_batch_write_failure(&error),
                    crate::sync::pipeline::BatchWriteFailurePolicy::FailFastRebuildRequired,
                    "the writer loop must not clean up and retry it ({standard}): {error:#}"
                );
                let words = format!("{error:#}");
                for part in [
                    "live token writer: consumed cell of a token",
                    "the cell carries an amount and its token has no row",
                    "block=102",
                    &format!("tx_hash=0x{}", hex::encode([0xf2; 32])),
                    "tx_index=1",
                    &format!("input_index={place}"),
                    &format!("prev_outpoint=0x{}:{place}", hex::encode([0xf1; 32])),
                    "created_at_block=101",
                    &format!("type_script_hash=0x{}", hex::encode(&type_hash)),
                    "amount=0",
                    "delete RocksDB and re-sync from genesis",
                ] {
                    assert!(
                        words.contains(part),
                        "the error names {part} ({standard}): {words}"
                    );
                }
                // Nothing of the batch is committed.
                assert_eq!(store.get_sync_status().unwrap().tip_block_number, 101);
                assert!(store
                    .get_cell(&[0xf1; 32], place as i16, &store)
                    .unwrap()
                    .is_some());
                assert!(store.get_tx_by_hash(&[0xf2; 32]).unwrap().is_none());
            }
        }

        /// Round 2 (6): a token that MOVES in a batch that neither finds
        /// its row in the store nor creates a cell of it that carries an
        /// amount. Its consumed cells carried an amount, so the token had
        /// its row: the same fact as a lost row, met by the writer's step
        /// instead of its reader (the reader is not asked for a cell the
        /// process still holds in memory). It was a plain error: retried
        /// three times, exit 1, restarted into the same block.
        ///
        /// The store is the live path's own after 100 to 102 of
        /// [`compatible_token_blocks`], with the token's row deleted and the
        /// process's memory kept; 103 burns A's last 400 units and creates
        /// no cell of the token. The batch ends rebuild-required, unretried,
        /// naming the token and the transaction that moves it, and commits
        /// nothing.
        #[tokio::test]
        async fn a_token_that_moves_with_no_row_and_no_cell_of_the_batch_ends_the_live_batch_rebuild_required(
        ) {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let (blocks, compatible) = compatible_token_blocks();
            let type_hash = crate::parser::ScriptParser::compute_script_hash(&compatible);
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            write_live_block(&indexer, blocks[0].clone()).await.unwrap();
            for block in &blocks[1..3] {
                write_live_blocks_with_parser_token_daily(&indexer, vec![block.clone()])
                    .await
                    .unwrap();
            }
            assert!(store.get_token(&type_hash).unwrap().is_some());
            store.delete_cf(store.cf_tokens(), &type_hash).unwrap();

            let error =
                write_live_blocks_with_parser_token_daily(&indexer, vec![blocks[3].clone()])
                    .await
                    .expect_err("a token moves and has no row");
            let words = format!("{error:#}");
            assert!(
                crate::lifecycle::is_rebuild_required(&error),
                "a moving token without its row is rebuild-required: {words}"
            );
            assert_eq!(
                crate::sync::pipeline::classify_batch_write_failure(&error),
                crate::sync::pipeline::BatchWriteFailurePolicy::FailFastRebuildRequired,
                "{words}"
            );
            for part in [
                "live token writer",
                // Round 3 (the reader's finding 5): the words of the
                // WRITER's own refusal. Every other part here is also in its
                // reader's refusal of the same store once the consumer is
                // added ("the cell carries an amount and its token has no
                // row"), so without this one the test could not tell which of
                // the two fired.
                "cells of the token that carry an amount move",
                "its token has no row",
                &format!("type_script_hash=0x{}", hex::encode(&type_hash)),
                "block=103",
                &format!("tx_hash=0x{}", hex::encode([0xf3; 32])),
                "delete RocksDB and re-sync from genesis",
            ] {
                assert!(words.contains(part), "the error names {part}: {words}");
            }
            assert_eq!(store.get_sync_status().unwrap().tip_block_number, 102);
            assert!(store.get_tx_by_hash(&[0xf3; 32]).unwrap().is_none());
        }

        /// Round 3 (the reader's finding 7): the stage's placement of a
        /// refused consumed cell (`lost_amount_with_its_consumer`) hands
        /// back, as it is, a lost-row refusal that names NO cell: the
        /// writer's own, placed already by the token and the transaction
        /// that moves it. No consumer is looked for, the words do not
        /// change, and it is still the typed refusal the live batch classes
        /// rebuild-required. The stage sends only its reader's errors this
        /// way, so nothing else reaches this arm; it is the function's
        /// contract for an error that names no cell ("any other error passes
        /// through as it is"), pinned here.
        #[test]
        fn a_lost_row_refusal_that_names_no_cell_passes_the_consumer_placement_as_it_is() {
            let refusal = crate::db::writer::udt::lost_row_of_a_moving_token_for_test(
                &[0x7a; 32],
                103,
                &[0xf3; 32],
            );
            let words = format!("{refusal:#}");
            assert!(
                words.contains("cells of the token that carry an amount move")
                    && words.contains("block=103"),
                "{words}"
            );
            let placed = lost_amount_with_its_consumer(refusal, |_, _| {
                panic!("a refusal that names no cell has no consumer to look for")
            });
            assert_eq!(format!("{placed:#}"), words, "handed back as it is");
            let lost = placed
                .downcast_ref::<crate::db::writer::udt::LostTokenRowAt>()
                .expect("still the typed refusal");
            assert_eq!(lost.out_point(), None);
            assert!(crate::lifecycle::is_rebuild_required(
                &crate::db::writer::lost_stored_udt_amount(placed)
            ));
        }

        /// A.3, what no refusal may stop: a correct store through a reorg.
        /// The token's row is written in the scope of the block of its first
        /// cell with an amount, so the rollback that takes that block away
        /// takes the row with the cell, and the replay writes both again.
        /// 101 (the zero cells) and 102 (each moved to another lock) are
        /// written, rolled back to 100, and written again, a block a batch
        /// with every consumed input read from the store: the live path
        /// stops nowhere and the store is the bulk sync's, byte for byte.
        #[tokio::test]
        async fn a_zero_first_tokens_row_goes_and_returns_with_its_first_cell_through_a_reorg() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let (zero_cells, change) = zero_first_cells();
            let moved: Vec<_> = (0..3)
                .map(|token| (token, zero_first_b(token), 0))
                .collect();
            let move_all = zero_first_tx(
                0xf2,
                (0..4).map(|index| input(0xf1, index)).collect(),
                3 * ZERO_FIRST_CELL + change,
                &moved,
            );
            let blocks = zero_first_chain(vec![vec![zero_cells], vec![move_all]]);
            let bulk =
                crate::sync::bulk_build::materialize_bulk_artifacts_from_node_blocks_for_test(
                    &blocks,
                )
                .expect("the bulk sync runs to the end");

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            write_live_block(&indexer, blocks[0].clone()).await.unwrap();
            let rows = |store: &CkbadgerStore| {
                a_token_of_each_standard()
                    .into_iter()
                    .map(|(token, _)| {
                        store
                            .get_token(&crate::parser::ScriptParser::compute_script_hash(&token))
                            .unwrap()
                            .map(|row| row.first_seen_block)
                    })
                    .collect::<Vec<_>>()
            };
            for round in ["first", "replayed"] {
                for block in &blocks[1..] {
                    indexer.udt_cell_cache.clear();
                    write_live_blocks_with_parser_token_daily(&indexer, vec![block.clone()])
                        .await
                        .unwrap_or_else(|error| {
                            panic!("the live path stopped ({round} writing): {error:#}")
                        });
                }
                assert_eq!(rows(&store), vec![Some(101); 3], "{round} writing");
                if round == "first" {
                    indexer.writer.cleanup_batch_range(101, 102).unwrap();
                    // as the writer loop does after a cleanup
                    indexer.reconcile_hodl_tracker_with_tip(100).unwrap();
                    indexer.reconcile_cell_dist_tracker_with_tip(100).unwrap();
                    assert_eq!(
                        rows(&store),
                        vec![None; 3],
                        "the rollback of 101 takes each token's row with its first cell"
                    );
                    for place in 0..3 {
                        assert!(store
                            .get_cell(&[0xf1; 32], place, &store)
                            .unwrap()
                            .is_none());
                    }
                }
            }
            assert_both_paths_wrote_alike(&bulk, &store);
        }

        /// Lane "token row and delta order" (B): a party with several token
        /// deltas in one transaction, on both paths. Six tokens (two under a
        /// pair of each standard). 101 mints 100 units of each to P, one
        /// transaction: six arrivals of one party. 102 consumes P's six
        /// cells in another order and creates 150 units of two of the tokens
        /// for P and 100 of each other one for Q: P has two arrivals and four
        /// departures in one transaction, Q four arrivals.
        ///
        /// Each party's token deltas are stored in the chain's order (the
        /// arrived as the party's created cells first show them, then the
        /// departed as its consumed cells do), so the bulk sync and the live
        /// path write the same activity rows, byte for byte. They were pushed
        /// in a `HashMap`'s order, each build's own: the two paths agreed on
        /// a party with six token deltas once in 720 times.
        #[tokio::test]
        async fn a_party_moving_several_tokens_in_one_transaction_has_one_row_on_both_paths() {
            use ckbadger_store::types::{ItemKind, ParticipantId};
            const CELL: u64 = 200_00000000;
            const FEE: u64 = 1_00000000;
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            // Token 2n is a standard's first token, 2n + 1 its second.
            let tokens: Vec<Script> = a_token_of_each_standard()
                .into_iter()
                .flat_map(|(token, _)| {
                    let second = Script {
                        args: format!("0x{}", "6b".repeat(32)),
                        ..token.clone()
                    };
                    [token, second]
                })
                .collect();
            let type_hash =
                |token: usize| crate::parser::ScriptParser::compute_script_hash(&tokens[token]);
            let (p, q) = (lock_of([0x9a; 20]), lock_of([0x9b; 20]));
            let token_cell = |token: usize, lock: &Script, amount: u128| {
                (
                    cell_of(CELL, lock.clone(), Some(tokens[token].clone())),
                    amount_data(amount),
                )
            };

            // 101: 100 units of each token to P, outputs 0 to 5.
            let mut minted: Vec<_> = (0..6).map(|token| token_cell(token, &p, 100)).collect();
            let change = ZERO_FIRST_FUNDING - 6 * CELL - FEE;
            minted.push((cell_of(change, lock_script(), None), "0x".to_string()));
            let mint = tx_of(0xf1, vec![input(0xc0, 0)], minted);

            // 102: P's cells consumed as tokens 3, 5, 0, 4, 1, 2; created:
            // token 5 for P (150), 1 for Q, 4 for P (150), then 0, 3 and 2
            // for Q.
            let consumed_order = [3u32, 5, 0, 4, 1, 2];
            let mut inputs: Vec<_> = consumed_order.iter().map(|at| input(0xf1, *at)).collect();
            inputs.push(input(0xf1, 6));
            let mut moved = vec![
                token_cell(5, &p, 150),
                token_cell(1, &q, 100),
                token_cell(4, &p, 150),
                token_cell(0, &q, 100),
                token_cell(3, &q, 100),
                token_cell(2, &q, 100),
            ];
            moved.push((cell_of(change - FEE, lock_script(), None), "0x".to_string()));
            let move_all = tx_of(0xf2, inputs, moved);

            let blocks = vec![
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, ZERO_FIRST_FUNDING)]),
                block(101, AR_DEPOSIT, vec![cellbase_tx(0xc1, 100_000_000), mint]),
                block(
                    102,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc2, 100_000_000), move_all],
                ),
            ];
            let bulk =
                crate::sync::bulk_build::materialize_bulk_artifacts_from_node_blocks_for_test(
                    &blocks,
                )
                .expect("the bulk sync runs to the end");
            let (_dir, store) = live_store_of(&blocks).await;

            // The rule, by name, on both paths' rows.
            let token_deltas = |actions: &ckbadger_store::types::TxActions, lock: &Script| {
                let lock_hash = crate::parser::ScriptParser::compute_script_hash(lock);
                actions
                    .participants
                    .iter()
                    .find(|party| party.id == ParticipantId::lock(&lock_hash).unwrap())
                    .expect("the party is in the transaction")
                    .item_deltas
                    .iter()
                    .filter(|delta| delta.kind == ItemKind::Token)
                    .map(|delta| {
                        let token = (0..6)
                            .find(|token| type_hash(*token) == delta.item_id)
                            .expect("one of the six tokens");
                        let amount = i128::try_from(delta.magnitude.to_u128().unwrap()).unwrap();
                        (token, if delta.negative { -amount } else { amount })
                    })
                    .collect::<Vec<_>>()
            };
            let rule: [(u8, usize, &Script, Vec<(usize, i128)>); 3] = [
                // P receives the six as 101 creates them
                (0xf1, 101, &p, (0..6).map(|token| (token, 100)).collect()),
                // P: arrived 5 and 4 (outputs 0 and 2), then departed 3, 0,
                // 1 and 2 as its consumed cells show them
                (
                    0xf2,
                    102,
                    &p,
                    vec![(5, 50), (4, 50), (3, -100), (0, -100), (1, -100), (2, -100)],
                ),
                // Q: arrived 1, 0, 3 and 2 as its created cells show them
                (0xf2, 102, &q, vec![(1, 100), (0, 100), (3, 100), (2, 100)]),
            ];
            for (tx_byte, block_number, party, expected) in &rule {
                let live = store
                    .get_tx_actions(*block_number as i64, 1, &[*tx_byte; 32])
                    .unwrap()
                    .expect("the live path's activity row");
                assert_eq!(
                    &token_deltas(&live, party),
                    expected,
                    "the live path, transaction 0x{tx_byte:02x}"
                );
                let bulk_row = bulk
                    .tx_actions_map
                    .values()
                    .find(|actions| actions.tx_hash == [*tx_byte; 32])
                    .expect("the bulk sync's activity row");
                assert_eq!(
                    &token_deltas(bulk_row, party),
                    expected,
                    "the bulk sync, transaction 0x{tx_byte:02x}"
                );
            }
            // And every row of both paths, byte for byte.
            assert_both_paths_wrote_alike(&bulk, &store);
        }

        /// Lane "amount fail fast": the live token writer reads a consumed
        /// cell as a token's when a token row stands under its type script
        /// hash, and stops at such a cell with data of 16 bytes or more and no
        /// recorded amount. That is a lost amount only while a row is written
        /// for no script but one of a UDT pair of the amount rule
        /// (`UdtParser::is_udt_code_hash_bytes`). Over the registry itself:
        /// every code hash of its `udt` category (both networks) under every
        /// hash type, and a code hash it does not know, each the type script
        /// of one cell with 16 bytes of data, created in 101 and consumed in
        /// 102. On both paths the cell's payload has its amount, and its
        /// script a token row, exactly when the pair is a UDT pair of the
        /// rule; the row's standard is the rule's; neither path stops at 102,
        /// and both write the same rows.
        #[tokio::test]
        async fn a_cell_has_its_amount_and_its_script_a_token_row_exactly_for_a_udt_pair_on_both_paths(
        ) {
            use crate::parser::registry::{udt_category_pairs_for_test, HASH_TYPES};
            const CELL: u64 = 200_00000000;
            const FEE: u64 = 1_00000000;
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();

            let mut pairs: Vec<([u8; 32], i16)> = Vec::new();
            for (_, code_hash, _) in udt_category_pairs_for_test() {
                for hash_type in HASH_TYPES {
                    pairs.push((code_hash, hash_type));
                }
            }
            pairs.push(([0x99; 32], 1));
            pairs.sort();
            pairs.dedup();
            let scripts: Vec<Script> = pairs
                .iter()
                .enumerate()
                .map(|(place, (code_hash, hash_type))| {
                    // Its own args, so its own type script hash.
                    let mut args = [0x5c; 32];
                    args[..2].copy_from_slice(&(place as u16).to_be_bytes());
                    Script {
                        code_hash: format!("0x{}", hex::encode(code_hash)),
                        hash_type: ckbadger_common::hash_type_label(*hash_type as u8)
                            .expect("a CKB hash type")
                            .to_string(),
                        args: format!("0x{}", hex::encode(args)),
                    }
                })
                .collect();
            let count = scripts.len() as u64;
            let funding = count * CELL + 1000_00000000;

            let mut created: Vec<(CellOutput, String)> = scripts
                .iter()
                .enumerate()
                .map(|(place, script)| {
                    let mut lock_args = [0xc0; 20];
                    lock_args[..2].copy_from_slice(&(place as u16).to_be_bytes());
                    (
                        cell_of(CELL, lock_of(lock_args), Some(script.clone())),
                        amount_data(place as u128 + 1),
                    )
                })
                .collect();
            created.push((
                cell_of(funding - count * CELL - FEE, lock_script(), None),
                "0x".to_string(),
            ));
            let create = tx_of(0xf1, vec![input(0xc0, 0)], created);
            let consume = tx_of(
                0xf2,
                (0..count as u32).map(|index| input(0xf1, index)).collect(),
                vec![(
                    cell_of(count * CELL - FEE, lock_script_b(), None),
                    "0x".to_string(),
                )],
            );
            let blocks = vec![
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, funding)]),
                block(
                    101,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc1, 100_000_000), create],
                ),
                block(
                    102,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc2, 100_000_000), consume],
                ),
            ];

            let bulk =
                crate::sync::bulk_build::materialize_bulk_artifacts_from_node_blocks_for_test(
                    &blocks,
                )
                .expect("the bulk sync runs to the end");
            let (_dir, store) = live_store_of(&blocks).await;
            let payloads = assert_both_paths_wrote_alike(&bulk, &store);

            let mut standards = std::collections::BTreeSet::new();
            let mut udt_pairs = 0;
            for (place, ((code_hash, hash_type), script)) in pairs.iter().zip(&scripts).enumerate()
            {
                let pair = format!("0x{} by hash type {hash_type}", hex::encode(code_hash));
                let by_rule = UdtParser::is_udt_code_hash_bytes(code_hash, *hash_type);
                let cell = &payloads
                    [ckbadger_store::keys::encode_outpoint(&[0xf1; 32], place as i16).as_slice()];
                assert_eq!(
                    (cell.data_size, cell.udt_amount),
                    (16, by_rule.as_ref().map(|_| place as u128 + 1)),
                    "the payload of {pair}"
                );
                let type_hash = crate::parser::ScriptParser::compute_script_hash(script);
                let row = store.get_token(&type_hash).unwrap();
                assert_eq!(
                    row.as_ref().map(|row| row.standard.as_str()),
                    by_rule.as_ref().map(|standard| standard.as_str()),
                    "the token row of {pair}"
                );
                assert_eq!(
                    bulk.token_rows.tokens.contains_key(&type_hash),
                    by_rule.is_some(),
                    "the bulk sync's token row of {pair}"
                );
                if let Some(standard) = by_rule {
                    standards.insert(standard.as_str());
                    udt_pairs += 1;
                }
            }
            assert_eq!(
                standards.into_iter().collect::<Vec<_>>(),
                vec!["sudt", "xudt", "xudt_compatible"],
                "every standard is among the pairs"
            );
            assert_eq!(
                udt_pairs,
                udt_category_pairs_for_test().len(),
                "the UDT pairs are the registry's `udt` category, each once"
            );
            // Every cell is consumed in 102: no holder is left on either path.
            assert!(bulk.token_rows.token_holders.is_empty());
        }

        /// Lane "compatible amount" (1c), the Stable++ shape: RUSD is a
        /// deployment of the compatible list. 101 opens a vault beside 500
        /// RUSD; 102 consumes the vault and the RUSD cell and recreates both,
        /// the 500 unchanged. Bulk-built (the blocks as the node's molecule
        /// blocks), the consumed asset cell carries its amount into the
        /// detector, so its supply in is 500 and 102 is an `adjust` with
        /// supply direction `flat`, as the live path says. The bulk path read
        /// no amount for the consumed cell (the detector warned "has no
        /// resolved xUDT amount; treating it as zero", 5,259 times on the
        /// owner's re-sync) and called 102 a `borrow` that minted 500. The
        /// warning itself is not captured here: the bulk reducers log on the
        /// rayon pool's threads, which a thread-local capture does not see;
        /// the verdict is the detector's reading of its supply in.
        #[tokio::test]
        async fn a_bulk_built_stablepp_transaction_reads_the_consumed_rusd_amount() {
            let (asset_code, asset_hash_type) = (
                crate::rpc::parse_hex_to_bytes(crate::parser::stablepp::ASSET_CODE_HASH_MAINNET),
                1i16,
            );
            assert_eq!(
                crate::parser::UdtParser::is_udt_code_hash_bytes(&asset_code, asset_hash_type),
                Some(crate::parser::UdtStandard::XudtCompatible),
                "RUSD's asset is a deployment of the compatible list"
            );
            let rusd = Script {
                code_hash: crate::parser::stablepp::ASSET_CODE_HASH_MAINNET.to_string(),
                hash_type: "type".to_string(),
                args: format!("0x{}", "36".repeat(32)),
            };
            let vault_lock = Script {
                code_hash: "0x4ed68fcb7eaa4ff78d46a2fad88a32ce9caffd4b96a0a4bba96ff4871f018675"
                    .to_string(),
                hash_type: "type".to_string(),
                args: format!("0x{}", "01".repeat(20)),
            };
            let output = |capacity: u64, lock: Script, type_: Option<Script>| CellOutput {
                capacity: format!("0x{capacity:x}"),
                lock,
                type_,
            };
            let tx = |hash_byte: u8, inputs: Vec<CellInput>, outputs: Vec<(CellOutput, String)>| {
                let (outputs, outputs_data) = outputs.into_iter().unzip();
                TransactionView {
                    hash: format!("0x{}", hex::encode([hash_byte; 32])),
                    version: "0x0".to_string(),
                    cell_deps: vec![],
                    header_deps: vec![],
                    inputs,
                    outputs,
                    outputs_data,
                    witnesses: vec![],
                }
            };
            let open = tx(
                0xf1,
                vec![input(0xc0, 0)],
                vec![
                    (
                        output(500_00000000, vault_lock.clone(), None),
                        "0x".to_string(),
                    ),
                    (
                        output(200_00000000, lock_script(), Some(rusd.clone())),
                        amount_data(500),
                    ),
                    (
                        output(FUNDING_CAPACITY - 701_00000000, lock_script(), None),
                        "0x".to_string(),
                    ),
                ],
            );
            let adjust = tx(
                0xf2,
                vec![input(0xf1, 0), input(0xf1, 1)],
                vec![
                    (output(500_00000000, vault_lock, None), "0x".to_string()),
                    (
                        output(199_00000000, lock_script(), Some(rusd)),
                        amount_data(500),
                    ),
                ],
            );
            let blocks = vec![
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                block(101, AR_DEPOSIT, vec![cellbase_tx(0xc1, 100_000_000), open]),
                block(
                    102,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc2, 100_000_000), adjust],
                ),
            ];
            let stablepp = |actions: &ckbadger_store::types::TxActions| {
                actions
                    .protocol_actions
                    .iter()
                    .filter(|action| action.protocol == "stablepp")
                    .map(|action| {
                        let metadata = action.metadata_value().unwrap();
                        (
                            action.action.clone(),
                            metadata["supplyDirection"].as_str().map(str::to_string),
                        )
                    })
                    .collect::<Vec<_>>()
            };

            let bulk =
                crate::sync::bulk_build::materialize_bulk_artifacts_from_node_blocks_for_test(
                    &blocks,
                )
                .expect("bulk");
            let bulk_actions = |tx_byte: u8| {
                stablepp(
                    bulk.tx_actions_map
                        .values()
                        .find(|actions| actions.tx_hash == [tx_byte; 32])
                        .unwrap_or_else(|| panic!("bulk: tx 0x{tx_byte:02x} has its activity row")),
                )
            };

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            write_live_block(&indexer, blocks[0].clone()).await.unwrap();
            for block in &blocks[1..] {
                write_live_blocks_with_parser_token_daily(&indexer, vec![block.clone()])
                    .await
                    .unwrap();
            }
            let live_actions = |tx_byte: u8| {
                let (block_number, tx_index) = store
                    .get_tx_location(&[tx_byte; 32])
                    .unwrap()
                    .unwrap_or_else(|| panic!("live: tx 0x{tx_byte:02x} is indexed"));
                stablepp(
                    &store
                        .get_tx_actions(block_number, tx_index, &[tx_byte; 32])
                        .unwrap()
                        .unwrap_or_else(|| panic!("live: tx 0x{tx_byte:02x} has its activity row")),
                )
            };

            let open_vault = vec![("open_vault".to_string(), Some("mint".to_string()))];
            let adjust_flat = vec![("adjust".to_string(), Some("flat".to_string()))];
            assert_eq!(live_actions(0xf1), open_vault, "live: 101");
            assert_eq!(live_actions(0xf2), adjust_flat, "live: 102");
            assert_eq!(bulk_actions(0xf1), open_vault, "bulk: 101");
            assert_eq!(
                bulk_actions(0xf2),
                adjust_flat,
                "bulk: 102 consumes 500 RUSD and recreates 500"
            );
        }

        #[tokio::test]
        async fn token_daily_counts_each_transaction_once_on_both_paths() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = blocks();
            let type_hash = crate::parser::ScriptParser::compute_script_hash(&xudt_type());
            let day = ckbadger_store::keys::timestamp_ms_to_date(1_700_000_101_000);
            let daily_key = ckbadger_store::keys::encode_token_daily_key(&type_hash, day).to_vec();

            let bulk = crate::sync::materialize_bulk_artifacts_for_test(&blocks).expect("bulk");
            let bulk_rows = token_daily_rows(&bulk.token_rows);
            assert_eq!(bulk_rows.len(), 1, "all three blocks share one day");
            assert_eq!(bulk_rows[0].tx_count, 2, "bulk: mint + transfer");

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            write_live_block(&indexer, blocks[0].clone()).await.unwrap();
            write_live_blocks_with_parser_token_daily(&indexer, vec![blocks[1].clone()])
                .await
                .unwrap();
            let after_mint: TokenDailyDelta =
                bincode::deserialize(&store.get_stats_key(&daily_key).unwrap().unwrap()).unwrap();
            assert_eq!(after_mint.tx_count, 1, "live: the mint");
            write_live_blocks_with_parser_token_daily(&indexer, vec![blocks[2].clone()])
                .await
                .unwrap();
            let live_rows = token_daily_rows(
                &crate::sync::bulk_build::collect_token_raw_rows(store.as_ref()).unwrap(),
            );
            assert_eq!(live_rows, bulk_rows, "live and bulk TOKEN_DAILY rows");

            // Shallow rollback of block 102: the undo pre-image restores the
            // end-of-block-101 row, count included.
            indexer.writer.cleanup_batch_range(102, 102).unwrap();
            let rolled_back: TokenDailyDelta =
                bincode::deserialize(&store.get_stats_key(&daily_key).unwrap().unwrap()).unwrap();
            assert_eq!(rolled_back, after_mint);
            assert!(store
                .find_first_invalid_token_daily_delta()
                .unwrap()
                .is_none());
        }

        /// Distinct transactions among `type_hash`'s `token_transfers` rows.
        fn distinct_transfer_txs(
            rows: &crate::sync::bulk_build::TokenRawRows,
            type_hash: &[u8],
        ) -> u64 {
            rows.token_transfers
                .iter()
                .filter(|(key, _)| key.starts_with(type_hash))
                .map(|(key, value)| {
                    ckbadger_store::TokenTransferRecord::decode_stored(key, value)
                        .unwrap()
                        .tx_hash
                })
                .collect::<std::collections::HashSet<_>>()
                .len() as u64
        }

        /// [`blocks`] plus 103: B burns 400 of its 1000 units.
        fn supply_blocks() -> Vec<BlockResponseWithCycles> {
            let burn = TransactionView {
                hash: format!("0x{}", hex::encode([0xf3u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xf2, 0)],
                outputs: vec![xudt_output(198_00000000, lock_script_b())],
                outputs_data: vec![amount_data(600)],
                witnesses: vec![],
            };
            let mut blocks = blocks();
            blocks.push(block(
                103,
                AR_DEPOSIT,
                vec![cellbase_tx(0xc3, 100_000_000), burn],
            ));
            blocks
        }

        /// I4 (IV-27): a token day carries the exact sums and counts of its
        /// mint and burn transfer records — the facts the Transactions tab
        /// shows — identically on the live writer and in bulk build, and a
        /// shallow rollback of the burn's block takes the burn back out.
        #[tokio::test]
        async fn token_daily_supply_facts_match_on_both_paths_and_roll_back() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = supply_blocks();
            let type_hash = crate::parser::ScriptParser::compute_script_hash(&xudt_type());
            let day = ckbadger_store::keys::timestamp_ms_to_date(1_700_000_101_000);
            let daily_key = ckbadger_store::keys::encode_token_daily_key(&type_hash, day).to_vec();

            let bulk = crate::sync::materialize_bulk_artifacts_for_test(&blocks).expect("bulk");
            let bulk_rows = token_daily_rows(&bulk.token_rows);
            assert_eq!(bulk_rows.len(), 1, "all four blocks share one day");
            assert_eq!(
                (
                    bulk_rows[0].minted.clone(),
                    bulk_rows[0].mint_count,
                    bulk_rows[0].burned.clone(),
                    bulk_rows[0].burn_count,
                    bulk_rows[0].tx_count,
                ),
                (1000u128.into(), 1, 400u128.into(), 1, 3),
                "bulk: the mint, the transfer and the burn"
            );
            // I5: each of the three moved an amount, so each has transfer
            // records — the count the token tabs' `total` sums — and it is the
            // number of distinct transactions in the transfer index.
            assert_eq!(
                bulk_rows[0].transfer_tx_count, 3,
                "bulk transfer transactions"
            );
            assert_eq!(distinct_transfer_txs(&bulk.token_rows, &type_hash), 3);

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            write_live_block(&indexer, blocks[0].clone()).await.unwrap();
            for b in &blocks[1..3] {
                write_live_blocks_with_parser_token_daily(&indexer, vec![b.clone()])
                    .await
                    .unwrap();
            }
            let before_burn: TokenDailyDelta =
                bincode::deserialize(&store.get_stats_key(&daily_key).unwrap().unwrap()).unwrap();
            assert_eq!(
                (before_burn.minted.clone(), before_burn.burn_count),
                (1000u128.into(), 0)
            );
            write_live_blocks_with_parser_token_daily(&indexer, vec![blocks[3].clone()])
                .await
                .unwrap();
            let live_raw = crate::sync::bulk_build::collect_token_raw_rows(store.as_ref()).unwrap();
            let live_rows = token_daily_rows(&live_raw);
            assert_eq!(live_rows, bulk_rows, "live and bulk TOKEN_DAILY rows");
            assert_eq!(distinct_transfer_txs(&live_raw, &type_hash), 3);
            assert_eq!(
                live_raw.token_transfers, bulk.token_rows.token_transfers,
                "live and bulk token_transfers rows"
            );

            indexer.writer.cleanup_batch_range(103, 103).unwrap();
            let rolled_back: TokenDailyDelta =
                bincode::deserialize(&store.get_stats_key(&daily_key).unwrap().unwrap()).unwrap();
            assert_eq!(rolled_back, before_burn, "the burn is rolled back");
            assert!(store
                .find_first_invalid_token_daily_delta()
                .unwrap()
                .is_none());
        }

        /// [`blocks`] plus 103: B spends the owner-mode cell into a plain
        /// CKB cell, so the token loses one live cell and moves no amount.
        fn live_cell_blocks() -> Vec<BlockResponseWithCycles> {
            let retire = TransactionView {
                hash: format!("0x{}", hex::encode([0xf4u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xf2, 1)],
                outputs: vec![CellOutput {
                    capacity: format!("0x{:x}", 149_00000000u64),
                    lock: lock_script_b(),
                    type_: None,
                }],
                outputs_data: vec!["0x".to_string()],
                witnesses: vec![],
            };
            let mut blocks = blocks();
            blocks.push(block(
                103,
                AR_DEPOSIT,
                vec![cellbase_tx(0xc3, 100_000_000), retire],
            ));
            blocks
        }

        /// IV-27: `TokenDailyDelta.live_cells_delta` — every member cell
        /// created +1, consumed −1 — is identical on the live writer and in
        /// bulk build, its running sum is the token's live cells (the cells of
        /// the type script in the live set, and the `cell_by_type` rows on the
        /// live store), and a shallow rollback restores the count. The mint
        /// creates two token cells (one owner-mode), the transfer moves both,
        /// 103 retires the owner-mode cell: 2, 2, 1.
        #[tokio::test]
        async fn token_daily_live_cells_match_the_live_set_on_both_paths_and_roll_back() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = live_cell_blocks();
            let type_hash = crate::parser::ScriptParser::compute_script_hash(&xudt_type());

            let bulk = crate::sync::materialize_bulk_artifacts_for_test(&blocks).expect("bulk");
            let bulk_rows = token_daily_rows(&bulk.token_rows);
            assert_eq!(bulk_rows.len(), 1, "all four blocks share one day");
            let live_set_cells = bulk
                .live_cells
                .keys()
                .filter(|outpoint| {
                    bulk.cell_payloads[*outpoint]
                        .type_script_hash()
                        .is_some_and(|hash| hash.as_slice() == type_hash.as_slice())
                })
                .count() as i64;
            assert_eq!(live_set_cells, 1, "only B's amount cell is live");
            assert_eq!(bulk_rows[0].live_cells_delta, live_set_cells, "bulk");

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            write_live_block(&indexer, blocks[0].clone()).await.unwrap();
            let mut counts = Vec::new();
            for b in &blocks[1..] {
                write_live_blocks_with_parser_token_daily(&indexer, vec![b.clone()])
                    .await
                    .unwrap();
                counts.push(store.token_live_cells_count(&type_hash).unwrap());
            }
            assert_eq!(counts, vec![2, 2, 1], "live count after 101, 102, 103");
            let live_rows = token_daily_rows(
                &crate::sync::bulk_build::collect_token_raw_rows(store.as_ref()).unwrap(),
            );
            assert_eq!(live_rows, bulk_rows, "live and bulk TOKEN_DAILY rows");
            let indexed = store
                .prefix_iterator_cf(store.cf_cell_by_type(), &type_hash)
                .count() as i64;
            assert_eq!(store.token_live_cells_count(&type_hash).unwrap(), indexed);

            // Shallow rollback of 103: the undo pre-image puts the retired
            // owner-mode cell back into the count. The append-only payloads
            // are untouched: rollback never deletes a `cells` row.
            let payloads = |store: &CkbadgerStore| {
                store
                    .iterator_cf(store.cf_cells(), rocksdb::IteratorMode::Start)
                    .map(|row| row.unwrap())
                    .collect::<Vec<_>>()
            };
            let payloads_before = payloads(store.as_ref());
            indexer.writer.cleanup_batch_range(103, 103).unwrap();
            assert_eq!(
                payloads(store.as_ref()),
                payloads_before,
                "CF_CELLS untouched"
            );
            assert_eq!(store.token_live_cells_count(&type_hash).unwrap(), 2);
            let indexed = store
                .prefix_iterator_cf(store.cf_cell_by_type(), &type_hash)
                .count() as i64;
            assert_eq!(indexed, 2, "rollback restores the type index too");
            assert!(store
                .find_first_invalid_token_daily_delta()
                .unwrap()
                .is_none());
        }

        #[tokio::test]
        async fn owner_mode_udt_cells_count_in_token_daily_on_both_paths() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let mut blocks = blocks();
            // The mint's raw timestamp falls back across an hour, while its
            // canonical t* remains at block 100's hour. The transfer advances
            // to the next hour; both CF_STATS_TOKEN paths must agree.
            for (block, raw_ms) in
                blocks
                    .iter_mut()
                    .zip([1_700_000_001_000u64, 1_699_996_400_000, 1_700_003_601_000])
            {
                block.block.header.timestamp = format!("0x{raw_ms:x}");
            }
            let bulk = crate::sync::materialize_bulk_artifacts_for_test(&blocks).expect("bulk");

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            write_live_block(&indexer, blocks[0].clone()).await.unwrap();
            for b in &blocks[1..] {
                write_live_blocks_with_parser_token_daily(&indexer, vec![b.clone()])
                    .await
                    .unwrap();
            }
            let live = crate::sync::bulk_build::collect_token_raw_rows(store.as_ref()).unwrap();

            assert!(
                !bulk.token_rows.tokens.is_empty(),
                "the fixture must create a token row"
            );
            assert_eq!(live.tokens, bulk.token_rows.tokens, "CF_TOKENS rows differ");
            assert_eq!(
                live.stats_token, bulk.token_rows.stats_token,
                "CF_STATS_TOKEN rows (transfers, TOKEN_HOURLY, TOKEN_DAILY) differ"
            );

            // Daily cumulative == Current: the daily rows add up to the live
            // cells of the token's type script, read from the cell set itself.
            let type_hash = crate::parser::ScriptParser::compute_script_hash(&xudt_type());
            let (mut current_capacity, mut current_occupied) = (0i128, 0i128);
            for outpoint in bulk.live_cells.keys() {
                let cell = &bulk.cell_payloads[outpoint];
                if cell
                    .type_script_hash()
                    .is_some_and(|hash| hash.as_slice() == type_hash.as_slice())
                {
                    current_capacity += i128::from(cell.capacity);
                    current_occupied += i128::from(cell.occupied_capacity());
                }
            }
            assert_eq!(current_capacity, 349_00000000, "both B cells are live");
            let daily = token_daily_rows(&bulk.token_rows);
            let cumulative_capacity: i128 = daily.iter().map(|d| d.owned_capacity_delta).sum();
            let cumulative_occupied: i128 = daily.iter().map(|d| d.owned_knowledge_delta).sum();
            assert_eq!(cumulative_capacity, current_capacity);
            assert_eq!(cumulative_occupied, current_occupied);
        }
    }

    /// DOB decode outcomes reach the store only through a live batch (B-5h):
    /// the spore writer applies them in the batch's last block's scope, under
    /// the journal discipline the live indexer runs with, and the queue gives
    /// them up only once the batch is committed.
    mod dob_outcomes_live {
        use super::live_dao_fee::{
            cellbase_tx, header_with_epoch_length, indexer_for_live_write_test,
            write_live_blocks_with_entity_changes, AR_DEPOSIT,
        };
        use super::*;
        use crate::rpc::BlockView;
        use crate::sync::dob_decode_worker::DobOutcome;
        use ckbadger_store::store::CF_DOB_DECODED;
        use ckbadger_store::types::{
            ClusterAggregate, CompositionTier, DecodeOutcome, DobDecodedEntry, ObjectEntry,
            ObjectExtra, ObjectStandard, SporeMediaProfile,
        };
        use ckbadger_store::{CF_CLUSTER_AGG, CF_SPORE_DATA};

        const CLUSTER: [u8; 32] = [0x57; 32];
        const SPORE: [u8; 32] = [0x58; 32];

        fn cellbase_block(number: u64) -> BlockResponseWithCycles {
            let hash_byte = (number % 251) as u8;
            let mut cellbase = cellbase_tx(hash_byte, 100_00000000);
            let mut hash = [hash_byte; 32];
            hash[..8].copy_from_slice(&number.to_le_bytes());
            cellbase.hash = format!("0x{}", hex::encode(hash));
            BlockResponseWithCycles {
                block: BlockView {
                    header: header_with_epoch_length(number, AR_DEPOSIT, 4000),
                    uncles: vec![],
                    transactions: vec![cellbase],
                    proposals: vec![],
                },
                cycles: None,
            }
        }

        fn blocks(range: std::ops::RangeInclusive<u64>) -> Vec<BlockResponseWithCycles> {
            range.map(cellbase_block).collect()
        }

        /// A live `dob/0` spore still `DecodePending`, counted under its
        /// cluster's unknown tier.
        fn seed_decode_pending_spore(store: &CkbadgerStore) {
            store
                .put_spore_direct(
                    &SPORE,
                    &ObjectEntry {
                        standard: ObjectStandard::Spore,
                        collection_id: Some(CLUSTER.to_vec()),
                        token_id: None,
                        owner_lock_hash: Some(vec![0x33; 32]),
                        name: None,
                        description: None,
                        is_live: true,
                        created_at_block: 50,
                        created_at_tx: vec![0x44; 32],
                        extra: ObjectExtra::Spore {
                            content_type: "dob/0".to_string(),
                            content_length: 8,
                            media_profile: SporeMediaProfile {
                                tier: CompositionTier::DecodePending,
                                sources: vec![],
                                issues: vec![],
                            },
                        },
                    },
                )
                .unwrap();
            let mut batch = StoreBatch::new(store);
            batch.put_cluster_aggregate(
                &CLUSTER,
                &ClusterAggregate {
                    total_count: 1,
                    live_count: 1,
                    owner_count: 1,
                    unknown_count: 1,
                    ..Default::default()
                },
            );
            batch.commit().unwrap();
        }

        fn tier(store: &CkbadgerStore) -> CompositionTier {
            match store.get_spore(&SPORE).unwrap().unwrap().extra {
                ObjectExtra::Spore { media_profile, .. } => media_profile.tier,
                other => panic!("expected spore extra, got {other:?}"),
            }
        }

        fn tier_counts(store: &CkbadgerStore) -> (i64, i64) {
            let agg = store.get_cluster_aggregate(&CLUSTER).unwrap().unwrap();
            (agg.unknown_count, agg.pure_ckb_count)
        }

        #[tokio::test]
        async fn a_queued_decode_is_applied_by_the_next_live_batch_in_its_last_block() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            write_live_blocks_with_entity_changes(
                &indexer,
                blocks(100..=101),
                TokenDailyChanges::new(),
            )
            .await
            .unwrap();
            seed_decode_pending_spore(store.as_ref());
            store.enforce_journal_discipline();

            // The worker decoded the spore (self-contained: no media sources).
            indexer.dob_outcomes.push([DobOutcome::Decoded {
                spore_id: SPORE.to_vec(),
                created_at_tx: vec![0x44; 32],
                entry: DobDecodedEntry {
                    steps: vec![],
                    media_sources: vec![],
                    decoded_at: 1_700_000_000,
                },
            }]);
            write_live_blocks_with_entity_changes(
                &indexer,
                blocks(102..=103),
                TokenDailyChanges::new(),
            )
            .await
            .unwrap();

            assert!(indexer.dob_outcomes.is_empty(), "served by the commit");
            assert_eq!(tier(store.as_ref()), CompositionTier::PureCkb);
            assert_eq!(tier_counts(store.as_ref()), (0, 1));
            assert!(matches!(
                store.get_dob_decode_outcome(&SPORE).unwrap(),
                Some(DecodeOutcome::Decoded(_))
            ));
            // Journaled in the batch's last block, all three rows.
            let journaled: Vec<(&str, Vec<u8>)> = store
                .journal_entries(103)
                .unwrap()
                .into_iter()
                .map(|entry| (entry.cf, entry.key))
                .collect();
            for cf in [CF_SPORE_DATA, CF_CLUSTER_AGG, CF_DOB_DECODED] {
                assert!(
                    journaled.iter().any(|(c, _)| *c == cf),
                    "{cf} journaled in block 103: {journaled:?}"
                );
            }
            assert!(
                store
                    .journal_entries(102)
                    .unwrap()
                    .iter()
                    .all(|entry| entry.cf != CF_DOB_DECODED),
                "the decode belongs to the batch's last block only"
            );

            // A rollback of that block restores all three together, and the
            // spore is listed again (decoded at the next indexer start).
            store.rollback_to_block(102).unwrap();
            assert_eq!(tier(store.as_ref()), CompositionTier::DecodePending);
            assert_eq!(tier_counts(store.as_ref()), (1, 0));
            assert!(store.get_dob_decode_outcome(&SPORE).unwrap().is_none());
            assert_eq!(
                store
                    .list_undecoded_dob_spores(10, None)
                    .unwrap()
                    .iter()
                    .map(|undecoded| undecoded.spore_id.clone())
                    .collect::<Vec<_>>(),
                vec![SPORE.to_vec()]
            );
        }

        /// A batch that fails before its commit leaves the outcomes queued.
        #[test]
        fn the_queue_gives_outcomes_up_only_when_served() {
            let queue = crate::sync::dob_decode_worker::DobOutcomeQueue::default();
            let outcome = |byte: u8| DobOutcome::Failed {
                spore_id: vec![byte; 32],
                created_at_tx: vec![byte; 32],
                failure: ckbadger_store::types::DobDecodeFailure {
                    category: ckbadger_store::types::DobDecodeFailureCategory::ClusterNotFound,
                    message: "x".into(),
                    failed_at: 1,
                },
            };
            queue.push([outcome(1), outcome(2)]);
            let applied = queue.pending();
            queue.push([outcome(3)]);
            // The batch that applied the first two failed: nothing is served.
            assert_eq!(queue.len(), 3);
            queue.served(applied.len());
            let left: Vec<Vec<u8>> = queue
                .pending()
                .iter()
                .map(|o| o.spore_id().to_vec())
                .collect();
            assert_eq!(left, vec![vec![3u8; 32]], "only the committed ones leave");
        }
    }

    /// Retention maintenance inside a live batch longer than the undo window
    /// (#9): a node that was down for more than 1000 blocks catches up in
    /// batches of up to 5000.
    mod retention_live {
        use super::live_dao_fee::{
            cellbase_tx, header_with_epoch_length, indexer_for_live_write_test,
            write_live_blocks_with_entity_changes, AR_DEPOSIT,
        };
        use super::*;
        use crate::rpc::BlockView;
        use ckbadger_store::types::HourlyRetentionFamily;

        const EPOCH_LENGTH: u64 = 4000;
        const TOKEN: [u8; 32] = [0x7a; 32];

        fn cellbase_block(number: u64) -> BlockResponseWithCycles {
            let hash_byte = (number % 251) as u8;
            // A secp-locked cell occupies 61 CKB; the fixture must fund that
            // exact occupied capacity for parser-derived script aggregates.
            let mut cellbase = cellbase_tx(hash_byte, 100_00000000);
            let mut hash = [hash_byte; 32];
            hash[..8].copy_from_slice(&number.to_le_bytes());
            cellbase.hash = format!("0x{}", hex::encode(hash));
            BlockResponseWithCycles {
                block: BlockView {
                    header: header_with_epoch_length(number, AR_DEPOSIT, EPOCH_LENGTH),
                    uncles: vec![],
                    transactions: vec![cellbase],
                    proposals: vec![],
                },
                cycles: None,
            }
        }

        fn blocks(range: std::ops::RangeInclusive<u64>) -> Vec<BlockResponseWithCycles> {
            range.map(cellbase_block).collect()
        }

        fn token_changes_at(blocks: &[u64]) -> TokenDailyChanges<UndatedEntityKey> {
            let mut changes = TokenDailyChanges::<UndatedEntityKey>::new();
            for &block in blocks {
                changes
                    .add_tx(block as i64, TOKEN.to_vec(), 61_00000000, 61_00000000, 1)
                    .unwrap();
            }
            changes
        }

        /// Blocks that still hold a block journal entry of one of the eight
        /// entity daily/hourly stats families.
        fn entity_stats_undo_blocks(store: &CkbadgerStore) -> Vec<i64> {
            use ckbadger_store::keys::*;
            const ENTITY_FAMILIES: [u8; 8] = [
                STATS_PREFIX_SCRIPT_DAILY,
                STATS_PREFIX_TOKEN_DAILY,
                STATS_PREFIX_TOKEN_HOURLY,
                STATS_PREFIX_CLUSTER_DAILY,
                STATS_PREFIX_SPORE_DAILY,
                STATS_PREFIX_SPORE_HOURLY,
                STATS_PREFIX_OBJECT_DAILY,
                STATS_PREFIX_OBJECT_HOURLY,
            ];
            let mut out = Vec::new();
            for item in store.iterator_cf(
                store.cf_reorg_undo_log_by_block(),
                rocksdb::IteratorMode::Start,
            ) {
                let (key, value) = item.unwrap();
                let (block, _) = decode_reorg_undo_log_key(&key);
                let row = ckbadger_store::decode_journal_value(&value).unwrap();
                if row.cf.starts_with("stats_")
                    && row
                        .key
                        .first()
                        .is_some_and(|prefix| ENTITY_FAMILIES.contains(prefix))
                {
                    out.push(block);
                }
            }
            out.dedup();
            out
        }

        #[tokio::test]
        async fn a_live_batch_longer_than_the_undo_window_commits_and_the_next_batch_prunes_it() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();

            // Reach a committed tip T = 1100, well past the 1000-block window.
            write_live_blocks_with_entity_changes(
                &indexer,
                blocks(100..=1100),
                TokenDailyChanges::new(),
            )
            .await
            .unwrap();

            // One catch-up batch T+1..T+1500 with the periodic retention request
            // armed, touching the token's daily bucket in block 1150 (below the
            // floor this batch's own tip implies) and in block 2550 (above it).
            indexer
                .hourly_retention_requested
                .store(true, Ordering::Relaxed);
            write_live_blocks_with_entity_changes(
                &indexer,
                blocks(1101..=2600),
                token_changes_at(&[1150, 2550]),
            )
            .await
            .expect("a >1000-block live batch must commit, not report store corruption");

            assert!(
                !indexer.hourly_retention_requested.load(Ordering::Relaxed),
                "the committed batch served the retention request"
            );
            let state = store
                .get_hourly_retention_state(HourlyRetentionFamily::Token)
                .unwrap()
                .expect("the retention step ran and its state is durable");
            let header_100 = store.get_block_header(100).unwrap().unwrap();
            assert_eq!(
                state.executed_cutoff_hour,
                header_100.timestamp / 3_600_000,
                "the undo-window bound is the header at committed_tip(1100) - 1000"
            );
            let undo_blocks = entity_stats_undo_blocks(&store);
            assert_eq!(
                undo_blocks,
                (101..=2600).collect::<Vec<_>>(),
                "undo rows above coverage floor 100 include each later cellbase and token blocks 1150/2550"
            );
            assert_eq!(
                store
                    .get_entity_stats_undo_contract()
                    .unwrap()
                    .unwrap()
                    .coverage_floor_block,
                100,
                "the floor follows the tip the batch was built on"
            );

            // The next batch builds on T+1500: its floor is T+500 = 1600, which
            // prunes the entry the long batch left below it.
            write_live_blocks_with_entity_changes(
                &indexer,
                blocks(2601..=2601),
                TokenDailyChanges::new(),
            )
            .await
            .unwrap();
            let undo_blocks = entity_stats_undo_blocks(&store);
            assert_eq!(
                undo_blocks,
                (1601..=2601).collect::<Vec<_>>(),
                "the next batch prunes entity undo entries through its coverage floor 1600"
            );
            assert_eq!(
                store
                    .get_entity_stats_undo_contract()
                    .unwrap()
                    .unwrap()
                    .coverage_floor_block,
                1600
            );
        }

        /// B-5a finding, closed by B-5b: the coverage contract describes which
        /// journal rows still exist, and the rows its prune deletes are never
        /// restored, so it is written outside the journal. A batch that
        /// advances the floor and is then rolled back leaves the floor exactly
        /// where its prune put it — journaled, the rollback would restore the
        /// lower floor over blocks whose journal rows are gone, and a later
        /// rollback into that gap would pass the coverage check with nothing to
        /// restore it from.
        #[tokio::test]
        async fn a_rollback_leaves_the_coverage_floor_where_the_last_prune_put_it() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();

            // Committed tip 1100, inside the window: the floor stays at -1.
            write_live_blocks_with_entity_changes(
                &indexer,
                blocks(100..=1100),
                TokenDailyChanges::new(),
            )
            .await
            .unwrap();
            assert_eq!(
                store
                    .get_entity_stats_undo_contract()
                    .unwrap()
                    .unwrap()
                    .coverage_floor_block,
                -1
            );
            // Block 1101's batch builds on 1100: its floor 100 prunes the
            // journal rows of blocks 100..=100.
            write_live_blocks_with_entity_changes(
                &indexer,
                blocks(1101..=1101),
                TokenDailyChanges::new(),
            )
            .await
            .unwrap();
            let pruned = store.get_entity_stats_undo_contract().unwrap().unwrap();
            assert_eq!(
                (pruned.coverage_floor_block, pruned.updated_at_block),
                (100, 1100)
            );
            assert!(store.journal_entries(100).unwrap().is_empty());
            assert!(!store.journal_entries(101).unwrap().is_empty());

            // Roll back the block whose batch advanced the floor.
            store.rollback_to_block(1100).unwrap();
            assert!(store.get_block_header(1101).unwrap().is_none());
            assert_eq!(
                store.get_entity_stats_undo_contract().unwrap(),
                Some(pruned),
                "the rollback leaves the floor exactly where the last prune put it"
            );
            assert!(
                store.journal_entries(100).unwrap().is_empty(),
                "pruned journal rows are never restored"
            );

            // A rollback into the pruned blocks is refused before anything
            // is written; one at the floor is allowed.
            let error = indexer
                .writer
                .ensure_rollback_within_entity_stats_coverage(
                    99,
                    crate::db::writer::ContractRequirement::Required,
                    "rollback target",
                )
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("coverage floor 100 is above rollback target 99"),
                "{error}"
            );
            indexer
                .writer
                .ensure_rollback_within_entity_stats_coverage(
                    100,
                    crate::db::writer::ContractRequirement::Required,
                    "rollback target",
                )
                .unwrap();
        }
    }

    /// mNFT outpoint reverse-index rows through the real live write path and
    /// the production two-phase rollback (#15, the mNFT half of PROTO-010).
    mod mnft_live {
        use super::live_dao_fee::{
            block, cellbase_tx, indexer_for_live_write_test, lock_script, lock_script_b,
            seed_pre_parent_header, write_live_block, AR_DEPOSIT, FUNDING_CAPACITY,
        };
        use super::*;
        use crate::parser::mnft::{
            MNFT_CLASS_CODE_HASH, MNFT_ISSUER_CODE_HASH, MNFT_TOKEN_CODE_HASH,
        };
        use crate::rpc::{CellInput, CellOutput, OutPoint, Script, TransactionView};

        const ISSUER_ID: [u8; 20] = [0x44; 20];

        fn class_id() -> Vec<u8> {
            let mut id = ISSUER_ID.to_vec();
            id.extend_from_slice(&7u32.to_le_bytes());
            id
        }

        fn token_id() -> Vec<u8> {
            let mut id = class_id();
            id.extend_from_slice(&9u32.to_le_bytes());
            id
        }

        fn type_script(code_hash: &str, args: &[u8]) -> Script {
            Script {
                code_hash: code_hash.to_string(),
                hash_type: "type".to_string(),
                args: format!("0x{}", hex::encode(args)),
            }
        }

        fn issuer_data() -> Vec<u8> {
            let mut data = vec![0u8];
            data.extend_from_slice(&1u32.to_be_bytes());
            data.extend_from_slice(&0u32.to_be_bytes());
            data
        }

        fn class_data(issued: u32) -> Vec<u8> {
            let mut data = vec![0u8];
            data.extend_from_slice(&100u32.to_be_bytes());
            data.extend_from_slice(&issued.to_be_bytes());
            data.push(3);
            for text in ["Genesis Class", "class description"] {
                data.extend_from_slice(&(text.len() as u16).to_be_bytes());
                data.extend_from_slice(text.as_bytes());
            }
            data.extend_from_slice(&0u16.to_be_bytes());
            data
        }

        fn token_data() -> Vec<u8> {
            let mut data = vec![0u8];
            data.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
            data.push(1);
            data.push(0);
            data
        }

        fn input(prev_hash_byte: u8, index: u32) -> CellInput {
            CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: format!("0x{}", hex::encode([prev_hash_byte; 32])),
                    index: format!("0x{index:x}"),
                },
            }
        }

        fn output(capacity: u64, lock: Script, type_: Option<Script>) -> CellOutput {
            CellOutput {
                capacity: format!("0x{capacity:x}"),
                lock,
                type_,
            }
        }

        const ISSUER_CAPACITY: u64 = 250_00000000;
        const CLASS_CAPACITY: u64 = 260_00000000;
        const TOKEN_CAPACITY: u64 = 270_00000000;

        /// Block 101 creates issuer, class (outpoint 0xe1:1) and token
        /// (outpoint 0xe1:2) from the block-100 funding cell.
        fn mint_block() -> BlockResponseWithCycles {
            let mint = TransactionView {
                hash: format!("0x{}", hex::encode([0xe1u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xc0, 0)],
                outputs: vec![
                    output(
                        ISSUER_CAPACITY,
                        lock_script(),
                        Some(type_script(MNFT_ISSUER_CODE_HASH, &[0xab; 32])),
                    ),
                    output(
                        CLASS_CAPACITY,
                        lock_script(),
                        Some(type_script(MNFT_CLASS_CODE_HASH, &class_id())),
                    ),
                    output(
                        TOKEN_CAPACITY,
                        lock_script(),
                        Some(type_script(MNFT_TOKEN_CODE_HASH, &token_id())),
                    ),
                    output(
                        FUNDING_CAPACITY
                            - ISSUER_CAPACITY
                            - CLASS_CAPACITY
                            - TOKEN_CAPACITY
                            - 100_000_000,
                        lock_script(),
                        None,
                    ),
                ],
                outputs_data: vec![
                    format!("0x{}", hex::encode(issuer_data())),
                    format!("0x{}", hex::encode(class_data(1))),
                    format!("0x{}", hex::encode(token_data())),
                    "0x".to_string(),
                ],
                witnesses: vec![],
            };
            block(101, AR_DEPOSIT, vec![cellbase_tx(0xc1, 100_000_000), mint])
        }

        /// Block 102 moves the token to lock B at outpoint 0xe2:0.
        fn transfer_block() -> BlockResponseWithCycles {
            let transfer = TransactionView {
                hash: format!("0x{}", hex::encode([0xe2u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xe1, 2)],
                outputs: vec![output(
                    TOKEN_CAPACITY - 100_000,
                    lock_script_b(),
                    Some(type_script(MNFT_TOKEN_CODE_HASH, &token_id())),
                )],
                outputs_data: vec![format!("0x{}", hex::encode(token_data()))],
                witnesses: vec![],
            };
            block(
                102,
                AR_DEPOSIT,
                vec![cellbase_tx(0xc2, 100_000_000), transfer],
            )
        }

        /// Block 102 re-creates the class cell at outpoint 0xe3:0 (an update).
        fn class_recreate_block() -> BlockResponseWithCycles {
            let recreate = TransactionView {
                hash: format!("0x{}", hex::encode([0xe3u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xe1, 1)],
                outputs: vec![output(
                    CLASS_CAPACITY - 100_000,
                    lock_script(),
                    Some(type_script(MNFT_CLASS_CODE_HASH, &class_id())),
                )],
                outputs_data: vec![format!("0x{}", hex::encode(class_data(1)))],
                witnesses: vec![],
            };
            block(
                102,
                AR_DEPOSIT,
                vec![cellbase_tx(0xc2, 100_000_000), recreate],
            )
        }

        fn cells_dump(store: &CkbadgerStore) -> Vec<(Vec<u8>, Vec<u8>)> {
            store
                .iterator_cf(store.cf_cells(), rocksdb::IteratorMode::Start)
                .map(|item| {
                    let (key, value) = item.unwrap();
                    (key.to_vec(), value.to_vec())
                })
                .collect()
        }

        async fn indexed_through(last: BlockResponseWithCycles) -> Arc<CkbadgerStore> {
            let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            seed_pre_parent_header(store.as_ref());
            for b in [
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                mint_block(),
                last,
            ] {
                write_live_block(&indexer, b).await.unwrap();
            }
            store
        }

        fn rollback_to(store: &CkbadgerStore, fork_point: i64) {
            store.rollback_to_block(fork_point).unwrap();
        }

        /// Block 103 burns the token (0xe2:0) into a plain cell.
        fn burn_block() -> BlockResponseWithCycles {
            let burn = TransactionView {
                hash: format!("0x{}", hex::encode([0xe4u8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xe2, 0)],
                outputs: vec![output(TOKEN_CAPACITY - 200_000, lock_script_b(), None)],
                outputs_data: vec!["0x".to_string()],
                witnesses: vec![],
            };
            block(103, AR_DEPOSIT, vec![cellbase_tx(0xc3, 100_000_000), burn])
        }

        fn collection_daily_rows(store: &CkbadgerStore) -> Vec<(Vec<u8>, Vec<u8>)> {
            store
                .iterator_cf(
                    store.cf_collection_activity_daily(),
                    rocksdb::IteratorMode::Start,
                )
                .map(|row| {
                    let (key, value) = row.unwrap();
                    (key.to_vec(), value.to_vec())
                })
                .collect()
        }

        fn daily_row(day: u32, mint: u64, transfer: u64, burn: u64) -> (Vec<u8>, Vec<u8>) {
            (
                ckbadger_store::keys::encode_collection_activity_daily_key(&class_id(), day)
                    .to_vec(),
                bincode::serialize(&ckbadger_store::CollectionActivityDailyCounts {
                    mint_transactions: mint,
                    transfer_transactions: transfer,
                    burn_transactions: burn,
                })
                .unwrap(),
            )
        }

        fn derived_activity_count(store: &CkbadgerStore) -> Option<Vec<i128>> {
            store
                .get_derived_value(
                    ckbadger_store::CF_OBJECT_COLLECTION_ACTIVITY_COUNT,
                    &ckbadger_store::keys::encode_object_collection_activity_prefix(&class_id()),
                )
                .unwrap()
        }

        /// L2 (J5): the derived per-collection activity row count is kept by
        /// the live writer (one per collection activity row), equals a
        /// from-scratch rebuild at the tip, and undo replay restores the
        /// count of the fork block.
        #[tokio::test]
        async fn derived_collection_activity_count_is_maintained_live_and_rolls_back() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            seed_pre_parent_header(store.as_ref());
            crate::derive::derive_to_completion(store.as_ref()).unwrap();
            let mut counts = Vec::new();
            for b in [
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                mint_block(),
                transfer_block(),
                burn_block(),
            ] {
                write_live_block(&indexer, b).await.unwrap();
                counts.push(derived_activity_count(&store));
            }
            assert_eq!(
                counts,
                vec![None, Some(vec![1]), Some(vec![2]), Some(vec![3])],
                "mint, transfer and burn each add one collection activity row"
            );
            // The derivation completed at 99, below every live block: undo
            // replay owns this rollback and restores the fork block's count.
            crate::derive::invalidate_for_rollback(store.as_ref(), 102).unwrap();
            rollback_to(store.as_ref(), 102);
            assert_eq!(
                derived_activity_count(&store),
                Some(vec![2]),
                "undo replay to 102"
            );
            crate::derive::rederive_to_completion(store.as_ref()).unwrap();
            assert_eq!(
                derived_activity_count(&store),
                Some(vec![2]),
                "rebuild at tip 102"
            );

            // Now complete at 102: a rollback below it resets the derivation
            // (the rows are cleared and derived again), never replays it.
            crate::derive::invalidate_for_rollback(store.as_ref(), 101).unwrap();
            assert_eq!(
                derived_activity_count(&store),
                None,
                "reset before the rollback"
            );
            rollback_to(store.as_ref(), 101);
            crate::derive::derive_to_completion(store.as_ref()).unwrap();
            assert_eq!(
                derived_activity_count(&store),
                Some(vec![1]),
                "derived again at 101"
            );
        }

        /// ID-COL: `collection_activity_daily` — one row per (collection,
        /// UTC+8 day) with the day's mint / transfer / burn transactions —
        /// is byte-identical from bulk build, a block-at-a-time live sync and
        /// a multi-block live batch; a shallow rollback takes the deleted
        /// rows' contributions back off their day (deleting a day that
        /// reaches zero) and never touches the append-only store. The mint
        /// (101) lands on day one, the transfer (102) and the burn (103) on
        /// day two.
        #[tokio::test]
        async fn collection_daily_rows_match_on_both_paths_and_roll_back() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let mut blocks = vec![
                block(100, AR_DEPOSIT, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                mint_block(),
                transfer_block(),
                burn_block(),
            ];
            const DAY_MS: u64 = 86_400_000;
            for b in &mut blocks[2..] {
                let raw = u64::from_str_radix(&b.block.header.timestamp[2..], 16).unwrap();
                b.block.header.timestamp = format!("0x{:x}", raw + DAY_MS);
            }
            let day = |b: &BlockResponseWithCycles| {
                ckbadger_store::keys::stats_day_yyyymmdd(
                    i64::from_str_radix(&b.block.header.timestamp[2..], 16).unwrap(),
                )
                .unwrap()
            };
            let (day_one, day_two) = (day(&blocks[1]), day(&blocks[2]));
            assert_ne!(day_one, day_two);
            let expected = vec![daily_row(day_one, 1, 0, 0), daily_row(day_two, 0, 1, 1)];

            let bulk = crate::sync::materialize_bulk_artifacts_for_test(&blocks).expect("bulk");
            assert_eq!(bulk.collection_activity_daily, expected, "bulk rows");

            let open = || {
                let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
                let indexer = indexer_for_live_write_test(store.clone());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                seed_pre_parent_header(store.as_ref());
                (store, indexer)
            };
            let (single, single_indexer) = open();
            for b in blocks.clone() {
                write_live_block(&single_indexer, b).await.unwrap();
            }
            assert_eq!(
                collection_daily_rows(&single),
                expected,
                "single-block live"
            );
            let (multi, multi_indexer) = open();
            write_live_block(&multi_indexer, blocks[0].clone())
                .await
                .unwrap();
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &multi_indexer,
                blocks[1..].to_vec(),
            )
            .await
            .unwrap();
            assert_eq!(collection_daily_rows(&multi), expected, "multi-block live");

            let cells_before = cells_dump(&single);
            rollback_to(&single, 102);
            assert_eq!(
                collection_daily_rows(&single),
                vec![daily_row(day_one, 1, 0, 0), daily_row(day_two, 0, 1, 0)],
                "rolling back the burn takes it off day two"
            );
            rollback_to(&single, 101);
            assert_eq!(
                collection_daily_rows(&single),
                vec![daily_row(day_one, 1, 0, 0)],
                "day two reached zero and is deleted"
            );
            assert_eq!(cells_dump(&single), cells_before, "CF_CELLS untouched");
        }

        #[tokio::test]
        async fn mnft_transfer_rollback_removes_the_new_outpoint_row() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let store = indexed_through(transfer_block()).await;
            assert_eq!(
                store
                    .list_mnft_token_outpoints_by_token_id(&token_id())
                    .unwrap(),
                vec![([0xe1u8; 32].to_vec(), 2), ([0xe2u8; 32].to_vec(), 0)],
                "the fixture must move the token"
            );
            let cells_before = cells_dump(&store);

            rollback_to(&store, 101);

            assert_eq!(
                store
                    .list_mnft_token_outpoints_by_token_id(&token_id())
                    .unwrap(),
                vec![([0xe1u8; 32].to_vec(), 2)],
                "only the surviving mint outpoint remains"
            );
            assert_eq!(
                store
                    .get_mnft_token_id_by_outpoint(&[0xe2u8; 32], 0)
                    .unwrap(),
                None,
                "the rolled-back transfer's outpoint row is gone"
            );
            assert_eq!(
                cells_dump(&store),
                cells_before,
                "append-only CF_CELLS bytes are untouched by rollback"
            );
        }

        #[tokio::test]
        async fn mnft_class_recreate_rollback_removes_the_new_outpoint_row() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let store = indexed_through(class_recreate_block()).await;
            assert_eq!(
                store
                    .get_mnft_class_id_by_outpoint(&[0xe3u8; 32], 0)
                    .unwrap(),
                Some(class_id()),
                "the fixture must re-create the class"
            );
            let cells_before = cells_dump(&store);

            rollback_to(&store, 101);

            assert_eq!(
                store
                    .get_mnft_class_id_by_outpoint(&[0xe3u8; 32], 0)
                    .unwrap(),
                None,
                "the rolled-back class outpoint row is gone"
            );
            assert_eq!(
                store
                    .get_mnft_class_id_by_outpoint(&[0xe1u8; 32], 1)
                    .unwrap(),
                Some(class_id()),
                "the surviving class outpoint row stays"
            );
            assert_eq!(cells_dump(&store), cells_before);
        }
    }

    // ── Unique Cell binding: live write path vs bulk build ────────────────
    //
    // The issuance co-occurrence rule binds a Unique Cell's token metadata to
    // the single xUDT type *minted* in the same transaction. "Minted" means the
    // type appears on no input of that transaction — including inputs created
    // in earlier batches, which is the normal case for an already-issued token.
    // The bulk reducer vetoes on all resolved inputs, so the live write path
    // must veto on exactly the same set; otherwise the two sync paths persist
    // different metadata for the same chain.

    /// Bulk build and live sync must produce byte-identical participant rows.
    mod participant_rows_parity {
        use super::live_dao_fee::{
            block, cellbase_tx, indexer_for_live_write_test, lock_script, lock_script_b,
            naming_detectors, transfer_tx, write_live_block, NAMED_PREFIX,
        };
        use super::*;
        use crate::sync::materialize_bulk_artifacts_for_test;
        use ckbadger_store::types::AddrTxValue;
        use std::collections::BTreeMap;

        const AR: u64 = 10_000_000_000_000_000;
        const FUNDING_CAPACITY: u64 = 3000_00000000;

        /// Block 100 funds lock A; block 101 spends it to lock B, and the
        /// injected detector names a party holding no cell at all.
        fn parity_blocks() -> Vec<BlockResponseWithCycles> {
            vec![
                block(100, AR, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                block(
                    101,
                    AR,
                    vec![
                        cellbase_tx(0xc1, 100_000_000),
                        transfer_tx(0xd1, 0xc0, FUNDING_CAPACITY - 100_000_000, lock_script_b()),
                    ],
                ),
            ]
        }

        #[allow(clippy::type_complexity)]
        pub(super) fn live_rows(
            store: &CkbadgerStore,
        ) -> (
            BTreeMap<([u8; 32], i64, i32), AddrTxValue>,
            BTreeMap<([u8; 20], i64, i32), AddrTxValue>,
        ) {
            let mut by_lock = BTreeMap::new();
            for item in store.iterator_cf(store.cf_addr_txs(), rocksdb::IteratorMode::Start) {
                let (key, value) = item.unwrap();
                by_lock.insert(
                    ckbadger_store::keys::decode_addr_tx_key(&key).unwrap(),
                    bincode::deserialize(&value).unwrap(),
                );
            }
            let mut by_prefix = BTreeMap::new();
            for item in
                store.iterator_cf(store.cf_addr_txs_by_prefix(), rocksdb::IteratorMode::Start)
            {
                let (key, value) = item.unwrap();
                by_prefix.insert(
                    ckbadger_store::keys::decode_addr_tx_by_prefix_key(&key).unwrap(),
                    bincode::deserialize(&value).unwrap(),
                );
            }
            (by_lock, by_prefix)
        }

        #[test]
        fn bulk_writes_prefix_rows_and_counters_for_named_participants() {
            let _guard =
                crate::db::writer::activities::test_detector_override::install(naming_detectors);
            let snapshot = materialize_bulk_artifacts_for_test(&parity_blocks())
                .expect("bulk build must succeed");

            let lock_a = crate::parser::ScriptParser::compute_script_hash(&lock_script());
            let lock_b = crate::parser::ScriptParser::compute_script_hash(&lock_script_b());
            let mut positions: Vec<(Vec<u8>, i64, i32)> = snapshot
                .addr_txs
                .keys()
                .map(|(lock_hash, block_num, tx_idx)| (lock_hash.to_vec(), *block_num, *tx_idx))
                .collect();
            positions.sort();
            assert_eq!(
                positions,
                vec![
                    (lock_a.clone(), 100, 0),
                    (lock_a.clone(), 101, 0),
                    (lock_a.clone(), 101, 1),
                    (lock_b.clone(), 101, 1),
                ]
            );

            assert_eq!(snapshot.addr_txs_by_prefix.len(), 1);
            let ((prefix, block_num, tx_idx), value) =
                snapshot.addr_txs_by_prefix.iter().next().unwrap();
            assert_eq!((*prefix, *block_num, *tx_idx), (NAMED_PREFIX, 101, 1));
            assert_eq!(value.flags, AddrTxValue::TX_TYPE_NAMED);
            assert_eq!(value.capacity_change, 0);

            assert_eq!(
                snapshot
                    .addr_prefix_stats
                    .get(&NAMED_PREFIX)
                    .expect("prefix counter")
                    .txs_count,
                1
            );
            assert_eq!(
                snapshot
                    .core
                    .address_balances
                    .get(lock_a.as_slice())
                    .expect("lock A balance")
                    .txs_count,
                3,
                "addr_balance still counts only cell participations"
            );
        }

        /// The senders bit through both write paths: lock A spends block 100's
        /// cellbase output in block 101, lock B is only paid. Live sync and bulk
        /// build mark A and only A as a sender of that transaction, in its
        /// `TxActions` row and in its addr_txs row, and write the same rows; no
        /// party of a cellbase sends.
        #[tokio::test]
        async fn live_and_bulk_write_the_same_senders() {
            use ckbadger_store::types::TAG_INPUT;
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = parity_blocks();
            let snapshot =
                materialize_bulk_artifacts_for_test(&blocks).expect("bulk build must succeed");
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            let indexer = indexer_for_live_write_test(store.clone());
            for b in &blocks {
                write_live_block(&indexer, b.clone()).await.unwrap();
            }

            let (live, _) = live_rows(&store);
            assert_eq!(snapshot.addr_txs, live, "bulk and live addr_txs rows");
            let lock_a: [u8; 32] = crate::parser::ScriptParser::compute_script_hash(&lock_script())
                .try_into()
                .unwrap();
            let lock_b: [u8; 32] =
                crate::parser::ScriptParser::compute_script_hash(&lock_script_b())
                    .try_into()
                    .unwrap();
            let sent = |lock: [u8; 32], block: i64, tx: i32| {
                live.get(&(lock, block, tx))
                    .unwrap_or_else(|| panic!("no addr_txs row {block}:{tx}"))
                    .tags
                    & TAG_INPUT
                    != 0
            };
            assert!(sent(lock_a, 101, 1), "A spent its cell in block 101");
            assert!(!sent(lock_b, 101, 1), "B was only paid");
            assert!(!sent(lock_a, 100, 0), "no party of a cellbase sends");
            assert!(!sent(lock_a, 101, 0), "no party of a cellbase sends");

            let transfer = &blocks[1].block.transactions[1];
            let tx_hash = crate::rpc::parse_hex_to_bytes(&transfer.hash);
            let live_actions = store
                .get_tx_actions(101, 1, &tx_hash)
                .unwrap()
                .expect("live TxActions row");
            let bulk_actions = snapshot
                .tx_actions_map
                .values()
                .find(|actions| actions.tx_hash == tx_hash)
                .expect("bulk TxActions row");
            assert_eq!(
                bincode::serialize(&live_actions).unwrap(),
                bincode::serialize(bulk_actions).unwrap(),
                "the two sync paths must write the same tx_actions row"
            );
            let senders = |actions: &ckbadger_store::types::TxActions| {
                actions
                    .participants
                    .iter()
                    .map(|p| (p.id, p.sent(), p.tags))
                    .collect::<Vec<_>>()
            };
            assert_eq!(senders(bulk_actions), senders(&live_actions));
            assert_eq!(
                senders(&live_actions)
                    .iter()
                    .filter(|(_, sent, _)| *sent)
                    .map(|(id, _, _)| *id)
                    .collect::<Vec<_>>(),
                vec![ckbadger_store::types::ParticipantId::Lock(lock_a)]
            );
        }

        /// End-to-end equivalence: with no detector naming anybody, the rows the
        /// live path writes are exactly the rows the old cell-derived writer
        /// produced, and the prefix index stays empty.
        ///
        /// `addr_tx_rows` is proven equal to the legacy derivation at the
        /// builder level in `participant_rows`; this closes the loop through the
        /// real write path. Tags are cross-checked against CF_TX_ACTIONS — an
        /// independent record — rather than against the row being verified.
        #[tokio::test]
        async fn live_rows_equal_legacy_for_real_block_fixture() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = parity_blocks();
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            let indexer = indexer_for_live_write_test(store.clone());
            for b in &blocks {
                write_live_block(&indexer, b.clone()).await.unwrap();
            }

            // The legacy derivation, from cells: every lock touched by a tx's
            // outputs, plus (for non-cellbase) by its inputs.
            let mut outputs_by_outpoint: HashMap<(Vec<u8>, usize), (Vec<u8>, i64)> = HashMap::new();
            for block in &blocks {
                for tx in &block.block.transactions {
                    let tx_hash = crate::rpc::parse_hex_to_bytes(&tx.hash);
                    for (index, output) in tx.outputs.iter().enumerate() {
                        outputs_by_outpoint.insert(
                            (tx_hash.clone(), index),
                            (
                                crate::parser::ScriptParser::compute_script_hash(&output.lock),
                                i64::from_str_radix(output.capacity.trim_start_matches("0x"), 16)
                                    .unwrap(),
                            ),
                        );
                    }
                }
            }

            let mut expected: BTreeMap<([u8; 32], i64, i32), ckbadger_store::types::AddrTxValue> =
                BTreeMap::new();
            for block in &blocks {
                let block_number =
                    i64::from_str_radix(block.block.header.number.trim_start_matches("0x"), 16)
                        .unwrap();
                for (tx_index, tx) in block.block.transactions.iter().enumerate() {
                    let is_cellbase = tx_index == 0;
                    let tx_hash = crate::rpc::parse_hex_to_bytes(&tx.hash);
                    let tx_index = tx_index as i32;
                    // (out_cap, in_cap, has_out, has_in)
                    let mut per_addr: BTreeMap<Vec<u8>, (i64, i64, bool, bool)> = BTreeMap::new();
                    for output in &tx.outputs {
                        let lock = crate::parser::ScriptParser::compute_script_hash(&output.lock);
                        let e = per_addr.entry(lock).or_default();
                        e.0 += i64::from_str_radix(output.capacity.trim_start_matches("0x"), 16)
                            .unwrap();
                        e.2 = true;
                    }
                    if !is_cellbase {
                        for input in &tx.inputs {
                            let prev_hash =
                                crate::rpc::parse_hex_to_bytes(&input.previous_output.tx_hash);
                            let prev_index = usize::from_str_radix(
                                input.previous_output.index.trim_start_matches("0x"),
                                16,
                            )
                            .unwrap();
                            let (lock, capacity) = outputs_by_outpoint
                                .get(&(prev_hash, prev_index))
                                .expect("fixture input must be a fixture output")
                                .clone();
                            let e = per_addr.entry(lock).or_default();
                            e.1 += capacity;
                            e.3 = true;
                        }
                    }
                    // Tags from CF_TX_ACTIONS, which the write path records
                    // independently of the addr_txs row. Cellbase has no such row
                    // by design and carries exactly TAG_CELLBASE here.
                    let actions = store
                        .get_tx_actions(block_number, tx_index, &tx_hash)
                        .unwrap();
                    for (lock, (out_cap, in_cap, has_out, has_in)) in per_addr {
                        let tags = match &actions {
                            Some(actions) => {
                                actions
                                    .participants
                                    .iter()
                                    .find(|p| p.id.as_bytes() == lock.as_slice())
                                    .expect("every touched lock is a participant")
                                    .tags
                            }
                            None => ckbadger_store::types::TAG_CELLBASE,
                        };
                        expected.insert(
                            (
                                <[u8; 32]>::try_from(lock.as_slice()).unwrap(),
                                block_number,
                                tx_index,
                            ),
                            ckbadger_store::types::AddrTxValue::new(
                                out_cap - in_cap,
                                has_in,
                                has_out,
                                tags,
                            ),
                        );
                    }
                }
            }

            let (actual, by_prefix) = live_rows(&store);
            assert_eq!(
                actual, expected,
                "participant-derived rows must equal the legacy cell derivation"
            );
            assert!(
                by_prefix.is_empty(),
                "no production detector names participants in Phase 1a: {by_prefix:?}"
            );
        }

        #[tokio::test]
        async fn bulk_and_live_produce_identical_participant_rows_for_the_same_block() {
            let blocks = parity_blocks();

            let live_store = {
                let _guard = crate::db::writer::activities::test_detector_override::install(
                    naming_detectors,
                );
                let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                let indexer = indexer_for_live_write_test(store.clone());
                for b in &blocks {
                    write_live_block(&indexer, b.clone()).await.unwrap();
                }
                store
            };
            let (live_by_lock, live_by_prefix) = live_rows(&live_store);

            let snapshot = {
                let _guard = crate::db::writer::activities::test_detector_override::install(
                    naming_detectors,
                );
                materialize_bulk_artifacts_for_test(&blocks).expect("bulk build must succeed")
            };

            assert_eq!(live_by_lock, snapshot.addr_txs, "CF_ADDR_TXS must match");
            assert_eq!(
                live_by_prefix, snapshot.addr_txs_by_prefix,
                "CF_ADDR_TXS_BY_PREFIX must match"
            );
            assert_eq!(
                live_store
                    .get_addr_prefix_stats(&NAMED_PREFIX)
                    .unwrap()
                    .unwrap(),
                *snapshot.addr_prefix_stats.get(&NAMED_PREFIX).unwrap(),
                "prefix counters must match"
            );
        }
    }

    /// W2: `.bit` ActionData names persisted as `dotbit:*` protocol actions,
    /// identically by live sync and bulk build, through the real write paths.
    mod dotbit_protocol_actions_parity {
        use super::live_dao_fee::{
            block, cellbase_tx, indexer_for_live_write_test, lock_script, lock_script_b,
            write_live_block, FUNDING_CAPACITY,
        };
        use super::*;
        use crate::parser::dotbit::fixtures::{account_cell_data, das_action_witness};
        use crate::rpc::{CellInput, CellOutput, OutPoint, Script, TransactionView};
        use crate::sync::materialize_bulk_artifacts_for_test;

        const AR: u64 = 10_000_000_000_000_000;
        const ACCOUNT_CAPACITY: u64 = 1000_00000000;
        /// valar.bit (`0x2d2ed79a…90e9`) and the neighbour recycled beside it.
        const VALAR: [u8; 20] = [
            0x2d, 0x2e, 0xd7, 0x9a, 0x32, 0xf0, 0x78, 0xc5, 0x11, 0x10, 0x87, 0x65, 0xa3, 0x84,
            0xa1, 0x83, 0xe1, 0x49, 0x90, 0xe9,
        ];
        const NEIGHBOUR: [u8; 20] = [
            0x2d, 0x30, 0x36, 0x4d, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9,
        ];

        fn account_type() -> Script {
            Script {
                code_hash: crate::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID.to_string(),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            }
        }

        fn account_output(lock: Script) -> CellOutput {
            CellOutput {
                capacity: format!("0x{ACCOUNT_CAPACITY:x}"),
                lock,
                type_: Some(account_type()),
            }
        }

        fn input(tx_byte: u8, index: u32) -> CellInput {
            CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: format!("0x{}", hex::encode([tx_byte; 32])),
                    index: format!("0x{index:x}"),
                },
            }
        }

        fn das_tx(
            hash_byte: u8,
            action: &str,
            inputs: Vec<CellInput>,
            outputs: Vec<(CellOutput, [u8; 20], u64)>,
        ) -> TransactionView {
            TransactionView {
                hash: format!("0x{}", hex::encode([hash_byte; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs,
                outputs_data: outputs
                    .iter()
                    .map(|(_, id, expiry)| account_cell_data(*id, [0xFF; 20], *expiry))
                    .collect(),
                outputs: outputs.into_iter().map(|(output, _, _)| output).collect(),
                witnesses: vec![das_action_witness(action)],
            }
        }

        /// valar.bit's history in five DAS transactions: registered beside a
        /// neighbour, renewed, its records edited, transferred, then its
        /// neighbour recycled — which rewrites valar's cell without being
        /// about valar.
        fn dotbit_blocks() -> Vec<BlockResponseWithCycles> {
            vec![
                block(100, AR, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                block(
                    101,
                    AR,
                    vec![
                        cellbase_tx(0xc1, 100_000_000),
                        das_tx(
                            0xb1,
                            "confirm_proposal",
                            vec![input(0xc0, 0)],
                            vec![
                                (account_output(lock_script()), VALAR, 1_000),
                                (account_output(lock_script_b()), NEIGHBOUR, 1_000),
                            ],
                        ),
                    ],
                ),
                block(
                    102,
                    AR,
                    vec![
                        cellbase_tx(0xc2, 100_000_000),
                        das_tx(
                            0xb2,
                            "renew_account",
                            vec![input(0xb1, 0)],
                            vec![(account_output(lock_script()), VALAR, 2_000)],
                        ),
                        das_tx(
                            0xb3,
                            "edit_records",
                            vec![input(0xb2, 0)],
                            vec![(account_output(lock_script()), VALAR, 2_000)],
                        ),
                    ],
                ),
                block(
                    103,
                    AR,
                    vec![
                        cellbase_tx(0xc3, 100_000_000),
                        das_tx(
                            0xb4,
                            "transfer_account",
                            vec![input(0xb3, 0)],
                            vec![(account_output(lock_script_b()), VALAR, 2_000)],
                        ),
                        das_tx(
                            0xb5,
                            "recycle_expired_account",
                            vec![input(0xb4, 0), input(0xb1, 1)],
                            vec![(account_output(lock_script_b()), VALAR, 2_000)],
                        ),
                    ],
                ),
            ]
        }

        /// `(protocol, action, metadata)` of every protocol action, per tx.
        type ActionRows = BTreeMap<Vec<u8>, Vec<(String, String, serde_json::Value)>>;

        fn rows_of(
            actions: &ckbadger_store::types::TxActions,
        ) -> Vec<(String, String, serde_json::Value)> {
            actions
                .protocol_actions
                .iter()
                .map(|a| {
                    (
                        a.protocol.clone(),
                        a.action.clone(),
                        a.metadata_value().unwrap(),
                    )
                })
                .collect()
        }

        fn expected() -> ActionRows {
            let id =
                |id: [u8; 20]| serde_json::json!({ "accountId": format!("0x{}", hex::encode(id)) });
            let row = |action: &str, account: [u8; 20]| {
                ("dotbit".to_string(), action.to_string(), id(account))
            };
            BTreeMap::from([
                (
                    vec![0xb1; 32],
                    vec![
                        row("confirm_proposal", VALAR),
                        row("confirm_proposal", NEIGHBOUR),
                    ],
                ),
                (vec![0xb2; 32], vec![row("renew_account", VALAR)]),
                (vec![0xb3; 32], vec![row("edit_records", VALAR)]),
                (vec![0xb4; 32], vec![row("transfer_account", VALAR)]),
                (
                    vec![0xb5; 32],
                    vec![row("recycle_expired_account", NEIGHBOUR)],
                ),
            ])
        }

        #[tokio::test]
        async fn live_and_bulk_persist_identical_dotbit_protocol_actions() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = dotbit_blocks();

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            let indexer = indexer_for_live_write_test(store.clone());
            for b in &blocks {
                write_live_block(&indexer, b.clone()).await.unwrap();
            }
            let mut live: ActionRows = BTreeMap::new();
            for (tx_hash, _) in expected() {
                let (block_num, tx_idx) = store.get_tx_location(&tx_hash).unwrap().unwrap();
                let actions = store
                    .get_tx_actions(block_num, tx_idx, &tx_hash)
                    .unwrap()
                    .expect("live TxActions row");
                live.insert(tx_hash, rows_of(&actions));
            }

            let snapshot =
                materialize_bulk_artifacts_for_test(&blocks).expect("bulk build must succeed");
            // `tx_actions_map` is keyed by the raw CF_TX_ACTIONS key.
            let bulk_by_hash: HashMap<Vec<u8>, &ckbadger_store::types::TxActions> = snapshot
                .tx_actions_map
                .values()
                .map(|actions| (actions.tx_hash.clone(), actions))
                .collect();
            let bulk: ActionRows = expected()
                .into_keys()
                .map(|tx_hash| {
                    let actions = bulk_by_hash.get(&tx_hash).expect("bulk TxActions row");
                    (tx_hash, rows_of(actions))
                })
                .collect();

            assert_eq!(live, expected(), "live dotbit protocol actions");
            assert_eq!(
                bulk, live,
                "bulk and live must persist identical protocol actions"
            );
            // Every `.bit` transaction now carries an Identity bucket row.
            for tx_hash in expected().into_keys() {
                let actions = bulk_by_hash[&tx_hash];
                assert_eq!(
                    ckbadger_store::classify_global_bucket(actions),
                    Some(ckbadger_store::GlobalBucket::Identity),
                    "tx 0x{}",
                    hex::encode(&tx_hash)
                );
            }
        }

        /// `recycle_expired_account` consumes the expired neighbour and
        /// valar's cell and creates valar's cell again: the `.bit` collection
        /// feed row needs both account sets of the transaction (removed =
        /// consumed − created = the neighbour, a Recycle). The object loop's
        /// create path replaced the entry its consume path had started for
        /// the same transaction, dropping the consumed accounts, so live
        /// wrote no Recycle row and its `.bit` collection days differed from
        /// bulk build's (lane B record, bug fixes found in B-3).
        #[tokio::test]
        async fn live_dotbit_feed_keeps_the_consumed_accounts_of_a_tx_that_also_creates_one() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = dotbit_blocks();

            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            let indexer = indexer_for_live_write_test(store.clone());
            for b in &blocks {
                write_live_block(&indexer, b.clone()).await.unwrap();
            }

            let feed: BTreeMap<Vec<u8>, Vec<ckbadger_store::types::AssetAction>> = store
                .list_identity_collection_activities(&DOTBIT_SENTINEL_COLLECTION, 100, None, None)
                .unwrap()
                .into_iter()
                .map(|(_, _, entry)| (entry.tx_hash, entry.actions))
                .collect();
            assert_eq!(
                feed.get(&vec![0xb5; 32]),
                Some(&vec![ckbadger_store::types::AssetAction::Recycle]),
                "the recycle keeps its consumed accounts: {feed:?}"
            );

            let dotbit_days = |rows: Vec<(Vec<u8>, Vec<u8>)>| -> Vec<(Vec<u8>, Vec<u8>)> {
                rows.into_iter()
                    .filter(|(key, _)| key.starts_with(&DOTBIT_SENTINEL_COLLECTION))
                    .collect()
            };
            let live_days: Vec<(Vec<u8>, Vec<u8>)> = store
                .iterator_cf(
                    store.cf_collection_activity_daily(),
                    rocksdb::IteratorMode::Start,
                )
                .map(|row| {
                    let (key, value) = row.unwrap();
                    (key.to_vec(), value.to_vec())
                })
                .collect();
            let bulk =
                materialize_bulk_artifacts_for_test(&blocks).expect("bulk build must succeed");
            let bulk_days = dotbit_days(bulk.collection_activity_daily);
            assert!(!bulk_days.is_empty(), "the fixture writes `.bit` days");
            assert_eq!(
                dotbit_days(live_days),
                bulk_days,
                "live and bulk `.bit` collection days"
            );
        }

        /// J15: `ACTIVITY_DAILY` / `ACTIVITY_HOURLY` rows are byte-identical
        /// from bulk build and from the live writer (one block per batch, and
        /// one multi-block batch), and every bucket open at the tip has the
        /// same `ACTIVITY_*_ADDR_ROW` address rows (C-3: bulk drops a bucket's
        /// addresses when it seals; live keeps them until the coverage floor
        /// leaves the bucket, which these four blocks never move) — over
        /// blocks across
        /// UTC+8 hour boundaries — one with a raw timestamp behind its chain
        /// time — with cellbase, `Lock` and prefix-only (`LockPrefix`)
        /// participants, `.bit` transactions (`dotbit:*` counters) and plain
        /// transfers.
        #[tokio::test]
        async fn bulk_and_live_write_identical_activity_bucket_rows() {
            use ckbadger_store::keys::stats_prefix::{
                ACTIVITY_DAILY, ACTIVITY_DAILY_ADDR_ROW, ACTIVITY_HOURLY, ACTIVITY_HOURLY_ADDR_ROW,
            };
            use ckbadger_store::keys::ActivityBucketKind;
            let _guard = crate::db::writer::activities::test_detector_override::install(
                super::live_dao_fee::naming_detectors,
            );
            let at = |mut block: BlockResponseWithCycles, raw_ms: u64| {
                block.block.header.timestamp = format!("0x{raw_ms:x}");
                block
            };
            // 2023-11-15 UTC+8: 06:59:50, 06:59:40 (raw behind; chain time
            // stays 06:59:50), 07:00:05, 08:00:05.
            let blocks = vec![
                at(
                    block(100, AR, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                    1_700_002_790_000,
                ),
                at(
                    block(
                        101,
                        AR,
                        vec![
                            cellbase_tx(0xc1, 200_00000000),
                            das_tx(
                                0xb1,
                                "confirm_proposal",
                                vec![input(0xc0, 0)],
                                vec![
                                    (account_output(lock_script()), VALAR, 1_000),
                                    (account_output(lock_script_b()), NEIGHBOUR, 1_000),
                                ],
                            ),
                        ],
                    ),
                    1_700_002_780_000,
                ),
                at(
                    block(
                        102,
                        AR,
                        vec![
                            cellbase_tx(0xc2, 200_00000000),
                            das_tx(
                                0xb4,
                                "transfer_account",
                                vec![input(0xb1, 0)],
                                vec![(account_output(lock_script_b()), VALAR, 1_000)],
                            ),
                            super::live_dao_fee::transfer_tx(
                                0xd1,
                                0xc1,
                                199_00000000,
                                super::live_dao_fee::lock_script_c(),
                            ),
                        ],
                    ),
                    1_700_002_805_000,
                ),
                at(
                    block(
                        103,
                        AR,
                        vec![
                            cellbase_tx(0xc3, 100_000_000),
                            super::live_dao_fee::transfer_tx(
                                0xd2,
                                0xc2,
                                199_00000000,
                                lock_script_b(),
                            ),
                        ],
                    ),
                    1_700_006_405_000,
                ),
            ];
            let activity_rows = |rows: Vec<(Vec<u8>, Vec<u8>)>| -> Vec<(Vec<u8>, Vec<u8>)> {
                rows.into_iter()
                    .filter(|(key, _)| {
                        matches!(
                            key.first().copied(),
                            Some(
                                ACTIVITY_DAILY
                                    | ACTIVITY_HOURLY
                                    | ACTIVITY_DAILY_ADDR_ROW
                                    | ACTIVITY_HOURLY_ADDR_ROW
                            )
                        )
                    })
                    .collect()
            };
            // The bucket stats rows, byte for byte.
            let bucket_rows = |rows: &[(Vec<u8>, Vec<u8>)]| -> Vec<(Vec<u8>, Vec<u8>)> {
                rows.iter()
                    .filter(|(key, _)| matches!(key[0], ACTIVITY_DAILY | ACTIVITY_HOURLY))
                    .cloned()
                    .collect()
            };
            // The tip's chain time (block 103's), and the buckets open there.
            let tip_chain_time = 1_700_006_405_000;
            // Every bucket's unique addresses from its rows; with `open_only`,
            // only the buckets open at the tip.
            type BucketSets =
                std::collections::BTreeMap<(u8, Vec<u8>), std::collections::BTreeSet<[u8; 32]>>;
            let bucket_sets = |rows: &[(Vec<u8>, Vec<u8>)], open_only: bool| -> BucketSets {
                let mut sets = BucketSets::new();
                for (key, value) in rows {
                    let kind = match key[0] {
                        ACTIVITY_DAILY_ADDR_ROW => ActivityBucketKind::Daily,
                        ACTIVITY_HOURLY_ADDR_ROW => ActivityBucketKind::Hourly,
                        _ => continue,
                    };
                    let bucket = key[1..1 + kind.bucket_len()].to_vec();
                    if open_only
                        && bucket.as_slice() < kind.bucket_label(tip_chain_time).unwrap().as_bytes()
                    {
                        continue;
                    }
                    let label = String::from_utf8(bucket.clone()).unwrap();
                    assert!(value.is_empty(), "address rows are empty");
                    assert!(sets
                        .entry((kind.stats_prefix(), bucket))
                        .or_default()
                        .insert(kind.decode_addr_row_key(&label, key).unwrap()));
                }
                sets
            };
            let count_prefix = |rows: &[(Vec<u8>, Vec<u8>)], prefixes: [u8; 2]| {
                rows.iter()
                    .filter(|(key, _)| prefixes.contains(&key[0]))
                    .count()
            };
            let live_rows = |store: &CkbadgerStore| {
                activity_rows(
                    store
                        .iterator_cf(
                            store.cf(ckbadger_store::store::CF_STATS_CHAIN),
                            rocksdb::IteratorMode::Start,
                        )
                        .map(|row| {
                            let (key, value) = row.unwrap();
                            (key.to_vec(), value.to_vec())
                        })
                        .collect(),
                )
            };

            let bulk = activity_rows(
                materialize_bulk_artifacts_for_test(&blocks)
                    .expect("bulk build must succeed")
                    .stats_dao_rows
                    .into_iter()
                    .filter(|(cf, _, _)| *cf == ckbadger_store::store::CF_STATS_CHAIN)
                    .map(|(_, key, value)| (key, value))
                    .collect(),
            );
            let open_live = || {
                let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                let indexer = indexer_for_live_write_test(store.clone());
                (store, indexer)
            };
            let (single, single_indexer) = open_live();
            for b in &blocks {
                super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                    &single_indexer,
                    vec![b.clone()],
                )
                .await
                .expect("live single block");
            }
            let (multi, multi_indexer) = open_live();
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &multi_indexer,
                blocks.clone(),
            )
            .await
            .expect("live multi-block batch");

            // The fixture exercises what it claims: one day, three hours,
            // the `.bit` counters and the hours' address sets.
            let day = ckbadger_common::stats_bucket::stats_date_key(1_700_002_790_000).unwrap();
            let daily = ckbadger_store::types::DailyActivityStats::decode(
                &day,
                &bulk
                    .iter()
                    .find(|(key, _)| {
                        *key == ckbadger_store::keys::encode_stats_key(
                            ACTIVITY_DAILY,
                            day.as_bytes(),
                        )
                    })
                    .expect("bulk daily row")
                    .1,
            )
            .unwrap();
            assert_eq!(daily.protocol_action_counts["dotbit:confirm_proposal"], 2);
            assert_eq!(daily.protocol_action_counts["dotbit:transfer_account"], 1);
            assert_eq!(daily.coinbase_count, 4);
            let hourly_rows = bulk
                .iter()
                .filter(|(key, _)| key[0] == ACTIVITY_HOURLY)
                .count();
            assert_eq!(hourly_rows, 3, "hours 06, 07, 08");
            let hour_08 = ActivityBucketKind::Hourly
                .bucket_label(tip_chain_time)
                .unwrap()
                .into_bytes();
            let bulk_sets = bucket_sets(&bulk, false);
            assert_eq!(
                bulk_sets.keys().cloned().collect::<Vec<_>>(),
                vec![
                    (ACTIVITY_DAILY, day.clone().into_bytes()),
                    (ACTIVITY_HOURLY, hour_08),
                ],
                "bulk keeps the address rows of the day and hour open at the tip only: \
                 hours 06 and 07 sealed"
            );
            assert!(count_prefix(&bulk, [ACTIVITY_DAILY_ADDR_ROW, ACTIVITY_HOURLY_ADDR_ROW]) > 0);
            for (live, shape) in [
                (live_rows(&single), "single-block live"),
                (live_rows(&multi), "multi-block live"),
            ] {
                assert_eq!(
                    single_rows_eq(&bucket_rows(&live), &bucket_rows(&bulk)),
                    Ok(()),
                    "bulk vs {shape}"
                );
                assert_eq!(
                    bucket_sets(&live, true),
                    bulk_sets,
                    "address rows of the buckets open at the tip, bulk vs {shape}"
                );
                assert_eq!(
                    bucket_sets(&live, false).len(),
                    4,
                    "live keeps every bucket's rows: the day and hours 06, 07, 08 ({shape})"
                );
            }
        }

        /// `Ok` when the two row lists are equal, else the first differing key.
        fn single_rows_eq(
            actual: &[(Vec<u8>, Vec<u8>)],
            expected: &[(Vec<u8>, Vec<u8>)],
        ) -> Result<(), String> {
            for (a, e) in actual.iter().zip(expected) {
                if a != e {
                    return Err(format!(
                        "first difference: actual key 0x{} ({} bytes) vs expected key 0x{} ({} bytes)",
                        hex::encode(&a.0),
                        a.1.len(),
                        hex::encode(&e.0),
                        e.1.len()
                    ));
                }
            }
            if actual.len() != expected.len() {
                return Err(format!(
                    "row count: actual {} vs expected {}",
                    actual.len(),
                    expected.len()
                ));
            }
            Ok(())
        }
    }

    mod script_binding_parity {
        use super::live_dao_fee::{
            block, cellbase_tx, indexer_for_live_write_test, lock_script, AR_DEPOSIT,
        };
        use super::*;
        use crate::parser::ScriptParser;
        use crate::rpc::{CellInput, CellOutput, OutPoint, Script, TransactionView};

        fn typed_script(code_hash: String, arg: u8) -> Script {
            Script {
                code_hash,
                hash_type: "type".to_string(),
                args: format!("0x{}", hex::encode([arg; 32])),
            }
        }

        fn input(tx_byte: u8, index: u32) -> CellInput {
            CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: format!("0x{}", hex::encode([tx_byte; 32])),
                    index: format!("0x{index:x}"),
                },
            }
        }

        fn output(capacity: u64, lock: Script, type_: Option<Script>) -> CellOutput {
            CellOutput {
                capacity: format!("0x{capacity:x}"),
                lock,
                type_,
            }
        }

        fn tx(
            hash_byte: u8,
            inputs: Vec<CellInput>,
            outputs: Vec<CellOutput>,
            data: Vec<String>,
        ) -> TransactionView {
            let mut tx = cellbase_tx(hash_byte, 100_00000000);
            tx.inputs = inputs;
            tx.outputs = outputs;
            tx.outputs_data = data;
            tx.witnesses = vec!["0x".to_string()];
            tx
        }

        fn blocks() -> (Vec<BlockResponseWithCycles>, Vec<u8>, Vec<u8>, Vec<u8>) {
            let type_id_hash =
                format!("0x{}", hex::encode(ckbadger_store::keys::TYPE_ID_CODE_HASH));
            let id_a = typed_script(type_id_hash.clone(), 0xa1);
            let id_a_reference = ScriptParser::compute_script_hash(&id_a);
            let id_b = typed_script(type_id_hash, 0xb1);
            let generic = typed_script(format!("0x{}", hex::encode([0x42; 32])), 0xc1);
            let generic_reference = ScriptParser::compute_script_hash(&generic);
            let xudt = typed_script(crate::parser::udt::XUDT_CODE_HASH_TYPE.to_string(), 0xd1);
            let xudt_reference = ScriptParser::compute_script_hash(&xudt);
            let generic_user_lock = Script {
                code_hash: format!("0x{}", hex::encode(&generic_reference)),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            };
            let mut elf_amount = [0u8; 16];
            elf_amount[..4].copy_from_slice(b"\x7fELF");
            let create = tx(
                0xa1,
                vec![input(0x90, 0)],
                vec![
                    output(800_00000000, lock_script(), Some(id_a.clone())),
                    output(800_00000000, lock_script(), Some(id_b)),
                    output(800_00000000, lock_script(), Some(generic)),
                    output(800_00000000, lock_script(), Some(xudt)),
                    output(1700_00000000, lock_script(), None),
                ],
                vec![
                    "0x7f454c4601".to_string(),
                    "0x7f454c4602".to_string(),
                    "0x7f454c4603".to_string(),
                    format!("0x{}", hex::encode(elf_amount)),
                    "0x".to_string(),
                ],
            );
            let upgrade = tx(
                0xa2,
                vec![input(0xa1, 0), input(0xa1, 4)],
                vec![
                    output(700_00000000, lock_script(), Some(id_a)),
                    output(700_00000000, generic_user_lock, None),
                    output(900_00000000, lock_script(), None),
                ],
                vec![
                    "0x7f454c4604".to_string(),
                    "0x".to_string(),
                    "0x".to_string(),
                ],
            );
            let consume = tx(
                0xa3,
                vec![input(0xa2, 0)],
                vec![output(600_00000000, lock_script(), None)],
                vec!["0x".to_string()],
            );
            (
                vec![
                    block(100, AR_DEPOSIT, vec![cellbase_tx(0x90, 5000_00000000)]),
                    block(
                        101,
                        AR_DEPOSIT,
                        vec![cellbase_tx(0x91, 100_00000000), create],
                    ),
                    block(
                        102,
                        AR_DEPOSIT,
                        vec![cellbase_tx(0x92, 100_00000000), upgrade],
                    ),
                    block(
                        103,
                        AR_DEPOSIT,
                        vec![cellbase_tx(0x93, 100_00000000), consume],
                    ),
                ],
                id_a_reference,
                generic_reference,
                xudt_reference,
            )
        }

        #[tokio::test]
        async fn bulk_and_live_script_binding_rows_match_across_five_deployment_cases() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let (blocks, id_a_reference, generic_reference, xudt_reference) = blocks();
            let family_id = "family/parity-type-id";
            let old_version_hash = ScriptParser::compute_data_hash(b"\x7fELF\x01");
            let version = ckbadger_store::ScriptVersionInfo {
                version_hash: old_version_hash.to_vec(),
                family_id: Some(family_id.to_string()),
                name: Some("Parity TYPE_ID".to_string()),
                registered_references: vec![(id_a_reference.clone(), 1)],
                ..Default::default()
            };
            let family = ckbadger_store::ScriptFamilyInfo {
                family_id: family_id.to_string(),
                name: "Parity TYPE_ID".to_string(),
                ..Default::default()
            };
            let bulk =
                crate::sync::bulk_build::materialize_bulk_artifacts_with_script_label_for_test(
                    &blocks,
                    &old_version_hash,
                    &version,
                    family_id,
                    &family,
                )
                .unwrap();

            let dir = tempfile::tempdir().unwrap();
            let live = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            live.set_secondary_epoch_reward(61_369_863_013_698).unwrap();
            live.put_script_version(&old_version_hash, &version)
                .unwrap();
            live.put_script_family_direct(family_id, &family).unwrap();
            live.put_script_version_by_family_direct(family_id, &old_version_hash)
                .unwrap();
            // The label index row label import writes beside the version
            // (the bulk seed writes the same rows).
            live.insert_script_version_by_label("Parity TYPE_ID", &old_version_hash)
                .unwrap();
            let indexer = indexer_for_live_write_test(live.clone());
            // The parser stage always hands the writer its token-daily
            // contributions; a mint's supply facts fold into them.
            for block in blocks {
                super::live_dao_fee::write_live_blocks_with_parser_token_daily(
                    &indexer,
                    vec![block],
                )
                .await
                .unwrap();
            }
            let live_rows =
                crate::sync::bulk_build::collect_script_binding_rows_for_test(live.as_ref())
                    .unwrap();
            // Case 4 is independent of the TYPE_ID upgrade/retirement and xUDT
            // cases: the generic deployment remains live throughout the fixture.
            assert!(live
                .get_cf(
                    live.cf_live_cells(),
                    &ckbadger_store::keys::encode_outpoint(&[0xa1; 32], 2)
                )
                .unwrap()
                .is_some());
            let generic_key = (
                ckbadger_store::CF_SCRIPT_REFERENCE_TO_VERSION,
                ckbadger_store::keys::encode_script_reference_key(1, &generic_reference).to_vec(),
            );
            assert!(
                !bulk.script_binding_rows.contains_key(&generic_key),
                "case 4: a live generic ELF deployment must remain unbound in bulk"
            );
            assert!(
                !live_rows.contains_key(&generic_key),
                "case 4: a live generic ELF deployment must remain unbound in live sync"
            );
            assert_eq!(live_rows, bulk.script_binding_rows);
            for cf in [
                ckbadger_store::CF_SCRIPT_REFERENCE_TO_VERSION,
                ckbadger_store::CF_SCRIPT_VERSIONS,
                ckbadger_store::CF_SCRIPT_VERSIONS_BY_FAMILY,
                ckbadger_store::CF_SCRIPT_FAMILIES,
            ] {
                assert!(
                    live_rows.keys().any(|(row_cf, _)| *row_cf == cf),
                    "{cf} is unexercised"
                );
            }
            let upgraded_hash = ScriptParser::compute_data_hash(b"\x7fELF\x04");
            assert_eq!(
                live.get_script_version(&upgraded_hash)
                    .unwrap()
                    .unwrap()
                    .family_id
                    .as_deref(),
                Some(family_id),
                "TYPE_ID upgrade must inherit the registered family"
            );
            for reference in [generic_reference, xudt_reference] {
                assert!(live
                    .get_script_reference_version_hash(1, &reference)
                    .unwrap()
                    .is_none());
            }
            assert_eq!(
                live.iterator_cf(live.cf_cells(), rocksdb::IteratorMode::Start)
                    .count(),
                bulk.cell_payloads.len(),
                "live and bulk append-only cell payload counts must agree"
            );
        }

        /// The lead's ruling, both sync paths (lane rd/api-lock-names): a
        /// generic (non Type ID) type reference is counted in a family by the
        /// binaries its live code cells hold. Block 101 deploys a registered
        /// family's binary under a generic type script and locks a cell by
        /// that reference; block 102, in the second chain only, consumes the
        /// code cell. Bulk finalize and the live per-block rollup write the
        /// same script rows, the user cell counted in the family while the
        /// code is live and in none once it is gone.
        #[tokio::test]
        async fn bulk_and_live_count_a_generic_type_reference_by_its_live_code_cells() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let family_id = "family/parity-generic";
            let binary = ScriptParser::compute_data_hash(b"\x7fELF\x05");
            let version = ckbadger_store::ScriptVersionInfo {
                version_hash: binary.to_vec(),
                family_id: Some(family_id.to_string()),
                name: Some("Parity Generic".to_string()),
                registered_references: vec![(binary.to_vec(), 2)],
                ..Default::default()
            };
            let family = ckbadger_store::ScriptFamilyInfo {
                family_id: family_id.to_string(),
                name: "Parity Generic".to_string(),
                ..Default::default()
            };
            let deployment = typed_script(format!("0x{}", hex::encode([0x43; 32])), 0xe1);
            let reference = ScriptParser::compute_script_hash(&deployment);
            let user_lock = Script {
                code_hash: format!("0x{}", hex::encode(&reference)),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            };
            let deploy = tx(
                0xb1,
                vec![input(0x90, 0)],
                vec![
                    output(800_00000000, lock_script(), Some(deployment)),
                    output(700_00000000, user_lock, None),
                    output(3000_00000000, lock_script(), None),
                ],
                vec![
                    "0x7f454c4605".to_string(),
                    "0x".to_string(),
                    "0x".to_string(),
                ],
            );
            let retire = tx(
                0xb2,
                vec![input(0xb1, 0)],
                vec![output(790_00000000, lock_script(), None)],
                vec!["0x".to_string()],
            );
            let mut chain = vec![
                block(100, AR_DEPOSIT, vec![cellbase_tx(0x90, 5000_00000000)]),
                block(
                    101,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0x91, 100_00000000), deploy],
                ),
            ];
            let mut retired = chain.clone();
            retired.push(block(
                102,
                AR_DEPOSIT,
                vec![cellbase_tx(0x92, 100_00000000), retire],
            ));
            chain.push(block(
                102,
                AR_DEPOSIT,
                vec![cellbase_tx(0x92, 100_00000000)],
            ));

            for (blocks, counted, case) in [
                (chain, 1, "the code live: the user cell in the family"),
                (retired, 0, "the code consumed: in no family"),
            ] {
                let bulk =
                    crate::sync::bulk_build::materialize_bulk_artifacts_with_script_label_for_test(
                        &blocks, &binary, &version, family_id, &family,
                    )
                    .unwrap();
                let dir = tempfile::tempdir().unwrap();
                let live = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
                live.set_secondary_epoch_reward(61_369_863_013_698).unwrap();
                live.put_script_version(&binary, &version).unwrap();
                live.put_script_family_direct(family_id, &family).unwrap();
                live.put_script_version_by_family_direct(family_id, &binary)
                    .unwrap();
                live.insert_script_version_by_label("Parity Generic", &binary)
                    .unwrap();
                let indexer = indexer_for_live_write_test(live.clone());
                for block in blocks {
                    super::live_dao_fee::write_live_blocks_with_parser_token_daily(
                        &indexer,
                        vec![block],
                    )
                    .await
                    .unwrap();
                }
                let live_rows =
                    crate::sync::bulk_build::collect_script_binding_rows_for_test(live.as_ref())
                        .unwrap();
                assert_eq!(live_rows, bulk.script_binding_rows, "{case}");
                let family_key = (
                    ckbadger_store::CF_SCRIPT_FAMILIES,
                    family_id.as_bytes().to_vec(),
                );
                for (rows, path) in [(&live_rows, "live"), (&bulk.script_binding_rows, "bulk")] {
                    let row: ckbadger_store::ScriptFamilyInfo = bincode::deserialize(
                        rows.get(&family_key)
                            .unwrap_or_else(|| panic!("{path}: no family row ({case})")),
                    )
                    .unwrap();
                    assert_eq!(row.live_cells_count, counted, "{path}: {case}");
                }
            }
        }
    }

    mod live_token_binding {
        use super::live_dao_fee::{block, cellbase_tx, indexer_for_live_write_test, lock_script};
        use super::*;
        use crate::parser::udt::XUDT_CODE_HASH_TYPE;
        use crate::parser::ScriptParser;
        use crate::rpc::{CellInput, CellOutput, OutPoint, Script, TransactionView};
        use crate::sync::materialize_bulk_artifacts_for_test;
        use ckbadger_store::types::TokenInfo;

        const AR: u64 = 10_000_000_000_000_000;
        const FUNDING_CAPACITY: u64 = 3000_00000000;
        const CELL_CAPACITY: u64 = 200_00000000;
        const TOKEN_AMOUNT: u128 = 1_000_000;

        /// Real mainnet Unique Cell payload from the RGB++ Protocol issuance
        /// (tx 0xd088a12852664145773257eb1467cb0feca0d1d478968ce90b7f29bce24e2a4a):
        /// decimal 8, name "RGB++ Protocol", symbol "RGB++".
        const RGBPP_UNIQUE_CELL_DATA_HEX: &str = "080e5247422b2b2050726f746f636f6c055247422b2b";

        fn lock_script_b() -> Script {
            Script {
                args: format!("0x{}", "02".repeat(20)),
                ..lock_script()
            }
        }

        /// xUDT type script whose args are a plain 32-byte owner lock hash (no
        /// extension flags) — the RGB++-style issuance shape the co-occurrence
        /// rule exists for.
        fn xudt_type_script(owner_byte: u8) -> Script {
            Script {
                code_hash: XUDT_CODE_HASH_TYPE.to_string(),
                hash_type: "type".to_string(),
                args: format!("0x{}", format!("{owner_byte:02x}").repeat(32)),
            }
        }

        /// The Unique Cell by its registered pair (the mainnet binary by
        /// data1; resync fix round S1, re-pinned from `type`, which runs no
        /// Unique Cell).
        fn unique_type_script() -> Script {
            Script {
                code_hash: crate::sync::token_helpers::UNIQUE_CELL_CODE_HASH_MAINNET.to_string(),
                hash_type: "data1".to_string(),
                args: format!("0x{}", "9a".repeat(20)),
            }
        }

        fn token_type_hash(owner_byte: u8) -> Vec<u8> {
            ScriptParser::compute_script_hash(&xudt_type_script(owner_byte))
        }

        fn amount_data(amount: u128) -> String {
            format!("0x{}", hex::encode(amount.to_le_bytes()))
        }

        fn outpoint(tx_hash_byte: u8, index: u32) -> OutPoint {
            OutPoint {
                tx_hash: format!("0x{}", hex::encode([tx_hash_byte; 32])),
                index: format!("0x{index:x}"),
            }
        }

        fn input(tx_hash_byte: u8, index: u32) -> CellInput {
            CellInput {
                since: "0x0".to_string(),
                previous_output: outpoint(tx_hash_byte, index),
            }
        }

        fn output(capacity: u64, lock: Script, type_: Option<Script>) -> CellOutput {
            CellOutput {
                capacity: format!("0x{capacity:x}"),
                lock,
                type_,
            }
        }

        /// Block 100 funds the fixture; block 101 issues token A (owner byte
        /// 0xa1) with no Unique Cell, so its stored metadata stays empty.
        fn issuance_blocks() -> Vec<BlockResponseWithCycles> {
            let block_100 = block(100, AR, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]);

            let issue_tx = TransactionView {
                hash: format!("0x{}", hex::encode([0xe1; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xc0, 0)],
                outputs: vec![
                    output(CELL_CAPACITY, lock_script(), Some(xudt_type_script(0xa1))),
                    output(FUNDING_CAPACITY - CELL_CAPACITY, lock_script(), None),
                ],
                outputs_data: vec![amount_data(TOKEN_AMOUNT), "0x".to_string()],
                witnesses: vec!["0x".to_string()],
            };
            let block_101 = block(101, AR, vec![cellbase_tx(0xc1, 500_00000000), issue_tx]);

            vec![block_100, block_101]
        }

        /// Block 102: a plain transfer of the already-issued token A that also
        /// creates a Unique Cell carrying somebody else's token info. The
        /// token's type is present on an input created in an earlier batch, so
        /// this is NOT an issuance and nothing may be bound.
        fn cross_batch_transfer_block() -> BlockResponseWithCycles {
            let transfer_tx = TransactionView {
                hash: format!("0x{}", hex::encode([0xe2; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                // in[0]: token A cell (block 101), in[1]: change cell (block 101)
                inputs: vec![input(0xe1, 0), input(0xe1, 1)],
                outputs: vec![
                    output(CELL_CAPACITY, lock_script(), Some(unique_type_script())),
                    // token A moves to a different lock so the transfer nets out
                    // non-zero and the token row is rewritten in this batch.
                    output(CELL_CAPACITY, lock_script_b(), Some(xudt_type_script(0xa1))),
                    output(FUNDING_CAPACITY - 3 * CELL_CAPACITY, lock_script(), None),
                ],
                outputs_data: vec![
                    format!("0x{RGBPP_UNIQUE_CELL_DATA_HEX}"),
                    amount_data(TOKEN_AMOUNT),
                    "0x".to_string(),
                ],
                witnesses: vec!["0x".to_string()],
            };
            block(102, AR, vec![cellbase_tx(0xc2, 500_00000000), transfer_tx])
        }

        /// Block 102 variant: a genuine issuance of a *new* token B alongside
        /// the Unique Cell. Both sync paths must bind the metadata here.
        fn real_issuance_block() -> BlockResponseWithCycles {
            let issue_tx = TransactionView {
                hash: format!("0x{}", hex::encode([0xe3; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xe1, 1)],
                outputs: vec![
                    output(CELL_CAPACITY, lock_script(), Some(unique_type_script())),
                    output(CELL_CAPACITY, lock_script_b(), Some(xudt_type_script(0xb2))),
                    output(FUNDING_CAPACITY - 4 * CELL_CAPACITY, lock_script(), None),
                ],
                outputs_data: vec![
                    format!("0x{RGBPP_UNIQUE_CELL_DATA_HEX}"),
                    amount_data(TOKEN_AMOUNT),
                    "0x".to_string(),
                ],
                witnesses: vec!["0x".to_string()],
            };
            block(102, AR, vec![cellbase_tx(0xc2, 500_00000000), issue_tx])
        }

        async fn write_blocks_live(blocks: &[BlockResponseWithCycles]) -> Arc<CkbadgerStore> {
            let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
            // Real consensus secondary_epoch_reward; the live write path needs
            // it for the per-block miner secondary split.
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            let indexer = indexer_for_live_write_test(store.clone());
            // The parser stage always hands the writer its token-daily
            // contributions; a mint's supply facts fold into them.
            for block in blocks {
                super::live_dao_fee::write_live_blocks_with_parser_token_daily(
                    &indexer,
                    vec![block.clone()],
                )
                .await
                .unwrap();
            }
            store
        }

        fn assert_same_token_metadata(live: &TokenInfo, bulk: &TokenInfo, label: &str) {
            assert_eq!(live.name, bulk.name, "{label}: token name must match");
            assert_eq!(live.symbol, bulk.symbol, "{label}: token symbol must match");
            assert_eq!(
                live.decimals, bulk.decimals,
                "{label}: token decimals must match"
            );
            assert_eq!(
                live.max_supply, bulk.max_supply,
                "{label}: token max supply must match"
            );
            assert_eq!(
                live.standard, bulk.standard,
                "{label}: token standard must match"
            );
        }

        /// Regression: a Unique Cell created in the same transaction as an
        /// ordinary transfer of a token issued in an EARLIER batch must not be
        /// treated as that token's issuance info. The live path used to screen
        /// only inputs created inside the current batch, so the token's own
        /// input was invisible and the transfer looked like a single-type mint.
        #[tokio::test]
        async fn live_write_path_does_not_bind_unique_info_to_previously_issued_token() {
            let mut blocks = issuance_blocks();
            blocks.push(cross_batch_transfer_block());
            let store = write_blocks_live(&blocks).await;

            let token = store
                .get_token(&token_type_hash(0xa1))
                .expect("token lookup must not fail")
                .expect("issued token must be indexed");

            assert_eq!(
                token.name, None,
                "a transfer that co-creates a Unique Cell must not adopt its name"
            );
            assert_eq!(
                token.symbol, None,
                "a transfer that co-creates a Unique Cell must not adopt its symbol"
            );
            assert_eq!(
                token.decimals, None,
                "a transfer that co-creates a Unique Cell must not adopt its decimals"
            );
        }

        /// Live and bulk must persist bit-identical token metadata for the same
        /// blocks — here the cross-batch transfer that only bulk classified
        /// correctly before the fix.
        #[tokio::test]
        async fn live_and_bulk_agree_on_metadata_for_cross_batch_transfer() {
            let mut blocks = issuance_blocks();
            blocks.push(cross_batch_transfer_block());
            let store = write_blocks_live(&blocks).await;

            let type_hash = token_type_hash(0xa1);
            let live = store
                .get_token(&type_hash)
                .expect("token lookup must not fail")
                .expect("issued token must be indexed on the live path");
            let bulk_snapshot =
                materialize_bulk_artifacts_for_test(&blocks).expect("bulk build must succeed");
            let bulk = bulk_snapshot
                .core
                .token_state
                .tokens
                .get(&type_hash)
                .expect("issued token must be indexed on the bulk path");

            assert_same_token_metadata(&live, bulk, "cross-batch transfer");
        }

        /// The same equivalence assertion for a real single-type issuance: both
        /// paths must bind the Unique Cell's metadata.
        #[tokio::test]
        async fn live_and_bulk_agree_on_metadata_for_real_issuance() {
            let mut blocks = issuance_blocks();
            blocks.push(real_issuance_block());
            let store = write_blocks_live(&blocks).await;

            let type_hash = token_type_hash(0xb2);
            let live = store
                .get_token(&type_hash)
                .expect("token lookup must not fail")
                .expect("newly issued token must be indexed on the live path");
            let bulk_snapshot =
                materialize_bulk_artifacts_for_test(&blocks).expect("bulk build must succeed");
            let bulk = bulk_snapshot
                .core
                .token_state
                .tokens
                .get(&type_hash)
                .expect("newly issued token must be indexed on the bulk path");

            assert_same_token_metadata(&live, bulk, "real issuance");
            assert_eq!(
                live.name.as_deref(),
                Some("RGB++ Protocol"),
                "a genuine single-type issuance must still adopt the Unique Cell name"
            );
            assert_eq!(live.symbol.as_deref(), Some("RGB++"));
            assert_eq!(live.decimals, Some(8));
        }

        // ── J4: token metadata rollback ─────────────────────────────────────
        //
        // A shallow rollback must leave a token exactly as a store that never
        // saw the orphaned blocks: its row (metadata, existence, transfer
        // count) and its transfer counter. Every test compares against such a
        // reference store, written live through the surviving blocks only.

        const TOKEN_MAX_SUPPLY: u128 = 2_100_000_000_000_000;
        const EXT_OWNER: u8 = 0xa7;
        /// The extension args make the token cell occupy 227 CKB.
        const EXT_CELL_CAPACITY: u64 = 300_00000000;

        /// Molecule table (and dynvec — same layout): total size, one offset
        /// per item, then the items.
        fn molecule_table(items: &[Vec<u8>]) -> Vec<u8> {
            let header = 4 + 4 * items.len();
            let total = header + items.iter().map(Vec::len).sum::<usize>();
            let mut out = u32::try_from(total).unwrap().to_le_bytes().to_vec();
            let mut offset = header;
            for item in items {
                out.extend_from_slice(&u32::try_from(offset).unwrap().to_le_bytes());
                offset += item.len();
            }
            for item in items {
                out.extend_from_slice(item);
            }
            out
        }

        /// xUDT type script carrying its extension scripts in its args (flags
        /// 0x1); the one extension names the fixture's Unique Cell
        /// (`unique_type_script()` args). That is the cryptographic binding,
        /// which also names a token issued earlier.
        fn xudt_ext_type_script() -> Script {
            let unique_args = [0x9au8; 20];
            // Molecule `Bytes`: the header is the content length.
            let mut args_bytes = u32::try_from(unique_args.len())
                .unwrap()
                .to_le_bytes()
                .to_vec();
            args_bytes.extend_from_slice(&unique_args);
            let extension = molecule_table(&[vec![0xcc; 32], vec![1], args_bytes]);
            let mut args = vec![EXT_OWNER; 32];
            args.extend_from_slice(&1u32.to_le_bytes());
            args.extend_from_slice(&molecule_table(&[extension]));
            Script {
                code_hash: XUDT_CODE_HASH_TYPE.to_string(),
                hash_type: "type".to_string(),
                args: format!("0x{}", hex::encode(args)),
            }
        }

        fn ext_type_hash() -> Vec<u8> {
            ScriptParser::compute_script_hash(&xudt_ext_type_script())
        }

        /// The RGB++ Unique Cell payload plus a total-supply tag, so the
        /// binding block also sets `max_supply`.
        fn unique_data_with_supply() -> String {
            let mut data = hex::decode(RGBPP_UNIQUE_CELL_DATA_HEX).unwrap();
            data.extend_from_slice(&1u32.to_le_bytes());
            data.extend_from_slice(&16u32.to_le_bytes());
            data.extend_from_slice(&TOKEN_MAX_SUPPLY.to_le_bytes());
            format!("0x{}", hex::encode(data))
        }

        fn funding_block() -> BlockResponseWithCycles {
            block(100, AR, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)])
        }

        /// Block 101 issues the extension token with no Unique Cell: the row
        /// is created unnamed.
        fn ext_issuance_block() -> BlockResponseWithCycles {
            let issue_tx = TransactionView {
                hash: format!("0x{}", hex::encode([0xe1; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xc0, 0)],
                outputs: vec![
                    output(
                        EXT_CELL_CAPACITY,
                        lock_script(),
                        Some(xudt_ext_type_script()),
                    ),
                    output(FUNDING_CAPACITY - EXT_CELL_CAPACITY, lock_script(), None),
                ],
                outputs_data: vec![amount_data(TOKEN_AMOUNT), "0x".to_string()],
                witnesses: vec!["0x".to_string()],
            };
            block(101, AR, vec![cellbase_tx(0xc1, 500_00000000), issue_tx])
        }

        /// Block 102 moves the token to lock B and creates the Unique Cell its
        /// extension names: name, symbol, decimals, max supply, source and the
        /// bound chain values all change here.
        fn ext_naming_block() -> BlockResponseWithCycles {
            let tx = TransactionView {
                hash: format!("0x{}", hex::encode([0xe2; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xe1, 0), input(0xe1, 1)],
                outputs: vec![
                    output(CELL_CAPACITY, lock_script(), Some(unique_type_script())),
                    output(
                        EXT_CELL_CAPACITY,
                        lock_script_b(),
                        Some(xudt_ext_type_script()),
                    ),
                    output(
                        FUNDING_CAPACITY - 2 * EXT_CELL_CAPACITY - CELL_CAPACITY,
                        lock_script(),
                        None,
                    ),
                ],
                outputs_data: vec![
                    unique_data_with_supply(),
                    amount_data(TOKEN_AMOUNT),
                    "0x".to_string(),
                ],
                witnesses: vec!["0x".to_string()],
            };
            block(102, AR, vec![cellbase_tx(0xc2, 500_00000000), tx])
        }

        /// Block 102 alternative: a plain transfer of the token to lock B.
        fn ext_plain_transfer_block() -> BlockResponseWithCycles {
            let tx = TransactionView {
                hash: format!("0x{}", hex::encode([0xe2; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xe1, 0), input(0xe1, 1)],
                outputs: vec![
                    output(
                        EXT_CELL_CAPACITY,
                        lock_script_b(),
                        Some(xudt_ext_type_script()),
                    ),
                    output(
                        FUNDING_CAPACITY - 2 * EXT_CELL_CAPACITY,
                        lock_script(),
                        None,
                    ),
                ],
                outputs_data: vec![amount_data(TOKEN_AMOUNT), "0x".to_string()],
                witnesses: vec!["0x".to_string()],
            };
            block(102, AR, vec![cellbase_tx(0xc2, 500_00000000), tx])
        }

        /// The curated label of the extension token, as a metadata entry.
        fn ext_label() -> crate::label_import::TokenMetadata {
            let script = xudt_ext_type_script();
            crate::label_import::TokenMetadata {
                name: "Label X".to_string(),
                symbol: "LBX".to_string(),
                decimals: 6,
                standard: "xudt".to_string(),
                icon: Some("https://example.invalid/lbx.png".to_string()),
                description: None,
                disabled: false,
                mainnet: Some(crate::label_import::TokenDeployment {
                    code_hash: script.code_hash,
                    hash_type: script.hash_type,
                    args: script.args,
                }),
                testnet: None,
            }
        }

        /// Write each inner vec as ONE live batch on a store where label
        /// import ran first when `labelled` (the order every indexer start
        /// takes).
        async fn write_batches_live_after_label_import(
            batches: &[Vec<BlockResponseWithCycles>],
            labelled: bool,
        ) -> Arc<CkbadgerStore> {
            let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            super::live_dao_fee::seed_pre_parent_header(store.as_ref());
            if labelled {
                import_ext_label(store.as_ref());
            }
            let indexer = indexer_for_live_write_test(store.clone());
            for batch in batches {
                super::live_dao_fee::write_live_blocks_with_parser_token_daily(
                    &indexer,
                    batch.clone(),
                )
                .await
                .unwrap();
            }
            store
        }

        fn import_ext_label(store: &CkbadgerStore) {
            let result = crate::label_import::import_all(
                store,
                "mainnet",
                std::slice::from_ref(&ext_label()),
                &[],
            )
            .unwrap();
            assert!(result.errors.is_empty(), "{:?}", result.errors);
        }

        /// resync fix round 2, B (logic SHOULD-2, the tests reader's smallest
        /// test): a labelled token bound by its xUDT extension. Its row is the
        /// chain's whether the label exists or not; label import run again
        /// (every indexer start) changes no byte of it; a rollback of the
        /// naming block leaves the row a store synced to that block holds.
        /// It used to flip at every restart (creation: label, then the chain
        /// over it; import: the label over the merged row).
        #[tokio::test]
        async fn a_label_re_import_and_a_rollback_leave_an_extension_bound_row_as_the_chain_made_it(
        ) {
            let blocks = [
                vec![funding_block()],
                vec![ext_issuance_block()],
                vec![ext_naming_block()],
            ];
            let tokens = |store: &CkbadgerStore| {
                crate::sync::bulk_build::collect_token_raw_rows(store)
                    .unwrap()
                    .tokens
                    .get(&ext_type_hash())
                    .cloned()
            };
            let labelled = write_batches_live_after_label_import(&blocks, true).await;
            let unlabelled = write_batches_live_after_label_import(&blocks, false).await;
            let made = tokens(&labelled).expect("the row");
            assert_eq!(
                Some(&made),
                tokens(&unlabelled).as_ref(),
                "the label is no part of it"
            );

            import_ext_label(&labelled);
            assert_eq!(
                tokens(&labelled),
                Some(made),
                "label import again changes nothing"
            );

            labelled.rollback_to_block(101).unwrap();
            let reference = write_batches_live_after_label_import(&blocks[..2], true).await;
            assert_eq!(
                tokens(&labelled),
                tokens(&reference),
                "the row of block 101"
            );
        }

        /// What label import writes for the extension token before the
        /// first block is indexed.
        fn labelled_ext_row() -> TokenInfo {
            let script = xudt_ext_type_script();
            let mut row = TokenInfo {
                type_code_hash: hex::decode(script.code_hash.trim_start_matches("0x")).unwrap(),
                hash_type: 1,
                type_args: hex::decode(script.args.trim_start_matches("0x")).unwrap(),
                standard: "xudt".to_string(),
                name: None,
                symbol: None,
                decimals: None,
                max_supply: None,
                first_seen_block: 0,
                icon_url: None,
                description: None,
                transfers_count: 0,
                metadata_source: None,
                chain_metadata: None,
            };
            row.apply_label("Label X".to_string(), "LBX".to_string(), 6);
            row
        }

        /// Write each inner vec as ONE live batch, on a store seeded with the
        /// rows a rollback reads (the pre-parent header, script info) and,
        /// optionally, a label-imported token row.
        async fn write_batches_live(
            batches: &[Vec<BlockResponseWithCycles>],
            label_row: Option<(Vec<u8>, TokenInfo)>,
        ) -> Arc<CkbadgerStore> {
            let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            super::live_dao_fee::seed_pre_parent_header(store.as_ref());
            if let Some((type_hash, row)) = label_row {
                store.put_token_direct(&type_hash, &row).unwrap();
            }
            let indexer = indexer_for_live_write_test(store.clone());
            for batch in batches {
                super::live_dao_fee::write_live_blocks_with_parser_token_daily(
                    &indexer,
                    batch.clone(),
                )
                .await
                .unwrap();
            }
            store
        }

        fn rollback_to(store: &CkbadgerStore, fork_point: i64) {
            store.rollback_to_block(fork_point).unwrap();
        }

        /// The token row and its `CF_STATS_TOKEN` transfer counter, as stored.
        fn token_state(
            store: &CkbadgerStore,
            type_hash: &[u8],
        ) -> (Option<TokenInfo>, Option<Vec<u8>>) {
            (
                store.get_token(type_hash).unwrap(),
                store
                    .get_cf(
                        store.cf_stats_token(),
                        &ckbadger_store::keys::encode_token_transfers_key(type_hash),
                    )
                    .unwrap(),
            )
        }

        /// The block journal's `CF_TOKENS` entries of `block`.
        fn token_journal_entries(store: &CkbadgerStore, block: i64) -> Vec<Option<Vec<u8>>> {
            store
                .journal_entries(block)
                .unwrap()
                .into_iter()
                .filter(|entry| entry.cf == ckbadger_store::CF_TOKENS)
                .map(|entry| entry.previous)
                .collect()
        }

        /// D-1: with the molecule `Bytes` header read as the content length,
        /// the xUDT extension binding (flags 0x1) fires on the real layout, and
        /// live and bulk store the same metadata for it — the binding's name,
        /// symbol, decimals, source and chain values, and the max supply its
        /// Unique Cell carries.
        #[tokio::test]
        async fn live_and_bulk_agree_on_extension_bound_metadata_and_max_supply() {
            let blocks = vec![funding_block(), ext_issuance_block(), ext_naming_block()];
            // the row on every path and batching, byte-equal (resync/final: it read live a block
            // per batch alone, then compared bulk field by field below)
            let live = token_row_on_every_path(&blocks, &ext_type_hash()).await;
            assert_eq!(live.name.as_deref(), Some("RGB++ Protocol"));
            assert_eq!(live.max_supply, Some(TOKEN_MAX_SUPPLY));
            assert_eq!(
                live.chain_metadata.as_ref().map(|chain| chain.binding),
                Some(ckbadger_store::types::OnchainInfoBinding::XudtExtension)
            );

            let bulk_snapshot =
                materialize_bulk_artifacts_for_test(&blocks).expect("bulk build must succeed");
            let bulk = bulk_snapshot
                .core
                .token_state
                .tokens
                .get(&ext_type_hash())
                .expect("the token must be indexed on the bulk path");

            assert_same_token_metadata(&live, bulk, "extension binding");
            assert_eq!(live.metadata_source, bulk.metadata_source);
            assert_eq!(live.chain_metadata, bulk.chain_metadata);
        }

        /// Lane "token row and delta order", round 2 (1): what the live
        /// writer hands a new token's row beside its first cell, in a batch
        /// where another token moves. One transaction of 101 creates the
        /// Unique Cell the extension token names (name, symbol, decimals and
        /// a total supply), the extension token's first cell, holding ZERO
        /// (no transfer of it), and 1,000,000 units of a plain xUDT (the
        /// other token's mint: the batch has a transfer). The new token's
        /// row carries the on-chain metadata and the max-supply claim of its
        /// own first block, the same bytes on the bulk sync and on the live
        /// path (a block a batch, and in one batch): every zero-first fixture
        /// so far left those fields `None`.
        #[tokio::test]
        async fn a_new_tokens_claim_and_metadata_of_its_first_block_reach_its_row_beside_another_tokens_transfer(
        ) {
            let tx = TransactionView {
                hash: format!("0x{}", hex::encode([0xe1; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xc0, 0)],
                outputs: vec![
                    output(CELL_CAPACITY, lock_script(), Some(unique_type_script())),
                    output(
                        EXT_CELL_CAPACITY,
                        lock_script(),
                        Some(xudt_ext_type_script()),
                    ),
                    output(CELL_CAPACITY, lock_script_b(), Some(xudt_type_script(0xb7))),
                    output(
                        FUNDING_CAPACITY - EXT_CELL_CAPACITY - 2 * CELL_CAPACITY,
                        lock_script(),
                        None,
                    ),
                ],
                outputs_data: vec![
                    unique_data_with_supply(),
                    amount_data(0),
                    amount_data(TOKEN_AMOUNT),
                    "0x".to_string(),
                ],
                witnesses: vec!["0x".to_string()],
            };
            let blocks = vec![
                funding_block(),
                block(101, AR, vec![cellbase_tx(0xc1, 500_00000000), tx]),
            ];

            // Byte-equal on the bulk sync and on both ways of cutting the
            // live batches (`token_row_on_every_path`), and by name:
            let row = token_row_on_every_path(&blocks, &ext_type_hash()).await;
            assert_eq!((row.first_seen_block, row.transfers_count), (101, 0));
            assert_eq!(row.name.as_deref(), Some("RGB++ Protocol"));
            assert_eq!(row.symbol.as_deref(), Some("RGB++"));
            assert_eq!(row.decimals, Some(8));
            assert_eq!(row.max_supply, Some(TOKEN_MAX_SUPPLY));
            assert_eq!(
                row.metadata_source,
                Some(ckbadger_store::types::TokenMetadataSource::Chain)
            );
            let chain = row
                .chain_metadata
                .as_ref()
                .expect("the row keeps what the chain bound");
            assert_eq!(
                chain.binding,
                ckbadger_store::types::OnchainInfoBinding::XudtExtension
            );

            // The other token moved in that batch: its row counts its mint.
            let other = token_row_on_every_path(&blocks, &token_type_hash(0xb7)).await;
            assert_eq!((other.first_seen_block, other.transfers_count), (101, 1));
            assert_eq!(other.name, None, "no Unique Cell names the other token");
        }

        /// Block 102 of the two chains below: it consumes the extension
        /// token's cell of 101 and creates it again for the SAME lock with
        /// the same amount (no net movement, no transfer of the token),
        /// creates the Unique Cell the token's extension names, with a total
        /// supply or without one, and mints 1,000,000 units of a plain xUDT
        /// to lock B (another token moves: the batch has a transfer).
        fn ext_naming_block_without_a_movement(unique_data: String) -> BlockResponseWithCycles {
            let tx = TransactionView {
                hash: format!("0x{}", hex::encode([0xe2; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xe1, 0), input(0xe1, 1)],
                outputs: vec![
                    output(CELL_CAPACITY, lock_script(), Some(unique_type_script())),
                    output(
                        EXT_CELL_CAPACITY,
                        lock_script(),
                        Some(xudt_ext_type_script()),
                    ),
                    output(CELL_CAPACITY, lock_script_b(), Some(xudt_type_script(0xb7))),
                    output(
                        FUNDING_CAPACITY - EXT_CELL_CAPACITY - 2 * CELL_CAPACITY,
                        lock_script(),
                        None,
                    ),
                ],
                outputs_data: vec![
                    unique_data,
                    amount_data(TOKEN_AMOUNT),
                    amount_data(TOKEN_AMOUNT),
                    "0x".to_string(),
                ],
                witnesses: vec!["0x".to_string()],
            };
            block(102, AR, vec![cellbase_tx(0xc2, 500_00000000), tx])
        }

        /// Lane "token row and delta order", round 2 (5): what the chain
        /// says of a token that HAS its row reaches the row whether or not
        /// the token itself moves in the batch, and whatever other token
        /// does. Token T is issued in 101 (its row: unnamed). 102
        /// creates the Unique Cell T's extension names, with no net movement
        /// of T, in a block where another token moves. The bulk sync writes
        /// the cell's name, symbol and decimals into T's row. The live
        /// writer visited a stored row only for a transfer of its own token
        /// or a max-supply claim, and handed a claimed row no metadata: with
        /// a total supply in the Unique Cell, T's row took the max supply
        /// and not the name of the same cell; without one, T was not visited
        /// at all. (With no transfer in the batch it took both.)
        async fn assert_a_unique_cell_names_a_stored_token_beside_another_tokens_transfer(
            unique_data: String,
            max_supply: Option<u128>,
        ) {
            let blocks = vec![
                funding_block(),
                ext_issuance_block(),
                ext_naming_block_without_a_movement(unique_data),
            ];
            // byte-equal on the bulk sync and on both ways of cutting the
            // live batches, and by name:
            let row = token_row_on_every_path(&blocks, &ext_type_hash()).await;
            assert_eq!((row.first_seen_block, row.transfers_count), (101, 1));
            assert_eq!(row.name.as_deref(), Some("RGB++ Protocol"));
            assert_eq!(row.symbol.as_deref(), Some("RGB++"));
            assert_eq!(row.decimals, Some(8));
            assert_eq!(row.max_supply, max_supply);
            assert_eq!(
                row.metadata_source,
                Some(ckbadger_store::types::TokenMetadataSource::Chain)
            );
            assert_eq!(
                row.chain_metadata.as_ref().map(|chain| chain.binding),
                Some(ckbadger_store::types::OnchainInfoBinding::XudtExtension)
            );
        }

        /// The Unique Cell states a total supply: the live row took the max
        /// supply and not the name of the same cell.
        #[tokio::test]
        async fn a_unique_cell_with_a_supply_names_a_stored_token_whatever_else_moves_in_its_block()
        {
            assert_a_unique_cell_names_a_stored_token_beside_another_tokens_transfer(
                unique_data_with_supply(),
                Some(TOKEN_MAX_SUPPLY),
            )
            .await;
        }

        /// The Unique Cell states no total supply (the mainnet payload): the
        /// live writer did not visit the token's row at all.
        #[tokio::test]
        async fn a_unique_cell_without_a_supply_names_a_stored_token_whatever_else_moves_in_its_block(
        ) {
            assert_a_unique_cell_names_a_stored_token_beside_another_tokens_transfer(
                format!("0x{RGBPP_UNIQUE_CELL_DATA_HEX}"),
                None,
            )
            .await;
        }

        /// Lane "token row and delta order", round 3 (the independent
        /// reader's finding 2): on-chain metadata ALONE opens the token
        /// writer. Token T has its row (101, where another xUDT's cell
        /// holding zero is created too). The only token activity of 102 is
        /// consuming that zero cell: a zero net is no transfer, nothing with
        /// an amount is created, and there is no claim. The same transaction
        /// creates a Unique Cell without a total supply and a cell of T too
        /// short for an amount whose extension names it: T is bound. The
        /// bulk sync names T. The live stage collected the binding and then
        /// called the writer only for a transfer, a claim or a first cell, so
        /// T stayed unnamed. (With 101 and 102 in one batch the batch has
        /// first cells and T was named.)
        #[tokio::test]
        async fn a_unique_cell_names_a_stored_token_in_a_batch_whose_only_token_activity_is_a_consumed_zero_cell(
        ) {
            let issue = TransactionView {
                hash: format!("0x{}", hex::encode([0xe1; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input(0xc0, 0)],
                outputs: vec![
                    output(
                        EXT_CELL_CAPACITY,
                        lock_script(),
                        Some(xudt_ext_type_script()),
                    ),
                    output(CELL_CAPACITY, lock_script(), Some(xudt_type_script(0xb7))),
                    output(
                        FUNDING_CAPACITY - EXT_CELL_CAPACITY - CELL_CAPACITY,
                        lock_script(),
                        None,
                    ),
                ],
                outputs_data: vec![amount_data(TOKEN_AMOUNT), amount_data(0), "0x".to_string()],
                witnesses: vec!["0x".to_string()],
            };
            let name = TransactionView {
                hash: format!("0x{}", hex::encode([0xe2; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                // the other token's zero cell, and the change
                inputs: vec![input(0xe1, 1), input(0xe1, 2)],
                outputs: vec![
                    output(CELL_CAPACITY, lock_script(), Some(unique_type_script())),
                    output(
                        EXT_CELL_CAPACITY,
                        lock_script(),
                        Some(xudt_ext_type_script()),
                    ),
                    output(
                        FUNDING_CAPACITY - 2 * EXT_CELL_CAPACITY - CELL_CAPACITY,
                        lock_script(),
                        None,
                    ),
                ],
                outputs_data: vec![
                    // no total supply: no claim
                    format!("0x{RGBPP_UNIQUE_CELL_DATA_HEX}"),
                    // 8 bytes: a cell of T that carries no amount
                    "0x0102030405060708".to_string(),
                    "0x".to_string(),
                ],
                witnesses: vec!["0x".to_string()],
            };
            let blocks = vec![
                funding_block(),
                block(101, AR, vec![cellbase_tx(0xc1, 500_00000000), issue]),
                block(102, AR, vec![cellbase_tx(0xc2, 500_00000000), name]),
            ];
            // byte-equal on the bulk sync and on both ways of cutting the
            // live batches, and by name:
            let row = token_row_on_every_path(&blocks, &ext_type_hash()).await;
            assert_eq!((row.first_seen_block, row.transfers_count), (101, 1));
            assert_eq!(row.name.as_deref(), Some("RGB++ Protocol"));
            assert_eq!(row.symbol.as_deref(), Some("RGB++"));
            assert_eq!(row.decimals, Some(8));
            assert_eq!(row.max_supply, None);
            assert_eq!(
                row.metadata_source,
                Some(ckbadger_store::types::TokenMetadataSource::Chain)
            );
            assert_eq!(
                row.chain_metadata.as_ref().map(|chain| chain.binding),
                Some(ckbadger_store::types::OnchainInfoBinding::XudtExtension)
            );
        }

        // ── Lane "token metadata one rule": a token's on-chain metadata is a
        //    function of the chain, not of where a live batch is cut ──────────

        /// A Unique Cell's data: its decimals, its name and its symbol
        /// (either may be empty) and no total supply, so the cell makes no
        /// max-supply claim.
        fn unique_data_of(decimals: u8, name: &str, symbol: &str) -> String {
            let mut data = vec![decimals, u8::try_from(name.len()).unwrap()];
            data.extend_from_slice(name.as_bytes());
            data.push(u8::try_from(symbol.len()).unwrap());
            data.extend_from_slice(symbol.as_bytes());
            format!("0x{}", hex::encode(data))
        }

        /// A Unique Cell that no extension of these fixtures names: the pair
        /// of [`unique_type_script`] under other args (the extension token's
        /// extension names the args `9a…`).
        fn other_unique_type_script(args_byte: u8) -> Script {
            assert_ne!(args_byte, 0x9a, "the extension token names these args");
            Script {
                args: format!("0x{}", format!("{args_byte:02x}").repeat(20)),
                ..unique_type_script()
            }
        }

        fn unique_cell(script: Script, data: String) -> (CellOutput, String) {
            (output(CELL_CAPACITY, lock_script(), Some(script)), data)
        }

        /// A cell of the extension token ([`xudt_ext_type_script`], whose
        /// extension names the Unique Cell of args `9a…`) with `data`.
        fn ext_token_cell(lock: Script, data: String) -> (CellOutput, String) {
            (
                output(EXT_CELL_CAPACITY, lock, Some(xudt_ext_type_script())),
                data,
            )
        }

        /// A cell of a plain xUDT (no extension) holding `amount`.
        fn plain_token_cell(owner_byte: u8, lock: Script, amount: u128) -> (CellOutput, String) {
            (
                output(CELL_CAPACITY, lock, Some(xudt_type_script(owner_byte))),
                amount_data(amount),
            )
        }

        fn change_cell(capacity: u64) -> (CellOutput, String) {
            (output(capacity, lock_script(), None), "0x".to_string())
        }

        /// What a `tokens` row says of its token's on-chain metadata: its
        /// name, symbol, decimals, the source and the binding it keeps.
        type ChainFields = (
            Option<String>,
            Option<String>,
            Option<i32>,
            Option<ckbadger_store::types::TokenMetadataSource>,
            Option<ckbadger_store::types::ChainTokenMetadata>,
        );

        fn chain_fields(row: &TokenInfo) -> ChainFields {
            (
                row.name.clone(),
                row.symbol.clone(),
                row.decimals,
                row.metadata_source,
                row.chain_metadata.clone(),
            )
        }

        /// The fields of a row bound to ONE binding, whole: the binding's
        /// name and symbol (`None` where the Unique Cell's is empty) and its
        /// decimals, the source chain, and the binding itself.
        fn bound_whole(
            name: Option<&str>,
            symbol: Option<&str>,
            decimals: u8,
            binding: ckbadger_store::types::OnchainInfoBinding,
        ) -> ChainFields {
            (
                name.map(str::to_string),
                symbol.map(str::to_string),
                Some(i32::from(decimals)),
                Some(ckbadger_store::types::TokenMetadataSource::Chain),
                Some(ckbadger_store::types::ChainTokenMetadata {
                    name: name.map(str::to_string),
                    symbol: symbol.map(str::to_string),
                    decimals,
                    binding,
                }),
            )
        }

        /// The `tokens` row of `type_hash` (`None`: the token has no row) as
        /// the chain `blocks` gives it on THREE ways: the bulk sync, the live
        /// path a block a batch, and the live path with every block after
        /// the funding block in ONE batch. The three are one row (all of its
        /// fields; the report states the three), and each live store is the
        /// bulk sync's as the parity harness compares
        /// (`token_daily_parity`'s: every token column family, the activity
        /// rows, the cell payloads). A row holds the chain's values only:
        /// its name, symbol and decimals are its one binding's.
        async fn token_row_on_three_ways(
            what: &str,
            blocks: &[BlockResponseWithCycles],
            type_hash: &[u8],
        ) -> Option<TokenInfo> {
            let bulk_snapshot =
                materialize_bulk_artifacts_for_test(blocks).expect("bulk build must succeed");
            let bulk = bulk_snapshot
                .core
                .token_state
                .tokens
                .get(type_hash)
                .cloned();
            let a_block_a_batch = write_batches_live(&per_block(blocks), None).await;
            let in_one_batch =
                write_batches_live(&[blocks[..1].to_vec(), blocks[1..].to_vec()], None).await;
            let row = |store: &CkbadgerStore| store.get_token(type_hash).unwrap();
            assert_eq!(
                (row(&a_block_a_batch), row(&in_one_batch)),
                (bulk.clone(), bulk.clone()),
                "{what}: the token's row on the live path a block a batch and on the live path \
                 in one batch (left) is the bulk sync's (right, twice)"
            );
            if let Some(row) = &bulk {
                let (name, symbol, decimals, source, chain) = chain_fields(row);
                let of_the_binding = chain.as_ref().map(|chain| {
                    (
                        chain.name.clone(),
                        chain.symbol.clone(),
                        Some(i32::from(chain.decimals)),
                    )
                });
                assert_eq!(
                    (
                        (name, symbol, decimals) == of_the_binding.unwrap_or((None, None, None)),
                        source,
                    ),
                    (
                        true,
                        chain
                            .is_some()
                            .then_some(ckbadger_store::types::TokenMetadataSource::Chain)
                    ),
                    "{what}: a stored row holds its one binding's values and no other: {row:?}"
                );
            }
            for (cut, live) in [
                ("a block a batch", &a_block_a_batch),
                ("in one batch", &in_one_batch),
            ] {
                // panics with the column family that differs
                let _ = (
                    cut,
                    super::token_daily_parity::assert_both_paths_wrote_alike(&bulk_snapshot, live),
                );
            }
            bulk
        }

        /// The chain of test 3a: 101 issues the extension token to lock A
        /// with the Unique Cell its extension names, which says
        /// `first`; 102 moves the token to lock B, consumes that Unique Cell
        /// and creates it again saying `second` (a Type ID continues through
        /// one input and one output of its script; whether the Unique Cell's
        /// own script lets its data change is not known from here, and the
        /// rule must not depend on it).
        fn two_extension_bindings(
            first: (u8, &str, &str),
            second: (u8, &str, &str),
        ) -> Vec<BlockResponseWithCycles> {
            let issue = d3_tx(
                0xe1,
                vec![input(0xc0, 0)],
                vec![
                    unique_cell(
                        unique_type_script(),
                        unique_data_of(first.0, first.1, first.2),
                    ),
                    ext_token_cell(lock_script(), amount_data(TOKEN_AMOUNT)),
                    change_cell(FUNDING_CAPACITY - CELL_CAPACITY - EXT_CELL_CAPACITY),
                ],
                vec!["0x".to_string()],
            );
            let rename = d3_tx(
                0xe2,
                vec![input(0xe1, 0), input(0xe1, 1), input(0xe1, 2)],
                vec![
                    unique_cell(
                        unique_type_script(),
                        unique_data_of(second.0, second.1, second.2),
                    ),
                    ext_token_cell(lock_script_b(), amount_data(TOKEN_AMOUNT)),
                    change_cell(FUNDING_CAPACITY - CELL_CAPACITY - EXT_CELL_CAPACITY),
                ],
                vec!["0x".to_string()],
            );
            vec![funding_block(), d3_block(101, issue), d3_block(102, rename)]
        }

        /// Sentence 1, test 3a: an extension binding with a name, then one
        /// with an EMPTY name. The token's metadata is its last extension
        /// binding's, whole: no name. The live path merged field by field (an
        /// extension binding replaced only the fields it states), so with the
        /// two blocks in separate batches the first binding's name stayed in
        /// the row beside the second binding's symbol and decimals; in one
        /// batch, and on the bulk sync, the row had no name.
        #[tokio::test]
        async fn an_extension_binding_with_an_empty_name_leaves_no_name_of_an_earlier_one() {
            let blocks = two_extension_bindings((8, "First Name", "FST"), (6, "", "SND"));
            let row = token_row_on_three_ways(
                "an extension binding with a name, then one with an empty name",
                &blocks,
                &ext_type_hash(),
            )
            .await
            .expect("the extension token has its row");
            assert_eq!(row.first_seen_block, 101);
            assert_eq!(
                chain_fields(&row),
                bound_whole(
                    None,
                    Some("SND"),
                    6,
                    ckbadger_store::types::OnchainInfoBinding::XudtExtension
                ),
                "the later extension binding's values, whole"
            );
        }

        /// Sentence 1, test 3b: an extension binding with an EMPTY name
        /// (101), then a co-occurrence with a name (102: the token is minted
        /// again, its type on no input, beside a Unique Cell its extension
        /// does not name). The token's metadata is its extension binding's,
        /// whole: no name. A co-occurrence filled what an earlier binding
        /// left empty on the live path, so with the blocks in separate
        /// batches the row took the co-occurrence's name.
        #[tokio::test]
        async fn a_co_occurrence_fills_no_field_an_extension_binding_left_empty() {
            let issue = d3_tx(
                0xe1,
                vec![input(0xc0, 0)],
                vec![
                    unique_cell(unique_type_script(), unique_data_of(8, "", "EXT")),
                    ext_token_cell(lock_script(), amount_data(TOKEN_AMOUNT)),
                    change_cell(FUNDING_CAPACITY - CELL_CAPACITY - EXT_CELL_CAPACITY),
                ],
                vec!["0x".to_string()],
            );
            let mint_again = d3_tx(
                0xe2,
                vec![input(0xe1, 2)],
                vec![
                    unique_cell(
                        other_unique_type_script(0x9b),
                        unique_data_of(6, "Cooc Name", "COOC"),
                    ),
                    ext_token_cell(lock_script_b(), amount_data(TOKEN_AMOUNT)),
                    change_cell(FUNDING_CAPACITY - 2 * CELL_CAPACITY - 2 * EXT_CELL_CAPACITY),
                ],
                vec!["0x".to_string()],
            );
            let blocks = vec![
                funding_block(),
                d3_block(101, issue),
                d3_block(102, mint_again),
            ];
            let row = token_row_on_three_ways(
                "an extension binding with an empty name, then a co-occurrence with a name",
                &blocks,
                &ext_type_hash(),
            )
            .await
            .expect("the extension token has its row");
            assert_eq!(
                chain_fields(&row),
                bound_whole(
                    None,
                    Some("EXT"),
                    8,
                    ckbadger_store::types::OnchainInfoBinding::XudtExtension
                ),
                "the extension binding's values, whole"
            );
        }

        /// Sentence 1, test 3c: two co-occurrences with different infos (a
        /// plain xUDT minted in 101 beside a Unique Cell with an EMPTY name,
        /// and minted again in 102 beside another Unique Cell with a name).
        /// The token's metadata is the FIRST co-occurrence's, whole. On the
        /// live path, with the blocks in separate batches, the second filled
        /// the name the first left empty.
        #[tokio::test]
        async fn a_second_co_occurrence_fills_no_field_the_first_left_empty() {
            let mint =
                |hash: u8, funding: CellInput, unique: Script, info: (u8, &str, &str), spent| {
                    d3_tx(
                        hash,
                        vec![funding],
                        vec![
                            unique_cell(unique, unique_data_of(info.0, info.1, info.2)),
                            plain_token_cell(0xb2, lock_script_b(), TOKEN_AMOUNT),
                            change_cell(FUNDING_CAPACITY - spent),
                        ],
                        vec!["0x".to_string()],
                    )
                };
            let blocks = vec![
                funding_block(),
                d3_block(
                    101,
                    mint(
                        0xe1,
                        input(0xc0, 0),
                        other_unique_type_script(0x9b),
                        (8, "", "ONE"),
                        2 * CELL_CAPACITY,
                    ),
                ),
                d3_block(
                    102,
                    mint(
                        0xe2,
                        input(0xe1, 2),
                        other_unique_type_script(0x9c),
                        (6, "Two Name", "TWO"),
                        4 * CELL_CAPACITY,
                    ),
                ),
            ];
            let row = token_row_on_three_ways(
                "two co-occurrences with different infos",
                &blocks,
                &token_type_hash(0xb2),
            )
            .await
            .expect("the plain token has its row");
            assert_eq!(
                chain_fields(&row),
                bound_whole(
                    None,
                    Some("ONE"),
                    8,
                    ckbadger_store::types::OnchainInfoBinding::IssuanceCooccurrence
                ),
                "the first co-occurrence's values, whole"
            );
        }

        /// Sentence 1, test 3d: a co-occurrence with a name (101: the
        /// extension token is minted beside a Unique Cell its extension does
        /// not name), then an extension binding with an EMPTY name (102).
        /// The token's metadata is the extension binding's, whole: no name.
        /// On the live path, with the blocks in separate batches, the
        /// co-occurrence's name stayed beside the extension's symbol.
        #[tokio::test]
        async fn an_extension_binding_takes_the_place_of_a_co_occurrence_whole() {
            let issue = d3_tx(
                0xe1,
                vec![input(0xc0, 0)],
                vec![
                    unique_cell(
                        other_unique_type_script(0x9b),
                        unique_data_of(8, "Cooc Name", "COOC"),
                    ),
                    ext_token_cell(lock_script(), amount_data(TOKEN_AMOUNT)),
                    change_cell(FUNDING_CAPACITY - CELL_CAPACITY - EXT_CELL_CAPACITY),
                ],
                vec!["0x".to_string()],
            );
            let name = d3_tx(
                0xe2,
                vec![input(0xe1, 1), input(0xe1, 2)],
                vec![
                    unique_cell(unique_type_script(), unique_data_of(6, "", "EXT")),
                    ext_token_cell(lock_script_b(), amount_data(TOKEN_AMOUNT)),
                    change_cell(FUNDING_CAPACITY - 2 * CELL_CAPACITY - EXT_CELL_CAPACITY),
                ],
                vec!["0x".to_string()],
            );
            let blocks = vec![funding_block(), d3_block(101, issue), d3_block(102, name)];
            let row = token_row_on_three_ways(
                "a co-occurrence with a name, then an extension binding with an empty name",
                &blocks,
                &ext_type_hash(),
            )
            .await
            .expect("the extension token has its row");
            assert_eq!(
                chain_fields(&row),
                bound_whole(
                    None,
                    Some("EXT"),
                    6,
                    ckbadger_store::types::OnchainInfoBinding::XudtExtension
                ),
                "the extension binding's values, whole"
            );
        }

        /// Sentence 1, the reorg: an extension binding with a name in block
        /// 101 and one with an empty name in block 102 (test 3a's chain).
        /// After 102 the row has no name; 102 rolled back, the name is back
        /// and the row is, byte for byte, the row of a store that never had
        /// the block; 102 written again, the name is gone again and the row
        /// is the row before the rollback, byte for byte. With 101 and 102
        /// written a block a batch and in one batch (the rollback then lands
        /// inside the batch: the row is journaled per block).
        #[tokio::test]
        async fn a_rollback_of_the_block_that_bound_an_empty_name_gives_the_name_back() {
            let blocks = two_extension_bindings((8, "First Name", "FST"), (6, "", "SND"));
            let raw = |store: &CkbadgerStore| {
                crate::sync::bulk_build::collect_token_raw_rows(store)
                    .unwrap()
                    .tokens
                    .get(&ext_type_hash())
                    .cloned()
            };
            let name = |store: &CkbadgerStore| {
                store
                    .get_token(&ext_type_hash())
                    .unwrap()
                    .expect("the row")
                    .name
            };
            for (cut, batches, surviving) in [
                (
                    "a block a batch",
                    per_block(&blocks),
                    per_block(&blocks[..2]),
                ),
                (
                    "101 and 102 in one batch",
                    vec![blocks[..1].to_vec(), blocks[1..].to_vec()],
                    vec![blocks[..1].to_vec(), blocks[1..2].to_vec()],
                ),
            ] {
                // as `write_batches_live`, with the indexer kept for the replay
                let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                super::live_dao_fee::seed_pre_parent_header(store.as_ref());
                let indexer = indexer_for_live_write_test(store.clone());
                for batch in &batches {
                    super::live_dao_fee::write_live_blocks_with_parser_token_daily(
                        &indexer,
                        batch.clone(),
                    )
                    .await
                    .unwrap();
                }
                assert_eq!(name(&store), None, "{cut}: block 102 leaves no name");
                let with_102 = raw(&store);

                indexer.writer.cleanup_batch_range(102, 102).unwrap();
                // as the writer loop does after a cleanup
                indexer.reconcile_hodl_tracker_with_tip(101).unwrap();
                indexer.reconcile_cell_dist_tracker_with_tip(101).unwrap();
                let never_had_102 = write_batches_live(&surviving, None).await;
                assert_eq!(
                    name(&store).as_deref(),
                    Some("First Name"),
                    "{cut}: 102 rolled back, the name is back"
                );
                assert_eq!(
                    raw(&store),
                    raw(&never_had_102),
                    "{cut}: 102 rolled back, the row is the row of block 101, byte for byte"
                );

                // every consumed input is read from the store
                indexer.udt_cell_cache.clear();
                super::live_dao_fee::write_live_blocks_with_parser_token_daily(
                    &indexer,
                    vec![blocks[2].clone()],
                )
                .await
                .unwrap_or_else(|error| panic!("{cut}: block 102 written again: {error:#}"));
                assert_eq!(
                    name(&store),
                    None,
                    "{cut}: 102 replayed, the name is gone again"
                );
                assert_eq!(
                    raw(&store),
                    with_102,
                    "{cut}: 102 replayed, the row is the row before the rollback, byte for byte"
                );
            }
        }

        /// The fields of a row no binding counts for.
        fn unbound() -> ChainFields {
            (None, None, None, None, None)
        }

        /// A transaction that binds the extension token before the chain
        /// holds any amount of it: it creates the Unique Cell the token's
        /// extension names ("Early Name", "ERL", 8 decimals) and a cell of
        /// the token whose data is 8 bytes, too short for an amount. Its
        /// change is its output 2.
        fn early_binding_tx() -> TransactionView {
            d3_tx(
                0xe1,
                vec![input(0xc0, 0)],
                vec![
                    unique_cell(unique_type_script(), unique_data_of(8, "Early Name", "ERL")),
                    ext_token_cell(lock_script(), "0x0102030405060708".to_string()),
                    change_cell(FUNDING_CAPACITY - CELL_CAPACITY - EXT_CELL_CAPACITY),
                ],
                vec!["0x".to_string()],
            )
        }

        /// The extension token's first cell that carries an amount, made
        /// from [`early_binding_tx`]'s change.
        fn first_amount_cell_tx() -> TransactionView {
            d3_tx(
                0xe2,
                vec![input(0xe1, 2)],
                vec![
                    ext_token_cell(lock_script_b(), amount_data(TOKEN_AMOUNT)),
                    change_cell(FUNDING_CAPACITY - CELL_CAPACITY - 2 * EXT_CELL_CAPACITY),
                ],
                vec!["0x".to_string()],
            )
        }

        /// Sentence 2, test 1a: a binding in a block BEFORE the token's first
        /// block. Block 101 binds the extension token (a cell of it too short
        /// for an amount, and the Unique Cell its extension names); its first
        /// cell that carries an amount is made in 102, the block its row
        /// says. The binding names an id nothing carries yet: it is not the
        /// token's, and the row has no metadata, on all three ways. The bulk
        /// sync kept it; the live path dropped it with the blocks in separate
        /// batches (no row to take it) and merged it with them in one.
        #[tokio::test]
        async fn a_binding_in_a_block_before_the_tokens_first_block_is_not_the_tokens() {
            let blocks = vec![
                funding_block(),
                d3_block(101, early_binding_tx()),
                d3_block(102, first_amount_cell_tx()),
            ];
            let row = token_row_on_three_ways(
                "a binding in the block before the token's first block",
                &blocks,
                &ext_type_hash(),
            )
            .await
            .expect("the extension token has its row");
            assert_eq!(row.first_seen_block, 102);
            assert_eq!(chain_fields(&row), unbound(), "no binding counts");
        }

        /// Sentence 2, test 1b: the binding in the token's FIRST block, in a
        /// transaction before the one that creates its first cell with an
        /// amount (the two transactions of 1a in one block). The rule is by
        /// block, never by the order of transactions inside one: the binding
        /// counts, on all three ways. (It did before; this is its pin.)
        #[tokio::test]
        async fn a_binding_earlier_in_the_tokens_first_block_is_the_tokens() {
            let blocks = vec![
                funding_block(),
                block(
                    101,
                    AR,
                    vec![
                        cellbase_tx(0xc1, 500_00000000),
                        early_binding_tx(),
                        first_amount_cell_tx(),
                    ],
                ),
            ];
            let row = token_row_on_three_ways(
                "a binding earlier in the token's first block",
                &blocks,
                &ext_type_hash(),
            )
            .await
            .expect("the extension token has its row");
            assert_eq!(row.first_seen_block, 101);
            assert_eq!(
                chain_fields(&row),
                bound_whole(
                    Some("Early Name"),
                    Some("ERL"),
                    8,
                    ckbadger_store::types::OnchainInfoBinding::XudtExtension
                ),
                "the binding of the token's first block counts"
            );
        }

        /// Sentence 2 with sentence 1: an extension binding before the
        /// token's first block (101, as 1a), then a co-occurrence in its
        /// first block (102: the token's first amount is minted beside a
        /// Unique Cell its extension does not name). The extension binding
        /// does not count, so no extension binding counts and the token's
        /// metadata is the co-occurrence's. The live path in one batch and
        /// the bulk sync kept the extension binding and let it shut the
        /// co-occurrence out; the live path a block a batch took the
        /// co-occurrence.
        #[tokio::test]
        async fn a_co_occurrence_counts_where_the_only_extension_binding_is_before_the_first_block()
        {
            let mint = d3_tx(
                0xe2,
                vec![input(0xe1, 2)],
                vec![
                    unique_cell(
                        other_unique_type_script(0x9b),
                        unique_data_of(6, "Cooc Name", "COOC"),
                    ),
                    ext_token_cell(lock_script_b(), amount_data(TOKEN_AMOUNT)),
                    change_cell(FUNDING_CAPACITY - 2 * CELL_CAPACITY - 2 * EXT_CELL_CAPACITY),
                ],
                vec!["0x".to_string()],
            );
            let blocks = vec![
                funding_block(),
                d3_block(101, early_binding_tx()),
                d3_block(102, mint),
            ];
            let row = token_row_on_three_ways(
                "an extension binding before the first block, then a co-occurrence in it",
                &blocks,
                &ext_type_hash(),
            )
            .await
            .expect("the extension token has its row");
            assert_eq!(row.first_seen_block, 102);
            assert_eq!(
                chain_fields(&row),
                bound_whole(
                    Some("Cooc Name"),
                    Some("COOC"),
                    6,
                    ckbadger_store::types::OnchainInfoBinding::IssuanceCooccurrence
                ),
                "the co-occurrence of the token's first block"
            );
        }

        /// Sentence 3, test 2: after the token's first block, a binding in a
        /// batch that holds NO token cell with an amount, created or consumed,
        /// and no max-supply claim. Block 101 issues the extension token (its
        /// row, unnamed). Block 102 spends a plain cell and creates the Unique
        /// Cell the token's extension names, without a total supply, and a
        /// cell of the token too short for an amount: a binding, and nothing
        /// else of any token. It counts, on all three ways. The live UDT
        /// stage was entered for a batch that moves a token cell with an
        /// amount or holds a claim and for no other, so with 102 in a batch
        /// of its own the stage never looked for the binding; with 101 and
        /// 102 in one batch, and on the bulk sync, the token was named.
        #[tokio::test]
        async fn a_binding_in_a_batch_without_a_token_amount_or_a_claim_reaches_the_tokens_row() {
            let issue = d3_tx(
                0xe1,
                vec![input(0xc0, 0)],
                vec![
                    ext_token_cell(lock_script(), amount_data(TOKEN_AMOUNT)),
                    change_cell(FUNDING_CAPACITY - EXT_CELL_CAPACITY),
                ],
                vec!["0x".to_string()],
            );
            let name = d3_tx(
                0xe2,
                // the plain change of the issuance, and nothing of a token
                vec![input(0xe1, 1)],
                vec![
                    unique_cell(unique_type_script(), unique_data_of(8, "Late Name", "LTE")),
                    ext_token_cell(lock_script_b(), "0x0102030405060708".to_string()),
                    change_cell(FUNDING_CAPACITY - CELL_CAPACITY - 2 * EXT_CELL_CAPACITY),
                ],
                vec!["0x".to_string()],
            );
            let blocks = vec![funding_block(), d3_block(101, issue), d3_block(102, name)];
            let row = token_row_on_three_ways(
                "a binding in a batch with no token amount and no claim",
                &blocks,
                &ext_type_hash(),
            )
            .await
            .expect("the extension token has its row");
            assert_eq!((row.first_seen_block, row.transfers_count), (101, 1));
            assert_eq!(
                row.max_supply, None,
                "the Unique Cell states no total supply"
            );
            assert_eq!(
                chain_fields(&row),
                bound_whole(
                    Some("Late Name"),
                    Some("LTE"),
                    8,
                    ckbadger_store::types::OnchainInfoBinding::XudtExtension
                ),
                "the binding of block 102"
            );
        }

        /// The chain of test 4: 101 issues the extension token A to lock A.
        /// 102 moves A to lock B (A is among the inputs: it is not minted),
        /// creates the Unique Cell A's extension names ("Named A", "AAA"),
        /// creates `more` Unique Cells no extension names, and mints a plain
        /// xUDT, B (owner byte 0xb7): exactly one xUDT type is minted.
        fn named_cell_beside_a_mint(
            more: Vec<(CellOutput, String)>,
        ) -> Vec<BlockResponseWithCycles> {
            let issue = d3_tx(
                0xe1,
                vec![input(0xc0, 0)],
                vec![
                    ext_token_cell(lock_script(), amount_data(TOKEN_AMOUNT)),
                    change_cell(FUNDING_CAPACITY - EXT_CELL_CAPACITY),
                ],
                vec!["0x".to_string()],
            );
            let spent = (2 + more.len() as u64) * CELL_CAPACITY + EXT_CELL_CAPACITY;
            let mut outputs = vec![unique_cell(
                unique_type_script(),
                unique_data_of(8, "Named A", "AAA"),
            )];
            outputs.extend(more);
            outputs.extend([
                ext_token_cell(lock_script_b(), amount_data(TOKEN_AMOUNT)),
                plain_token_cell(0xb7, lock_script_b(), TOKEN_AMOUNT),
                change_cell(FUNDING_CAPACITY - spent),
            ]);
            let move_and_mint = d3_tx(
                0xe2,
                vec![input(0xe1, 0), input(0xe1, 1)],
                outputs,
                vec!["0x".to_string()],
            );
            vec![
                funding_block(),
                d3_block(101, issue),
                d3_block(102, move_and_mint),
            ]
        }

        /// Sentence 4, test 4: a Unique Cell an extension names is that
        /// token's. Token A's extension names the Unique Cell; in the
        /// transaction that creates it A moves (it is among the inputs) and
        /// exactly one other xUDT type, B, is minted. A has the binding; B
        /// has none: the co-occurrence inference reads only the
        /// transaction's Unique Cell outputs that no extension of it names,
        /// and here there is none. Both paths gave B the name of A's cell
        /// too, as a co-occurrence: the inference did not ask whose the cell
        /// is.
        #[tokio::test]
        async fn a_unique_cell_an_extension_names_gives_no_name_to_another_token_minted_beside_it()
        {
            let blocks = named_cell_beside_a_mint(vec![]);
            let a = token_row_on_three_ways(
                "token A, named by its extension",
                &blocks,
                &ext_type_hash(),
            )
            .await
            .expect("A has its row");
            assert_eq!(
                chain_fields(&a),
                bound_whole(
                    Some("Named A"),
                    Some("AAA"),
                    8,
                    ckbadger_store::types::OnchainInfoBinding::XudtExtension
                ),
                "A is bound by its extension"
            );
            let b = token_row_on_three_ways(
                "token B, minted beside A's Unique Cell",
                &blocks,
                &token_type_hash(0xb7),
            )
            .await
            .expect("B has its row");
            assert_eq!(b.first_seen_block, 102);
            assert_eq!(
                chain_fields(&b),
                unbound(),
                "the Unique Cell is A's: it names no other token"
            );
        }

        /// Sentence 4, its other half: the inference's other conditions are
        /// unchanged, over the Unique Cells no extension names. The chain of
        /// test 4 with one more Unique Cell in the minting transaction, which
        /// no extension names ("Cooc B", "BBB"): A has its extension binding,
        /// and B, the one minted xUDT type, is bound to the unnamed cell by
        /// co-occurrence. Both paths read A's cell with it, saw two Unique
        /// Cells with different infos, and bound B to nothing.
        #[tokio::test]
        async fn an_unnamed_unique_cell_beside_a_named_one_still_names_the_one_minted_token() {
            let blocks = named_cell_beside_a_mint(vec![unique_cell(
                other_unique_type_script(0x9b),
                unique_data_of(6, "Cooc B", "BBB"),
            )]);
            let a = token_row_on_three_ways(
                "token A, named by its extension",
                &blocks,
                &ext_type_hash(),
            )
            .await
            .expect("A has its row");
            assert_eq!(
                chain_fields(&a),
                bound_whole(
                    Some("Named A"),
                    Some("AAA"),
                    8,
                    ckbadger_store::types::OnchainInfoBinding::XudtExtension
                ),
                "A is bound by its extension"
            );
            let b = token_row_on_three_ways(
                "token B, minted beside A's Unique Cell and an unnamed one",
                &blocks,
                &token_type_hash(0xb7),
            )
            .await
            .expect("B has its row");
            assert_eq!(
                chain_fields(&b),
                bound_whole(
                    Some("Cooc B"),
                    Some("BBB"),
                    6,
                    ckbadger_store::types::OnchainInfoBinding::IssuanceCooccurrence
                ),
                "the unnamed Unique Cell names the one minted token"
            );
        }

        // ── D-3: live ↔ bulk parity on the token row (byte-identical) ─────

        /// The token row each path stores, compared byte for byte.
        async fn assert_bulk_row_equals_live(
            blocks: &[BlockResponseWithCycles],
            live_batches: &[Vec<BlockResponseWithCycles>],
            type_hash: &[u8],
        ) -> TokenInfo {
            let store = write_batches_live(live_batches, None).await;
            let live = store
                .get_token(type_hash)
                .unwrap()
                .expect("the token must be indexed on the live path");
            let bulk_snapshot =
                materialize_bulk_artifacts_for_test(blocks).expect("bulk build must succeed");
            let bulk = bulk_snapshot
                .core
                .token_state
                .tokens
                .get(type_hash)
                .expect("the token must be indexed on the bulk path")
                .clone();
            assert_eq!(bulk, live, "bulk must store the live token row");
            assert_eq!(
                bincode::serialize(&bulk).unwrap(),
                bincode::serialize(&live).unwrap()
            );
            live
        }

        fn per_block(blocks: &[BlockResponseWithCycles]) -> Vec<Vec<BlockResponseWithCycles>> {
            blocks.iter().cloned().map(|b| vec![b]).collect()
        }

        fn d3_tx(
            hash: u8,
            inputs: Vec<CellInput>,
            outputs: Vec<(CellOutput, String)>,
            witnesses: Vec<String>,
        ) -> TransactionView {
            TransactionView {
                hash: format!("0x{}", hex::encode([hash; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs,
                outputs: outputs.iter().map(|(o, _)| o.clone()).collect(),
                outputs_data: outputs.into_iter().map(|(_, d)| d).collect(),
                witnesses,
            }
        }

        fn d3_block(number: u64, tx: TransactionView) -> BlockResponseWithCycles {
            let cellbase = cellbase_tx(0xc0 + u8::try_from(number - 100).unwrap(), 500_00000000);
            block(number, AR, vec![cellbase, tx])
        }

        /// A Unique Cell payload: the RGB++ name/symbol/decimals plus a total
        /// supply.
        fn unique_data_with(total_supply: u128) -> String {
            let mut data = hex::decode(RGBPP_UNIQUE_CELL_DATA_HEX).unwrap();
            data.extend_from_slice(&1u32.to_le_bytes());
            data.extend_from_slice(&16u32.to_le_bytes());
            data.extend_from_slice(&total_supply.to_le_bytes());
            format!("0x{}", hex::encode(data))
        }

        /// The `ScriptVec` naming the fixture's Unique Cell
        /// (`unique_type_script()` args), real molecule layout.
        fn script_vec_naming_unique_cell() -> Vec<u8> {
            let unique_args = [0x9au8; 20];
            let mut args_bytes = 20u32.to_le_bytes().to_vec();
            args_bytes.extend_from_slice(&unique_args);
            molecule_table(&[molecule_table(&[vec![0xcc; 32], vec![1], args_bytes])])
        }

        /// xUDT whose extension scripts travel in the witness (flags 0x2): the
        /// args carry only their blake160.
        fn xudt_witness_ext_type_script() -> Script {
            let mut args = vec![0xb7; 32];
            args.extend_from_slice(&2u32.to_le_bytes());
            args.extend_from_slice(&crate::sync::helpers::blake160(
                &script_vec_naming_unique_cell(),
            ));
            Script {
                code_hash: XUDT_CODE_HASH_TYPE.to_string(),
                hash_type: "type".to_string(),
                args: format!("0x{}", hex::encode(args)),
            }
        }

        /// `WitnessArgs { input_type: XudtWitness { raw_extension_data:
        /// Some(script_vec) } }`, serialized by ckb-types.
        fn xudt_extension_witness() -> String {
            use ckb_types::{bytes::Bytes, packed, prelude::*};
            let xudt_witness = molecule_table(&[
                Vec::new(),
                Vec::new(),
                script_vec_naming_unique_cell(),
                4u32.to_le_bytes().to_vec(),
            ]);
            let witness = packed::WitnessArgs::new_builder()
                .input_type(Some(Bytes::from(xudt_witness)).pack())
                .build();
            format!("0x{}", hex::encode(witness.as_slice()))
        }

        /// D-3 (a): a witness-mode extension binding (flags 0x2) names the
        /// token and sets its max supply on both paths.
        #[tokio::test]
        async fn bulk_resolves_a_witness_mode_extension_binding_like_live() {
            let token = Some(xudt_witness_ext_type_script());
            let issue = d3_tx(
                0xe1,
                vec![input(0xc0, 0)],
                vec![
                    (
                        output(CELL_CAPACITY, lock_script(), token.clone()),
                        amount_data(TOKEN_AMOUNT),
                    ),
                    (
                        output(FUNDING_CAPACITY - CELL_CAPACITY, lock_script(), None),
                        "0x".to_string(),
                    ),
                ],
                vec!["0x".to_string()],
            );
            let bind = d3_tx(
                0xe2,
                vec![input(0xe1, 0), input(0xe1, 1)],
                vec![
                    (
                        output(CELL_CAPACITY, lock_script(), Some(unique_type_script())),
                        unique_data_with(TOKEN_MAX_SUPPLY),
                    ),
                    (
                        output(CELL_CAPACITY, lock_script_b(), token),
                        amount_data(TOKEN_AMOUNT),
                    ),
                    (
                        output(FUNDING_CAPACITY - 3 * CELL_CAPACITY, lock_script(), None),
                        "0x".to_string(),
                    ),
                ],
                vec![xudt_extension_witness()],
            );
            let blocks = vec![funding_block(), d3_block(101, issue), d3_block(102, bind)];
            let type_hash = ScriptParser::compute_script_hash(&xudt_witness_ext_type_script());

            let row = assert_bulk_row_equals_live(&blocks, &per_block(&blocks), &type_hash).await;

            assert_eq!(
                row.name.as_deref(),
                Some("RGB++ Protocol"),
                "fixture: live binds"
            );
            assert_eq!(
                row.max_supply,
                Some(TOKEN_MAX_SUPPLY),
                "fixture: live max supply"
            );
        }

        /// D-3 (b): a Unique Cell created in an EARLIER transaction does not
        /// bind — live binds only within the transaction that creates it.
        #[tokio::test]
        async fn bulk_does_not_bind_a_unique_cell_from_an_earlier_transaction() {
            let unique_only = d3_tx(
                0xe2,
                vec![input(0xe1, 1)],
                vec![
                    (
                        output(CELL_CAPACITY, lock_script(), Some(unique_type_script())),
                        unique_data_with(TOKEN_MAX_SUPPLY),
                    ),
                    (
                        output(
                            FUNDING_CAPACITY - EXT_CELL_CAPACITY - 2 * CELL_CAPACITY,
                            lock_script(),
                            None,
                        ),
                        "0x".to_string(),
                    ),
                ],
                vec!["0x".to_string()],
            );
            let transfer = d3_tx(
                0xe3,
                vec![input(0xe1, 0)],
                vec![(
                    output(
                        EXT_CELL_CAPACITY - 1_00000000,
                        lock_script_b(),
                        Some(xudt_ext_type_script()),
                    ),
                    amount_data(TOKEN_AMOUNT),
                )],
                vec!["0x".to_string()],
            );
            let blocks = vec![
                funding_block(),
                ext_issuance_block(),
                d3_block(102, unique_only),
                d3_block(103, transfer),
            ];

            let row =
                assert_bulk_row_equals_live(&blocks, &per_block(&blocks), &ext_type_hash()).await;

            assert_eq!(
                row.name, None,
                "fixture: live does not bind across transactions"
            );
            assert_eq!(row.max_supply, None);
        }

        /// D-3 (c): two conflicting max-supply claims, in two blocks — the
        /// first claim wins inside a batch and the stored value wins across
        /// batches, so both live batch shapes and bulk keep the first.
        #[tokio::test]
        async fn bulk_keeps_the_first_of_two_conflicting_max_supply_claims_like_live() {
            let token = Some(xudt_ext_type_script());
            let first_claim = d3_tx(
                0xe1,
                vec![input(0xc0, 0)],
                vec![
                    (
                        output(CELL_CAPACITY, lock_script(), Some(unique_type_script())),
                        unique_data_with(TOKEN_MAX_SUPPLY),
                    ),
                    (
                        output(EXT_CELL_CAPACITY, lock_script(), token.clone()),
                        amount_data(TOKEN_AMOUNT),
                    ),
                    (
                        output(
                            FUNDING_CAPACITY - CELL_CAPACITY - EXT_CELL_CAPACITY,
                            lock_script(),
                            None,
                        ),
                        "0x".to_string(),
                    ),
                ],
                vec!["0x".to_string()],
            );
            let second_claim = d3_tx(
                0xe2,
                vec![input(0xe1, 1), input(0xe1, 2)],
                vec![
                    (
                        output(CELL_CAPACITY, lock_script(), Some(unique_type_script())),
                        unique_data_with(2 * TOKEN_MAX_SUPPLY),
                    ),
                    (
                        output(EXT_CELL_CAPACITY, lock_script_b(), token),
                        amount_data(TOKEN_AMOUNT),
                    ),
                    (
                        output(
                            FUNDING_CAPACITY - 2 * CELL_CAPACITY - 2 * EXT_CELL_CAPACITY,
                            lock_script(),
                            None,
                        ),
                        "0x".to_string(),
                    ),
                ],
                vec!["0x".to_string()],
            );
            let blocks = vec![
                funding_block(),
                d3_block(101, first_claim),
                d3_block(102, second_claim),
            ];

            let across_batches =
                assert_bulk_row_equals_live(&blocks, &per_block(&blocks), &ext_type_hash()).await;
            let one_batch = assert_bulk_row_equals_live(
                &blocks,
                &[vec![funding_block()], blocks[1..].to_vec()],
                &ext_type_hash(),
            )
            .await;

            assert_eq!(across_batches.max_supply, Some(TOKEN_MAX_SUPPLY));
            assert_eq!(one_batch.max_supply, Some(TOKEN_MAX_SUPPLY));
        }

        // ── resync fix round S1: the extension claimant is bound by its
        // script — the Unique Cell by its registered pair — not by 20 bytes
        // of args ──

        /// The Unique Cell (mainnet, its registered pair: the binary by
        /// data1) with the args the extension token names.
        fn registered_unique_type_script() -> Script {
            Script {
                code_hash: crate::sync::token_helpers::UNIQUE_CELL_CODE_HASH_MAINNET.to_string(),
                hash_type: "data1".to_string(),
                args: format!("0x{}", "9a".repeat(20)),
            }
        }

        /// A type script that is not the Unique Cell, with the same args:
        /// anyone can create a cell under it carrying token-info data.
        fn forged_unique_type_script() -> Script {
            Script {
                code_hash: format!("0x{}", "77".repeat(32)),
                hash_type: "type".to_string(),
                args: format!("0x{}", "9a".repeat(20)),
            }
        }

        /// A transaction moving the extension token's cell `token_in` to
        /// `to`, with `cells` (each a type script and a total supply) before
        /// it and the change after: `available` shannons come in.
        fn s1_tx(
            hash: u8,
            token_in: CellInput,
            change_in: CellInput,
            available: u64,
            cells: &[(Script, u128)],
            to: Script,
        ) -> TransactionView {
            let mut outputs: Vec<(CellOutput, String)> = cells
                .iter()
                .map(|(type_script, supply)| {
                    (
                        output(CELL_CAPACITY, lock_script(), Some(type_script.clone())),
                        unique_data_with(*supply),
                    )
                })
                .collect();
            outputs.push((
                output(EXT_CELL_CAPACITY, to, Some(xudt_ext_type_script())),
                amount_data(TOKEN_AMOUNT),
            ));
            let spent = u64::try_from(cells.len()).unwrap() * CELL_CAPACITY + EXT_CELL_CAPACITY;
            outputs.push((
                output(available - spent - EXT_CELL_CAPACITY, lock_script(), None),
                "0x".to_string(),
            ));
            d3_tx(
                hash,
                vec![token_in, change_in],
                outputs,
                vec!["0x".to_string()],
            )
        }

        /// The reader's case on a chain: block 102 moves the token beside a
        /// forged Unique Cell (another code, the extension's args, total
        /// supply 1111); block 103 moves it beside the genuine one (2222).
        /// The genuine claim is the token's, on every path and batching.
        #[tokio::test]
        async fn a_forged_unique_cell_before_the_genuine_one_claims_nothing() {
            let at_102 = FUNDING_CAPACITY;
            let forged = s1_tx(
                0xe2,
                input(0xe1, 0),
                input(0xe1, 1),
                at_102,
                &[(forged_unique_type_script(), 1111)],
                lock_script_b(),
            );
            let at_103 = at_102 - CELL_CAPACITY - 2 * EXT_CELL_CAPACITY + EXT_CELL_CAPACITY;
            let genuine = s1_tx(
                0xe3,
                input(0xe2, 1),
                input(0xe2, 2),
                at_103,
                &[(registered_unique_type_script(), 2222)],
                lock_script(),
            );
            let blocks = vec![
                funding_block(),
                ext_issuance_block(),
                d3_block(102, forged),
                d3_block(103, genuine),
            ];
            let row = token_row_on_every_path(&blocks, &ext_type_hash()).await;
            assert_eq!(row.max_supply, Some(2222), "the genuine claim stands");
        }

        /// One transaction, the genuine Unique Cell then a forged cell with
        /// the same args: the claim is the genuine one's.
        #[tokio::test]
        async fn a_forged_cell_after_the_genuine_unique_cell_in_one_transaction_claims_nothing() {
            let tx = s1_tx(
                0xe2,
                input(0xe1, 0),
                input(0xe1, 1),
                FUNDING_CAPACITY,
                &[
                    (registered_unique_type_script(), 2222),
                    (forged_unique_type_script(), 1111),
                ],
                lock_script_b(),
            );
            let blocks = vec![funding_block(), ext_issuance_block(), d3_block(102, tx)];
            let row = token_row_on_every_path(&blocks, &ext_type_hash()).await;
            assert_eq!(row.max_supply, Some(2222));
        }

        /// One transaction, two Unique Cells by the registered pair with the
        /// same args, the first carrying a total supply and the last none:
        /// one rule on both paths — the last such output gives the binding
        /// and the claim (it carries none, so no max supply).
        #[tokio::test]
        async fn two_unique_cells_with_the_same_args_in_one_transaction_are_read_by_one_rule() {
            let tx = d3_tx(
                0xe2,
                vec![input(0xe1, 0), input(0xe1, 1)],
                vec![
                    (
                        output(
                            CELL_CAPACITY,
                            lock_script(),
                            Some(registered_unique_type_script()),
                        ),
                        unique_data_with(2222),
                    ),
                    (
                        output(
                            CELL_CAPACITY,
                            lock_script(),
                            Some(registered_unique_type_script()),
                        ),
                        format!("0x{RGBPP_UNIQUE_CELL_DATA_HEX}"),
                    ),
                    (
                        output(
                            EXT_CELL_CAPACITY,
                            lock_script_b(),
                            Some(xudt_ext_type_script()),
                        ),
                        amount_data(TOKEN_AMOUNT),
                    ),
                    (
                        output(
                            FUNDING_CAPACITY - 2 * CELL_CAPACITY - 2 * EXT_CELL_CAPACITY,
                            lock_script(),
                            None,
                        ),
                        "0x".to_string(),
                    ),
                ],
                vec!["0x".to_string()],
            );
            let blocks = vec![funding_block(), ext_issuance_block(), d3_block(102, tx)];
            let row = token_row_on_every_path(&blocks, &ext_type_hash()).await;
            assert_eq!(row.max_supply, None, "the last Unique Cell carries none");
            assert_eq!(row.name.as_deref(), Some("RGB++ Protocol"));
        }

        /// The type script of supply token `seed`'s supply-info cell.
        fn supply_info_type(seed: u8) -> Script {
            Script {
                code_hash: format!("0x{}", hex::encode([0x55; 32])),
                hash_type: "type".to_string(),
                args: format!("0x{}", hex::encode([seed; 32])),
            }
        }

        /// The supply-mode Omnilock of supply token `seed`, Omnilock's code
        /// hash by `lock_by`: its args name the info cell's type script
        /// (RFC 0042: auth, flags 0x08, the type script hash for supply).
        fn supply_omnilock_by(seed: u8, lock_by: &str) -> Script {
            let mut args = vec![0u8; 21];
            args.push(0b0000_1000);
            args.extend_from_slice(&crate::parser::ScriptParser::compute_script_hash(
                &supply_info_type(seed),
            ));
            Script {
                code_hash: crate::sync::token_helpers::OMNILOCK_CODE_HASH_MAINNET_V2.to_string(),
                hash_type: lock_by.to_string(),
                args: format!("0x{}", hex::encode(&args)),
            }
        }

        /// Supply token `seed`: an xUDT whose owner lock IS
        /// `supply_omnilock_by(seed, "type")` (its args are that lock's script hash), so
        /// it is minted only under that lock and its info cell's claims are
        /// its own.
        fn supply_token_type(seed: u8) -> Script {
            supply_token_type_by(seed, "type")
        }

        /// Supply token `seed` owned by `supply_omnilock_by(seed, lock_by)`.
        fn supply_token_type_by(seed: u8, lock_by: &str) -> Script {
            Script {
                code_hash: XUDT_CODE_HASH_TYPE.to_string(),
                hash_type: "type".to_string(),
                args: format!(
                    "0x{}",
                    hex::encode(crate::parser::ScriptParser::compute_script_hash(
                        &supply_omnilock_by(seed, lock_by)
                    ))
                ),
            }
        }

        fn supply_token_hash(seed: u8) -> Vec<u8> {
            supply_token_hash_by(seed, "type")
        }

        fn supply_token_hash_by(seed: u8, lock_by: &str) -> Vec<u8> {
            ScriptParser::compute_script_hash(&supply_token_type_by(seed, lock_by))
        }

        /// A supply-info cell under `supply_omnilock_by(lock_seed, "type")` naming the
        /// token `names` with `max_supply`, and its data.
        fn supply_info_cell(lock_seed: u8, names: &[u8], max_supply: u128) -> (CellOutput, String) {
            supply_info_cell_by(lock_seed, "type", names, max_supply)
        }

        /// `supply_info_cell` under `supply_omnilock_by(lock_seed, lock_by)`.
        fn supply_info_cell_by(
            lock_seed: u8,
            lock_by: &str,
            names: &[u8],
            max_supply: u128,
        ) -> (CellOutput, String) {
            let mut data = vec![0u8];
            data.extend_from_slice(&100u128.to_le_bytes());
            data.extend_from_slice(&max_supply.to_le_bytes());
            data.extend_from_slice(names);
            // above the info cell's occupied capacity (225 CKB)
            (
                output(
                    300_00000000,
                    supply_omnilock_by(lock_seed, lock_by),
                    Some(supply_info_type(lock_seed)),
                ),
                format!("0x{}", hex::encode(&data)),
            )
        }

        /// Supply token 1's issuance in block 101 (its owner Omnilock's code
        /// hash by `lock_by`): its cell at 0xe1:0, the change at 0xe1:1.
        fn supply_issuance_block(lock_by: &str) -> BlockResponseWithCycles {
            claim_rule_block(
                101,
                vec![issue_tx(
                    0xe1,
                    input(0xc0, 0),
                    FUNDING_CAPACITY,
                    supply_token_type_by(1, lock_by),
                )],
            )
        }

        /// Supply token 1's own claim (`TOKEN_MAX_SUPPLY`) in block 102, the
        /// info cell under its owner Omnilock, the code hash by `lock_by`.
        /// Spends the issuance's change (0xe1:1); with `with_transfer` it also
        /// moves the token (0xe1:0) to lock B in the same transaction.
        fn omnilock_claim_block(with_transfer: bool, lock_by: &str) -> BlockResponseWithCycles {
            const INFO_CAPACITY: u64 = 300_00000000;
            let mut inputs = vec![input(0xe1, 1)];
            let mut outputs = vec![supply_info_cell_by(
                1,
                lock_by,
                &supply_token_hash_by(1, lock_by),
                TOKEN_MAX_SUPPLY,
            )];
            if with_transfer {
                inputs.insert(0, input(0xe1, 0));
                outputs.push((
                    output(
                        EXT_CELL_CAPACITY,
                        lock_script_b(),
                        Some(supply_token_type_by(1, lock_by)),
                    ),
                    amount_data(TOKEN_AMOUNT),
                ));
            }
            outputs.push((
                output(
                    FUNDING_CAPACITY - EXT_CELL_CAPACITY - INFO_CAPACITY,
                    lock_script(),
                    None,
                ),
                "0x".to_string(),
            ));
            d3_block(102, d3_tx(0xe3, inputs, outputs, vec!["0x".to_string()]))
        }

        /// resync/all: a max-supply claim is a chain fact of the block that
        /// makes it, whether or not that block moves a UDT. Live sync read a
        /// batch's claims only when the batch moved one (the claim collection
        /// sat inside the UDT stage), bulk build in every batch, so a store's
        /// token row depended on which path wrote the block. Live and bulk
        /// now write the same row: the claim alone in its block (each batch
        /// shape) and the claim beside a transfer.
        #[tokio::test]
        async fn a_max_supply_claim_counts_with_or_without_a_udt_movement_like_bulk() {
            for with_transfer in [false, true] {
                let blocks = vec![
                    funding_block(),
                    supply_issuance_block("type"),
                    omnilock_claim_block(with_transfer, "type"),
                ];
                for plan in [
                    per_block(&blocks),
                    vec![vec![funding_block()], blocks[1..].to_vec()],
                ] {
                    let row =
                        assert_bulk_row_equals_live(&blocks, &plan, &supply_token_hash(1)).await;
                    assert_eq!(
                        row.max_supply,
                        Some(TOKEN_MAX_SUPPLY),
                        "with_transfer={with_transfer}"
                    );
                }
            }
        }

        /// resync/protocol-pairs: an Omnilock supply-info cell claims the
        /// token's max supply by Omnilock's registered pair only. Live and
        /// bulk agree, the claim alone in its block and beside a transfer:
        /// the info cell under Omnilock's code hash by `type` claims it, the
        /// same cell by `data` (a pair anyone can lock a cell with; no such
        /// binary runs) claims nothing. The token's owner is that very lock
        /// in both, so the owner rule passes and the pair alone decides. On
        /// every path and batching (resync/final: bulk, live a block per
        /// batch, and live in one batch after the funding block, byte-equal;
        /// it compared bulk with live a block per batch).
        #[tokio::test]
        async fn omnilock_claims_a_max_supply_only_by_its_registered_pair() {
            for (lock_by, claimed) in [("type", Some(TOKEN_MAX_SUPPLY)), ("data", None)] {
                for with_transfer in [false, true] {
                    let blocks = vec![
                        funding_block(),
                        supply_issuance_block(lock_by),
                        omnilock_claim_block(with_transfer, lock_by),
                    ];
                    let row =
                        token_row_on_every_path(&blocks, &supply_token_hash_by(1, lock_by)).await;
                    assert_eq!(
                        row.max_supply, claimed,
                        "Omnilock by {lock_by}, with_transfer={with_transfer}"
                    );
                }
            }
        }

        /// The claim's block rolled back takes the claim with it: the token
        /// row is the one its issuance left.
        #[tokio::test]
        async fn rolling_back_the_claims_block_removes_the_claim() {
            let store = write_batches_live(
                &[
                    vec![funding_block()],
                    vec![supply_issuance_block("type")],
                    vec![omnilock_claim_block(false, "type")],
                ],
                None,
            )
            .await;
            assert_eq!(
                store
                    .get_token(&supply_token_hash(1))
                    .unwrap()
                    .unwrap()
                    .max_supply,
                Some(TOKEN_MAX_SUPPLY),
                "the claim alone in its block is the token's max supply"
            );

            rollback_to(&store, 101);

            let reference = write_batches_live(
                &[vec![funding_block()], vec![supply_issuance_block("type")]],
                None,
            )
            .await;
            let expected = token_state(&reference, &supply_token_hash(1));
            assert_eq!(expected.0.as_ref().unwrap().max_supply, None, "reference");
            assert_eq!(token_state(&store, &supply_token_hash(1)), expected);
        }

        // ── The one claim rule: the first claim at or after the token's first
        // block, in chain order, whatever path and batching wrote the blocks ──

        /// A transaction claiming `max_supply` for the token `names` with a
        /// supply-info cell under `supply_omnilock_by(lock_seed, "type")`, spending
        /// `spent` (`available` shannons): output 0 the info cell, output 1
        /// the change.
        fn claim_tx(
            hash: u8,
            spent: CellInput,
            available: u64,
            max_supply: u128,
            lock_seed: u8,
            names: &[u8],
        ) -> TransactionView {
            d3_tx(
                hash,
                vec![spent],
                vec![
                    supply_info_cell(lock_seed, names, max_supply),
                    (
                        output(available - 300_00000000, lock_script(), None),
                        "0x".to_string(),
                    ),
                ],
                vec!["0x".to_string()],
            )
        }

        /// Supply token 1's own claim (its owner's info cell).
        fn genuine_claim_tx(
            hash: u8,
            spent: CellInput,
            available: u64,
            max_supply: u128,
        ) -> TransactionView {
            claim_tx(hash, spent, available, max_supply, 1, &supply_token_hash(1))
        }

        /// The issuance of the token `token`, spending `spent` (`available`
        /// shannons): output 0 the token cell, output 1 the change.
        fn issue_tx(hash: u8, spent: CellInput, available: u64, token: Script) -> TransactionView {
            d3_tx(
                hash,
                vec![spent],
                vec![
                    (
                        output(EXT_CELL_CAPACITY, lock_script(), Some(token)),
                        amount_data(TOKEN_AMOUNT),
                    ),
                    (
                        output(available - EXT_CELL_CAPACITY, lock_script(), None),
                        "0x".to_string(),
                    ),
                ],
                vec!["0x".to_string()],
            )
        }

        /// Block `number` with its cellbase and `txs`.
        fn claim_rule_block(number: u64, txs: Vec<TransactionView>) -> BlockResponseWithCycles {
            let mut transactions = vec![cellbase_tx(
                0xc0 + u8::try_from(number - 100).unwrap(),
                500_00000000,
            )];
            transactions.extend(txs);
            block(number, AR, transactions)
        }

        /// The token row of `blocks` written by bulk build, by live sync one
        /// block a batch, and by live sync in one batch after the funding
        /// block: byte-equal rows, the one returned.
        async fn token_row_on_every_path(
            blocks: &[BlockResponseWithCycles],
            type_hash: &[u8],
        ) -> TokenInfo {
            let per_block_row =
                assert_bulk_row_equals_live(blocks, &per_block(blocks), type_hash).await;
            let one_batch_row = assert_bulk_row_equals_live(
                blocks,
                &[blocks[..1].to_vec(), blocks[1..].to_vec()],
                type_hash,
            )
            .await;
            assert_eq!(per_block_row, one_batch_row);
            per_block_row
        }

        /// Supply token 1's curated label, as `docs/metadata/tokens/` would
        /// carry it.
        fn supply_token_label() -> crate::label_import::TokenMetadata {
            let token = supply_token_type(1);
            crate::label_import::TokenMetadata {
                name: "Supply One".to_string(),
                symbol: "SUP1".to_string(),
                decimals: 8,
                standard: "xudt".to_string(),
                icon: Some("https://example.invalid/sup1.png".to_string()),
                description: Some("the claim rule's labelled token".to_string()),
                disabled: false,
                mainnet: Some(crate::label_import::TokenDeployment {
                    code_hash: token.code_hash,
                    hash_type: token.hash_type,
                    args: token.args,
                }),
                testnet: None,
            }
        }

        /// Label import of supply token 1 on `store` (what the indexer runs
        /// before its first block).
        fn import_supply_token_label(store: &CkbadgerStore) -> Result<()> {
            let result = crate::label_import::import_all(
                store,
                "mainnet",
                std::slice::from_ref(&supply_token_label()),
                &[],
            )?;
            anyhow::ensure!(result.errors.is_empty(), "{:?}", result.errors);
            Ok(())
        }

        /// The STORED `CF_TOKENS` row of `type_hash` after label import and
        /// `batches` written live, raw.
        async fn labelled_live_row(
            batches: &[Vec<BlockResponseWithCycles>],
            type_hash: &[u8],
        ) -> (Arc<CkbadgerStore>, Option<Vec<u8>>) {
            let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            super::live_dao_fee::seed_pre_parent_header(store.as_ref());
            import_supply_token_label(store.as_ref()).unwrap();
            let indexer = indexer_for_live_write_test(store.clone());
            for batch in batches {
                super::live_dao_fee::write_live_blocks_with_parser_token_daily(
                    &indexer,
                    batch.clone(),
                )
                .await
                .unwrap();
            }
            let row = store.get_cf(store.cf_tokens(), type_hash).unwrap();
            (store, row)
        }

        /// resync fix round M1 (logic M1): a token's first block is the block
        /// of its first cell on both paths, whether or not label import named
        /// the token first, and a claim made before that block is not the
        /// token's. Label import names supply token 1 (owner: its supply-mode
        /// Omnilock); block 101 holds that Omnilock's claim 7700 while the
        /// chain holds no cell of the token; block 102 issues the token and
        /// claims 8800. Bulk, live a block per batch and live in one batch
        /// store the same `CF_TOKENS` row, byte for byte: first block 102, max
        /// supply 8800, the chain's (re-pinned in resync fix round 2, B: it
        /// was "the label attached"; the label is joined when the row is
        /// read).
        #[tokio::test]
        async fn a_labelled_tokens_first_block_and_max_supply_are_the_chains_on_every_path() {
            let blocks = vec![
                funding_block(),
                claim_rule_block(
                    101,
                    vec![genuine_claim_tx(
                        0xa1,
                        input(0xc0, 0),
                        FUNDING_CAPACITY,
                        7700,
                    )],
                ),
                claim_rule_block(
                    102,
                    vec![
                        issue_tx(
                            0xa2,
                            input(0xa1, 1),
                            FUNDING_CAPACITY - 300_00000000,
                            supply_token_type(1),
                        ),
                        genuine_claim_tx(
                            0xa3,
                            input(0xa2, 1),
                            FUNDING_CAPACITY - 300_00000000 - EXT_CELL_CAPACITY,
                            8800,
                        ),
                    ],
                ),
            ];
            let type_hash = supply_token_hash(1);
            let bulk = crate::sync::bulk_build::materialize_bulk_artifacts_with_seed_for_test(
                &blocks,
                import_supply_token_label,
            )
            .expect("bulk");
            let bulk_bytes = bulk
                .token_rows
                .tokens
                .get(&type_hash)
                .expect("bulk writes the token row")
                .clone();
            let bulk_row: TokenInfo = bincode::deserialize(&bulk_bytes).unwrap();
            for (plan, shape) in [
                (per_block(&blocks), "live, a block per batch"),
                (
                    vec![blocks[..1].to_vec(), blocks[1..].to_vec()],
                    "live, one batch",
                ),
            ] {
                let (_, live_bytes) = labelled_live_row(&plan, &type_hash).await;
                let live_row: TokenInfo =
                    bincode::deserialize(live_bytes.as_ref().expect("live writes the row"))
                        .unwrap();
                assert_eq!(
                    (live_row.first_seen_block, live_row.max_supply),
                    (bulk_row.first_seen_block, bulk_row.max_supply),
                    "{shape}: (first block, max supply), live vs bulk"
                );
                assert_eq!(live_bytes.as_ref(), Some(&bulk_bytes), "{shape}: the row");
            }
            assert_eq!(
                (bulk_row.first_seen_block, bulk_row.max_supply),
                (102, Some(8800))
            );
            fn no_label(_: &CkbadgerStore) -> Result<()> {
                Ok(())
            }
            let unlabelled =
                crate::sync::bulk_build::materialize_bulk_artifacts_with_seed_for_test(
                    &blocks, no_label,
                )
                .expect("bulk");
            assert_eq!(
                unlabelled.token_rows.tokens.get(&type_hash),
                Some(&bulk_bytes),
                "the label is no part of the row"
            );
            assert_eq!(bulk_row.icon_url, None, "the label is not attached");

            // While the chain holds no cell of the token, nothing writes its
            // row: not label import, not the claim's block (in its scope).
            let (store, row) = labelled_live_row(&per_block(&blocks[..2]), &type_hash).await;
            assert_eq!(row, None, "no row for a token the chain does not hold");
            assert!(
                token_journal_entries(store.as_ref(), 101).is_empty(),
                "the claim's block journals no token row"
            );
        }

        /// The lead's rule: a claim made before the token's first block is
        /// not the token's (it names an id nothing carries yet). Claim in
        /// block 101, issuance in 102, no claim again: no max supply, on every
        /// path and batching.
        #[tokio::test]
        async fn a_claim_before_the_token_exists_is_not_the_tokens() {
            let blocks = vec![
                funding_block(),
                claim_rule_block(
                    101,
                    vec![genuine_claim_tx(
                        0xa1,
                        input(0xc0, 0),
                        FUNDING_CAPACITY,
                        7700,
                    )],
                ),
                claim_rule_block(
                    102,
                    vec![issue_tx(
                        0xa2,
                        input(0xa1, 1),
                        FUNDING_CAPACITY - 300_00000000,
                        supply_token_type(1),
                    )],
                ),
            ];
            assert_eq!(
                token_row_on_every_path(&blocks, &supply_token_hash(1))
                    .await
                    .max_supply,
                None
            );
        }

        /// A claim in the token's first block counts, before or after the
        /// issuance's transaction in that block.
        #[tokio::test]
        async fn a_claim_in_the_tokens_first_block_counts_in_either_order() {
            let claim_first = vec![
                funding_block(),
                claim_rule_block(
                    101,
                    vec![
                        genuine_claim_tx(0xa1, input(0xc0, 0), FUNDING_CAPACITY, 7700),
                        issue_tx(
                            0xa2,
                            input(0xa1, 1),
                            FUNDING_CAPACITY - 300_00000000,
                            supply_token_type(1),
                        ),
                    ],
                ),
            ];
            let issue_first = vec![
                funding_block(),
                claim_rule_block(
                    101,
                    vec![
                        issue_tx(0xa2, input(0xc0, 0), FUNDING_CAPACITY, supply_token_type(1)),
                        genuine_claim_tx(
                            0xa1,
                            input(0xa2, 1),
                            FUNDING_CAPACITY - EXT_CELL_CAPACITY,
                            7700,
                        ),
                    ],
                ),
            ];
            for blocks in [claim_first, issue_first] {
                assert_eq!(
                    token_row_on_every_path(&blocks, &supply_token_hash(1))
                        .await
                        .max_supply,
                    Some(7700)
                );
            }
        }

        /// Two claims after the issuance, different values: the first
        /// stands, on every path and batching.
        #[tokio::test]
        async fn the_first_claim_after_the_issuance_stands() {
            let after_issue = FUNDING_CAPACITY - EXT_CELL_CAPACITY;
            let blocks = vec![
                funding_block(),
                claim_rule_block(
                    101,
                    vec![issue_tx(
                        0xa1,
                        input(0xc0, 0),
                        FUNDING_CAPACITY,
                        supply_token_type(1),
                    )],
                ),
                claim_rule_block(
                    102,
                    vec![genuine_claim_tx(0xa2, input(0xa1, 1), after_issue, 7700)],
                ),
                claim_rule_block(
                    103,
                    vec![genuine_claim_tx(
                        0xa3,
                        input(0xa2, 1),
                        after_issue - 300_00000000,
                        8800,
                    )],
                ),
            ];
            assert_eq!(
                token_row_on_every_path(&blocks, &supply_token_hash(1))
                    .await
                    .max_supply,
                Some(7700)
            );
            // a claim before the token, then two after: still the first after
            let mut with_early_claim = vec![
                funding_block(),
                claim_rule_block(
                    100 + 1,
                    vec![genuine_claim_tx(
                        0xa0,
                        input(0xc0, 0),
                        FUNDING_CAPACITY,
                        6600,
                    )],
                ),
            ];
            let left = FUNDING_CAPACITY - 300_00000000;
            with_early_claim.push(claim_rule_block(
                102,
                vec![issue_tx(0xa1, input(0xa0, 1), left, supply_token_type(1))],
            ));
            with_early_claim.push(claim_rule_block(
                103,
                vec![genuine_claim_tx(
                    0xa2,
                    input(0xa1, 1),
                    left - EXT_CELL_CAPACITY,
                    7700,
                )],
            ));
            assert_eq!(
                token_row_on_every_path(&with_early_claim, &supply_token_hash(1))
                    .await
                    .max_supply,
                Some(7700)
            );
        }

        /// The rollback of the claim's block takes the claim with it; the
        /// rollback of the issuance's block takes the token row.
        #[tokio::test]
        async fn rolling_back_the_claim_or_the_issuance_restores_the_rule() {
            let after_issue = FUNDING_CAPACITY - EXT_CELL_CAPACITY;
            let blocks = vec![
                funding_block(),
                claim_rule_block(
                    101,
                    vec![issue_tx(
                        0xa1,
                        input(0xc0, 0),
                        FUNDING_CAPACITY,
                        supply_token_type(1),
                    )],
                ),
                claim_rule_block(
                    102,
                    vec![genuine_claim_tx(0xa2, input(0xa1, 1), after_issue, 7700)],
                ),
                claim_rule_block(
                    103,
                    vec![genuine_claim_tx(
                        0xa3,
                        input(0xa2, 1),
                        after_issue - 300_00000000,
                        8800,
                    )],
                ),
            ];
            for keep in [101usize, 102] {
                let store = write_batches_live(&per_block(&blocks), None).await;
                rollback_to(&store, keep as i64);
                let reference = write_batches_live(&per_block(&blocks[..=keep - 100]), None).await;
                assert_eq!(
                    token_state(&store, &supply_token_hash(1)),
                    token_state(&reference, &supply_token_hash(1)),
                    "rolled back to {keep}"
                );
            }
            // the issuance's block rolled back: no token
            let store = write_batches_live(&per_block(&blocks), None).await;
            rollback_to(&store, 100);
            assert_eq!(token_state(&store, &supply_token_hash(1)), (None, None));
        }

        /// resync fix round, tests report NOTE-2: a rollback INSIDE a
        /// multi-block live batch that carries the claims. Issuance (101),
        /// claim 7700 (102) and claim 8800 (103) written as ONE live batch,
        /// rolled back to each block of it: the token row and its counter are
        /// the ones a store synced to that block holds.
        #[tokio::test]
        async fn a_rollback_inside_one_live_batch_restores_the_claim_rule_at_each_block() {
            let after_issue = FUNDING_CAPACITY - EXT_CELL_CAPACITY;
            let blocks = [
                funding_block(),
                claim_rule_block(
                    101,
                    vec![issue_tx(
                        0xa1,
                        input(0xc0, 0),
                        FUNDING_CAPACITY,
                        supply_token_type(1),
                    )],
                ),
                claim_rule_block(
                    102,
                    vec![genuine_claim_tx(0xa2, input(0xa1, 1), after_issue, 7700)],
                ),
                claim_rule_block(
                    103,
                    vec![genuine_claim_tx(
                        0xa3,
                        input(0xa2, 1),
                        after_issue - 300_00000000,
                        8800,
                    )],
                ),
            ];
            let one_batch = [blocks[..1].to_vec(), blocks[1..].to_vec()];
            for (keep, max_supply) in [(102usize, Some(7700)), (101, None), (100, None)] {
                let store = write_batches_live(&one_batch, None).await;
                rollback_to(&store, keep as i64);
                let reference = write_batches_live(&per_block(&blocks[..=keep - 100]), None).await;
                let expected = token_state(&reference, &supply_token_hash(1));
                assert_eq!(
                    token_state(&store, &supply_token_hash(1)),
                    expected,
                    "rolled back to {keep} inside the batch"
                );
                assert_eq!(
                    expected.0.and_then(|row| row.max_supply),
                    max_supply,
                    "fixture at {keep}"
                );
            }
        }

        /// NOTE-2: two claims in ONE block, in two transactions (7700 then
        /// 8800), after the issuance: the first in chain order (transaction,
        /// then output) stands, on every path and batching; and two claims in
        /// ONE transaction (outputs 0 and 1): the first output's stands.
        #[tokio::test]
        async fn two_claims_in_one_block_or_one_transaction_keep_chain_order() {
            let after_issue = FUNDING_CAPACITY - EXT_CELL_CAPACITY;
            let issue = claim_rule_block(
                101,
                vec![issue_tx(
                    0xa1,
                    input(0xc0, 0),
                    FUNDING_CAPACITY,
                    supply_token_type(1),
                )],
            );
            // Tests report NOTE-7: the first transaction's claim sits at a
            // HIGHER output index (1) than the second's (0), so an order of
            // (block, output, transaction) would take 8800; chain order
            // (block, transaction, output) takes the first transaction's.
            let first_claim_at_output_1 = d3_tx(
                0xa2,
                vec![input(0xa1, 1)],
                vec![
                    (
                        output(after_issue - 300_00000000, lock_script(), None),
                        "0x".to_string(),
                    ),
                    supply_info_cell(1, &supply_token_hash(1), 7700),
                ],
                vec!["0x".to_string()],
            );
            let two_txs = vec![
                funding_block(),
                issue.clone(),
                claim_rule_block(
                    102,
                    vec![
                        first_claim_at_output_1,
                        genuine_claim_tx(0xa3, input(0xa2, 0), after_issue - 300_00000000, 8800),
                    ],
                ),
            ];
            assert_eq!(
                token_row_on_every_path(&two_txs, &supply_token_hash(1))
                    .await
                    .max_supply,
                Some(7700),
                "two transactions in one block: the first"
            );

            let two_outputs = d3_tx(
                0xa2,
                vec![input(0xa1, 1)],
                vec![
                    supply_info_cell(1, &supply_token_hash(1), 7700),
                    supply_info_cell(1, &supply_token_hash(1), 8800),
                    (
                        output(after_issue - 600_00000000, lock_script(), None),
                        "0x".to_string(),
                    ),
                ],
                vec!["0x".to_string()],
            );
            let one_tx = vec![
                funding_block(),
                issue,
                claim_rule_block(102, vec![two_outputs]),
            ];
            assert_eq!(
                token_row_on_every_path(&one_tx, &supply_token_hash(1))
                    .await
                    .max_supply,
                Some(7700),
                "two outputs in one transaction: the first"
            );
        }

        // ── The owner rule: an Omnilock claim is the token's only when the
        // token's owner lock IS the claiming supply-mode Omnilock ──

        /// A forged claim: a supply-info cell anyone can write, naming a token
        /// whose owner is another lock (the RGB++-style token, owner
        /// `EXT_OWNER`). No max supply, on every path and batching.
        #[tokio::test]
        async fn a_claim_on_a_token_another_lock_owns_is_not_its() {
            let blocks = vec![
                funding_block(),
                claim_rule_block(
                    101,
                    vec![issue_tx(
                        0xa1,
                        input(0xc0, 0),
                        FUNDING_CAPACITY,
                        xudt_ext_type_script(),
                    )],
                ),
                claim_rule_block(
                    102,
                    vec![claim_tx(
                        0xa2,
                        input(0xa1, 1),
                        FUNDING_CAPACITY - EXT_CELL_CAPACITY,
                        7700,
                        1,
                        &ext_type_hash(),
                    )],
                ),
            ];
            assert_eq!(
                token_row_on_every_path(&blocks, &ext_type_hash())
                    .await
                    .max_supply,
                None
            );
        }

        /// A forged claim after the issuance (another Omnilock names supply
        /// token 1), then the token's own: the genuine one stands.
        #[tokio::test]
        async fn a_forged_claim_before_the_genuine_one_does_not_stand() {
            let after_issue = FUNDING_CAPACITY - EXT_CELL_CAPACITY;
            let blocks = vec![
                funding_block(),
                claim_rule_block(
                    101,
                    vec![issue_tx(
                        0xa1,
                        input(0xc0, 0),
                        FUNDING_CAPACITY,
                        supply_token_type(1),
                    )],
                ),
                claim_rule_block(
                    102,
                    vec![claim_tx(
                        0xa2,
                        input(0xa1, 1),
                        after_issue,
                        6600,
                        2,
                        &supply_token_hash(1),
                    )],
                ),
                claim_rule_block(
                    103,
                    vec![genuine_claim_tx(
                        0xa3,
                        input(0xa2, 1),
                        after_issue - 300_00000000,
                        7700,
                    )],
                ),
            ];
            assert_eq!(
                token_row_on_every_path(&blocks, &supply_token_hash(1))
                    .await
                    .max_supply,
                Some(7700)
            );
        }

        /// The token's own claim alone counts, as before.
        #[tokio::test]
        async fn the_tokens_own_claim_alone_counts() {
            let blocks = vec![
                funding_block(),
                claim_rule_block(
                    101,
                    vec![issue_tx(
                        0xa1,
                        input(0xc0, 0),
                        FUNDING_CAPACITY,
                        supply_token_type(1),
                    )],
                ),
                claim_rule_block(
                    102,
                    vec![genuine_claim_tx(
                        0xa2,
                        input(0xa1, 1),
                        FUNDING_CAPACITY - EXT_CELL_CAPACITY,
                        7700,
                    )],
                ),
            ];
            assert_eq!(
                token_row_on_every_path(&blocks, &supply_token_hash(1))
                    .await
                    .max_supply,
                Some(7700)
            );
        }

        /// Supply token 1's owner Omnilock writes an info cell naming supply
        /// token 2: it is not token 1's (it names another), nor token 2's
        /// (another lock owns token 2). Nothing for either.
        #[tokio::test]
        async fn an_owners_claim_naming_another_token_counts_for_neither() {
            let after_two = FUNDING_CAPACITY - 2 * EXT_CELL_CAPACITY;
            let blocks = vec![
                funding_block(),
                claim_rule_block(
                    101,
                    vec![
                        issue_tx(0xa1, input(0xc0, 0), FUNDING_CAPACITY, supply_token_type(1)),
                        issue_tx(
                            0xa2,
                            input(0xa1, 1),
                            FUNDING_CAPACITY - EXT_CELL_CAPACITY,
                            supply_token_type(2),
                        ),
                    ],
                ),
                claim_rule_block(
                    102,
                    vec![claim_tx(
                        0xa3,
                        input(0xa2, 1),
                        after_two,
                        7700,
                        1,
                        &supply_token_hash(2),
                    )],
                ),
            ];
            for token in [supply_token_hash(1), supply_token_hash(2)] {
                assert_eq!(
                    token_row_on_every_path(&blocks, &token).await.max_supply,
                    None,
                    "token 0x{}",
                    hex::encode(&token)
                );
            }
        }

        /// J4 (1): the orphan names a token issued unnamed earlier; rollback
        /// restores every metadata field, `metadata_source` and
        /// `chain_metadata` included, and the transfer count.
        #[tokio::test]
        async fn rollback_restores_the_metadata_an_orphan_block_bound() {
            let store = write_batches_live(
                &[
                    vec![funding_block()],
                    vec![ext_issuance_block()],
                    vec![ext_naming_block()],
                ],
                None,
            )
            .await;
            let named = store.get_token(&ext_type_hash()).unwrap().unwrap();
            assert_eq!(named.name.as_deref(), Some("RGB++ Protocol"), "fixture");
            assert_eq!(named.max_supply, Some(TOKEN_MAX_SUPPLY), "fixture");
            assert!(named.chain_metadata.is_some(), "fixture");

            rollback_to(&store, 101);

            let reference =
                write_batches_live(&[vec![funding_block()], vec![ext_issuance_block()]], None)
                    .await;
            let expected = token_state(&reference, &ext_type_hash());
            assert_eq!(expected.0.as_ref().unwrap().name, None, "reference");
            assert_eq!(token_state(&store, &ext_type_hash()), expected);
        }

        /// J4 (2): the orphan created the token; rollback removes the row and
        /// its transfer counter.
        #[tokio::test]
        async fn rollback_removes_a_token_the_orphan_block_created() {
            let store =
                write_batches_live(&[vec![funding_block()], vec![ext_issuance_block()]], None)
                    .await;
            assert!(
                store.get_token(&ext_type_hash()).unwrap().is_some(),
                "fixture"
            );

            rollback_to(&store, 100);

            assert_eq!(token_state(&store, &ext_type_hash()), (None, None));
        }

        /// J4 (2), born named: a co-occurrence issuance creates token B with
        /// its Unique Cell metadata; rollback removes B and leaves token A as
        /// the reference has it.
        #[tokio::test]
        async fn rollback_removes_a_named_token_the_orphan_block_issued() {
            let mut batches: Vec<Vec<BlockResponseWithCycles>> =
                issuance_blocks().into_iter().map(|b| vec![b]).collect();
            batches.push(vec![real_issuance_block()]);
            let store = write_batches_live(&batches, None).await;
            assert_eq!(
                store
                    .get_token(&token_type_hash(0xb2))
                    .unwrap()
                    .unwrap()
                    .name
                    .as_deref(),
                Some("RGB++ Protocol"),
                "fixture"
            );

            rollback_to(&store, 101);

            assert_eq!(token_state(&store, &token_type_hash(0xb2)), (None, None));
            let reference = write_batches_live(&batches[..2], None).await;
            assert_eq!(
                token_state(&store, &token_type_hash(0xa1)),
                token_state(&reference, &token_type_hash(0xa1))
            );
        }

        /// J4 (3): the orphan replaces a label-imported name with the chain's
        /// (an extension binding is authoritative); rollback restores the
        /// label's name, symbol, decimals and source.
        #[tokio::test]
        async fn rollback_restores_the_name_an_orphan_block_replaced() {
            let label = Some((ext_type_hash(), labelled_ext_row()));
            let store = write_batches_live(
                &[
                    vec![funding_block()],
                    vec![ext_issuance_block()],
                    vec![ext_naming_block()],
                ],
                label.clone(),
            )
            .await;
            let renamed = store.get_token(&ext_type_hash()).unwrap().unwrap();
            assert_eq!(renamed.name.as_deref(), Some("RGB++ Protocol"), "fixture");
            assert_eq!(
                renamed.metadata_source,
                Some(ckbadger_store::types::TokenMetadataSource::Chain),
                "fixture"
            );

            rollback_to(&store, 101);

            let reference =
                write_batches_live(&[vec![funding_block()], vec![ext_issuance_block()]], label)
                    .await;
            let expected = token_state(&reference, &ext_type_hash());
            assert_eq!(
                expected.0.as_ref().unwrap().name.as_deref(),
                Some("Label X"),
                "reference"
            );
            assert_eq!(token_state(&store, &ext_type_hash()), expected);
        }

        /// J4 (4), on the journal: the block journal records the token row at
        /// every block that changes it, transfer count included — its creation
        /// at 101, its value at the end of 101 before the plain transfer at
        /// 102 — and the rollback restores the row of the end of 101.
        #[tokio::test]
        async fn the_journal_records_the_token_row_at_every_block_that_changes_it() {
            let store = write_batches_live(
                &[
                    vec![funding_block()],
                    vec![ext_issuance_block()],
                    vec![ext_plain_transfer_block()],
                ],
                None,
            )
            .await;

            let reference =
                write_batches_live(&[vec![funding_block()], vec![ext_issuance_block()]], None)
                    .await;
            let row_after_101 = reference.get_token(&ext_type_hash()).unwrap().unwrap();
            assert_eq!(token_journal_entries(&store, 101), vec![None]);
            assert_eq!(
                token_journal_entries(&store, 102),
                vec![Some(bincode::serialize(&row_after_101).unwrap())]
            );

            rollback_to(&store, 101);

            assert_eq!(
                token_state(&store, &ext_type_hash()),
                token_state(&reference, &ext_type_hash())
            );
        }

        /// A live batch spans many blocks: a fork point inside the batch
        /// restores the row as of the end of that block — each block that
        /// changed the row recorded the value at the end of the block before.
        #[tokio::test]
        async fn rollback_inside_one_live_batch_restores_each_block_boundary() {
            let store = write_batches_live(
                &[
                    vec![funding_block()],
                    vec![ext_issuance_block(), ext_naming_block()],
                ],
                None,
            )
            .await;
            assert_eq!(
                store
                    .get_token(&ext_type_hash())
                    .unwrap()
                    .unwrap()
                    .name
                    .as_deref(),
                Some("RGB++ Protocol"),
                "fixture"
            );

            rollback_to(&store, 101);
            let reference =
                write_batches_live(&[vec![funding_block()], vec![ext_issuance_block()]], None)
                    .await;
            assert_eq!(
                token_state(&store, &ext_type_hash()),
                token_state(&reference, &ext_type_hash())
            );

            rollback_to(&store, 100);
            assert_eq!(token_state(&store, &ext_type_hash()), (None, None));
        }
    }

    /// A rollback must leave the cell indexes exactly as a store that never saw
    /// the orphaned blocks. `cell_by_data_hash` keeps a row when its cell is
    /// consumed (code-cell resolution reads consumed deployments), so a cell
    /// created AND consumed inside the rolled-back range must lose that row
    /// with its consumed meta — on the tx-context path and on the full-scan
    /// fallback alike.
    mod rollback_cell_index_rows {
        use super::live_dao_fee::{block, cellbase_tx, indexer_for_live_write_test, lock_script};
        use super::*;
        use crate::rpc::{CellInput, CellOutput, OutPoint, Script, TransactionView};

        const AR: u64 = 10_000_000_000_000_000;
        const FUNDING_CAPACITY: u64 = 3000_00000000;
        const DATA_CELL_CAPACITY: u64 = 200_00000000;
        const FEE: u64 = 1_00000000;

        fn lock_script_b() -> Script {
            Script {
                args: format!("0x{}", "02".repeat(20)),
                ..lock_script()
            }
        }

        fn input(tx_hash_byte: u8, index: u32) -> CellInput {
            CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: format!("0x{}", hex::encode([tx_hash_byte; 32])),
                    index: format!("0x{index:x}"),
                },
            }
        }

        fn output(capacity: u64, lock: Script) -> CellOutput {
            CellOutput {
                capacity: format!("0x{capacity:x}"),
                lock,
                type_: None,
            }
        }

        fn tx(
            hash_byte: u8,
            inputs: Vec<CellInput>,
            outputs: Vec<(CellOutput, &str)>,
        ) -> TransactionView {
            TransactionView {
                hash: format!("0x{}", hex::encode([hash_byte; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs,
                outputs: outputs.iter().map(|(o, _)| o.clone()).collect(),
                outputs_data: outputs.iter().map(|(_, d)| d.to_string()).collect(),
                witnesses: vec!["0x".to_string()],
            }
        }

        /// A RISC-V binary: a code cell, so it has a `cell_by_data_hash` row.
        const CODE_CELL_DATA: &str = "0x7f454c460201010000";
        /// Data that is not code: no `cell_by_data_hash` row (C-2).
        const NON_CODE_DATA: &str = "0xdeadbeefcafe";

        /// Block 100 funds, block 101 creates a code cell (so it has a
        /// `cell_by_data_hash` row) and a data cell that is not code (no
        /// row), block 102 consumes the code cell.
        fn blocks() -> Vec<BlockResponseWithCycles> {
            let create = tx(
                0xe1,
                vec![input(0xc0, 0)],
                vec![
                    (output(DATA_CELL_CAPACITY, lock_script()), CODE_CELL_DATA),
                    (output(DATA_CELL_CAPACITY, lock_script()), NON_CODE_DATA),
                    (
                        output(FUNDING_CAPACITY - 2 * DATA_CELL_CAPACITY, lock_script()),
                        "0x",
                    ),
                ],
            );
            let consume = tx(
                0xe2,
                vec![input(0xe1, 0)],
                vec![(output(DATA_CELL_CAPACITY - FEE, lock_script_b()), "0x")],
            );
            vec![
                block(100, AR, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                block(101, AR, vec![cellbase_tx(0xc1, 500_00000000), create]),
                block(102, AR, vec![cellbase_tx(0xc2, 500_00000000), consume]),
            ]
        }

        async fn write_live(blocks: &[BlockResponseWithCycles]) -> Arc<CkbadgerStore> {
            let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            super::live_dao_fee::seed_pre_parent_header(store.as_ref());
            let indexer = indexer_for_live_write_test(store.clone());
            for block in blocks {
                super::live_dao_fee::write_live_blocks_with_parser_token_daily(
                    &indexer,
                    vec![block.clone()],
                )
                .await
                .unwrap();
            }
            store
        }

        fn rollback_to(store: &CkbadgerStore, fork_point: i64) {
            store.rollback_to_block(fork_point).unwrap();
        }

        /// Every row of every cell-state CF.
        fn cell_rows(store: &CkbadgerStore) -> Vec<(&'static str, Vec<u8>, Vec<u8>)> {
            let mut rows = Vec::new();
            for (name, cf) in [
                ("live_cells", store.cf_live_cells()),
                ("consumed_cells", store.cf_consumed_cells()),
                ("cell_by_lock", store.cf_cell_by_lock()),
                ("cell_by_type", store.cf_cell_by_type()),
                ("cell_by_lock_code", store.cf_cell_by_lock_code()),
                ("cell_by_type_code", store.cf_cell_by_type_code()),
                ("cell_by_data_hash", store.cf_cell_by_data_hash()),
            ] {
                for item in store.iterator_cf(cf, rocksdb::IteratorMode::Start) {
                    let (key, value) = item.unwrap();
                    rows.push((name, key.to_vec(), value.to_vec()));
                }
            }
            rows
        }

        fn data_hash_rows(store: &CkbadgerStore) -> usize {
            store
                .iterator_cf(store.cf_cell_by_data_hash(), rocksdb::IteratorMode::Start)
                .count()
        }

        #[tokio::test]
        async fn rollback_removes_a_created_and_consumed_cells_data_hash_row() {
            let all = blocks();
            let store = write_live(&all).await;
            assert_eq!(
                data_hash_rows(&store),
                1,
                "fixture: the consumed code cell keeps its data-hash row"
            );

            // Fork after block 101: the cell survives, its consumption does not.
            rollback_to(&store, 101);
            let through_101 = write_live(&all[..2]).await;
            assert_eq!(
                cell_rows(&store),
                cell_rows(&through_101),
                "rollback to 101"
            );

            // Fork after block 100 on a fresh store: the cell was created AND
            // consumed in the rolled-back range, so nothing of it may remain.
            let store = write_live(&all).await;
            rollback_to(&store, 100);
            let through_100 = write_live(&all[..1]).await;
            assert_eq!(
                cell_rows(&store),
                cell_rows(&through_100),
                "rollback to 100"
            );
        }

        /// D-2 / C-2: a `cell_by_data_hash` row exists iff the cell is a code
        /// cell, on both write paths. Bulk used to file one row per created
        /// cell — every empty-data cell under the hash of empty data — where
        /// live filed only the data cells; now both file the code cell only,
        /// not the data cell that is not code.
        #[tokio::test]
        async fn bulk_and_live_write_identical_data_hash_rows() {
            let all = blocks();
            let live = write_live(&all).await;
            let mut live_rows: Vec<Vec<u8>> = live
                .iterator_cf(live.cf_cell_by_data_hash(), rocksdb::IteratorMode::Start)
                .map(|item| item.unwrap().0.to_vec())
                .collect();
            live_rows.sort();
            let bulk = crate::sync::materialize_bulk_artifacts_for_test(&all)
                .expect("bulk build must succeed");
            let mut bulk_rows: Vec<Vec<u8>> = bulk.cell_by_data_hash.into_keys().collect();
            bulk_rows.sort();

            let code_cell_row = ckbadger_store::keys::encode_cell_index_key(
                &crate::parser::ScriptParser::compute_data_hash(&crate::rpc::parse_hex_to_bytes(
                    CODE_CELL_DATA,
                )),
                101,
                &[0xe1; 32],
                0,
            );
            assert_eq!(live_rows, vec![code_cell_row], "live: the code cell only");
            assert_eq!(
                bulk_rows.iter().map(hex::encode).collect::<Vec<_>>(),
                live_rows.iter().map(hex::encode).collect::<Vec<_>>(),
                "bulk must file exactly the rows live files"
            );
        }

        /// Lane "scripts list", part A: a code cell's `cell_by_data_hash` row
        /// states where and when the cell was created, the creating
        /// transaction's index in its block and the block's timestamp, on
        /// both write paths, the same bytes. The fixture's code cell is
        /// created by the second transaction of block 101 (index 1, after the
        /// cellbase).
        #[tokio::test]
        async fn a_code_cell_row_states_its_creating_transaction_and_block_time_on_both_paths() {
            let all = blocks();
            let live = write_live(&all).await;
            let timestamp_ms = live.get_block_header(101).unwrap().unwrap().timestamp;
            let expected = ckbadger_store::CodeCellPlace::new(1, timestamp_ms).unwrap();
            let live_rows: Vec<(Vec<u8>, Vec<u8>)> = live
                .iterator_cf(live.cf_cell_by_data_hash(), rocksdb::IteratorMode::Start)
                .map(|item| {
                    let (key, value) = item.unwrap();
                    (key.to_vec(), value.to_vec())
                })
                .collect();
            assert_eq!(live_rows.len(), 1, "fixture: one code cell");
            let (key, value) = &live_rows[0];
            assert_eq!(
                ckbadger_store::CodeCellPlace::decode(key, value).unwrap(),
                expected,
                "live: the row states the creating transaction's index and the block's time"
            );
            let bulk = crate::sync::materialize_bulk_artifacts_for_test(&all)
                .expect("bulk build must succeed");
            let bulk_rows: Vec<(Vec<u8>, Vec<u8>)> = bulk.cell_by_data_hash.into_iter().collect();
            assert_eq!(
                bulk_rows, live_rows,
                "bulk writes the same key and the same value bytes as live"
            );
        }

        /// The consensus Type ID script with `args`.
        fn type_id_script(args: u8) -> Script {
            Script {
                code_hash: format!("0x{}", hex::encode(ckbadger_store::keys::TYPE_ID_CODE_HASH)),
                hash_type: "type".to_string(),
                args: format!("0x{}", hex::encode([args; 32])),
            }
        }

        /// A type script that is not Type ID.
        fn generic_type_script() -> Script {
            Script {
                code_hash: format!("0x{}", "61".repeat(32)),
                hash_type: "type".to_string(),
                args: "0x07".to_string(),
            }
        }

        fn lock_with_args(args: u8) -> Script {
            Script {
                args: format!("0x{}", hex::encode([args; 20])),
                ..lock_script()
            }
        }

        fn typed_output(capacity: u64, lock: Script, type_: Script) -> CellOutput {
            CellOutput {
                type_: Some(type_),
                ..output(capacity, lock)
            }
        }

        const TYPE_ID_V1: &str = "0x7f454c460201010001";
        const TYPE_ID_V2: &str = "0x7f454c460201010002";
        const GENERIC_CODE: &str = "0x7f454c460201010003";
        const CODE_CAPACITY: u64 = 1000_00000000;

        /// Block 101 deploys a Type ID code cell (lock args 0x11) and a code
        /// cell under a type script that is not Type ID (lock args 0x22);
        /// block 102 upgrades the Type ID cell to another binary under
        /// another lock (args 0x33); block 103 consumes the Type ID cell and
        /// leaves no cell under its type.
        fn type_id_blocks() -> Vec<BlockResponseWithCycles> {
            let deploy = tx(
                0xe1,
                vec![input(0xc0, 0)],
                vec![
                    (
                        typed_output(CODE_CAPACITY, lock_with_args(0x11), type_id_script(0xa1)),
                        TYPE_ID_V1,
                    ),
                    (
                        typed_output(CODE_CAPACITY, lock_with_args(0x22), generic_type_script()),
                        GENERIC_CODE,
                    ),
                    (
                        output(FUNDING_CAPACITY - 2 * CODE_CAPACITY - FEE, lock_script()),
                        "0x",
                    ),
                ],
            );
            let upgrade = tx(
                0xe2,
                vec![input(0xe1, 0)],
                vec![(
                    typed_output(
                        CODE_CAPACITY - FEE,
                        lock_with_args(0x33),
                        type_id_script(0xa1),
                    ),
                    TYPE_ID_V2,
                )],
            );
            let consume = tx(
                0xe3,
                vec![input(0xe2, 0)],
                vec![(output(CODE_CAPACITY - 2 * FEE, lock_script()), "0x")],
            );
            vec![
                block(100, AR, vec![cellbase_tx(0xc0, FUNDING_CAPACITY)]),
                block(101, AR, vec![cellbase_tx(0xc1, 500_00000000), deploy]),
                block(102, AR, vec![cellbase_tx(0xc2, 500_00000000), upgrade]),
                block(103, AR, vec![cellbase_tx(0xc3, 500_00000000), consume]),
            ]
        }

        /// Every `live_code_cells_by_type` row, decoded.
        fn live_code_cell_rows(
            store: &CkbadgerStore,
        ) -> Vec<(Vec<u8>, ckbadger_store::LiveCodeCellValue)> {
            store
                .iterator_cf(
                    store.cf_live_code_cells_by_type(),
                    rocksdb::IteratorMode::Start,
                )
                .map(|item| {
                    let (key, value) = item.unwrap();
                    let value = ckbadger_store::LiveCodeCellValue::decode(&key, &value).unwrap();
                    (key.to_vec(), value)
                })
                .collect()
        }

        fn raw_live_code_cell_rows(
            rows: &crate::sync::bulk_build::RawCfRows,
        ) -> Vec<(Vec<u8>, Vec<u8>)> {
            rows.iter()
                .filter(|(cf, _, _)| *cf == ckbadger_store::CF_LIVE_CODE_CELLS_BY_TYPE)
                .map(|(_, key, value)| (key.clone(), value.clone()))
                .collect()
        }

        /// Lane "scripts list", part B: `live_code_cells_by_type` holds a row
        /// for every live code cell with a type script, Type ID included: its
        /// binary, whether the type is the consensus Type ID script, and its
        /// lock. A Type ID code cell gets its row when created and loses it
        /// when consumed (an upgrade: the old row goes, the new one comes with
        /// the new cell's lock); the generic code cell's row carries its lock.
        /// Bulk writes the same keys and value bytes at every tip, and a
        /// rollback restores the rows of the fork point exactly.
        #[tokio::test]
        async fn every_live_code_cell_with_a_type_has_its_row_with_its_lock_and_type_id_flag() {
            let all = type_id_blocks();
            let data_hash = |data: &str| {
                crate::parser::ScriptParser::compute_data_hash(&crate::rpc::parse_hex_to_bytes(
                    data,
                ))
            };
            let type_id_hash = ckbadger_common::script_hash(
                &ckbadger_store::keys::TYPE_ID_CODE_HASH,
                1,
                &[0xa1; 32],
            );
            let generic_hash = ckbadger_common::script_hash(&[0x61; 32], 1, &[0x07]);
            let secp: [u8; 32] = crate::rpc::parse_hex_to_bytes(&lock_script().code_hash)
                .try_into()
                .unwrap();
            let lock = |args: u8| ckbadger_store::CodeCellLock {
                code_hash: secp,
                hash_type: 1,
                args: vec![args; 20],
            };
            let row = |type_hash: [u8; 32], tx: u8, index: i16, value| {
                (
                    ckbadger_store::keys::encode_live_code_cell_key(&type_hash, &[tx; 32], index)
                        .to_vec(),
                    value,
                )
            };
            let generic_row = row(
                generic_hash,
                0xe1,
                1,
                ckbadger_store::LiveCodeCellValue {
                    binary: data_hash(GENERIC_CODE),
                    native_type_id: false,
                    lock: lock(0x22),
                },
            );
            let v1_row = row(
                type_id_hash,
                0xe1,
                0,
                ckbadger_store::LiveCodeCellValue {
                    binary: data_hash(TYPE_ID_V1),
                    native_type_id: true,
                    lock: lock(0x11),
                },
            );
            let v2_row = row(
                type_id_hash,
                0xe2,
                0,
                ckbadger_store::LiveCodeCellValue {
                    binary: data_hash(TYPE_ID_V2),
                    native_type_id: true,
                    lock: lock(0x33),
                },
            );
            let sorted = |mut rows: Vec<(Vec<u8>, ckbadger_store::LiveCodeCellValue)>| {
                rows.sort_by(|a, b| a.0.cmp(&b.0));
                rows
            };
            let expected = [
                (101, sorted(vec![generic_row.clone(), v1_row])),
                (102, sorted(vec![generic_row.clone(), v2_row])),
                (103, vec![generic_row]),
            ];
            for (tip, rows) in &expected {
                let through = (*tip - 99) as usize;
                let live = write_live(&all[..through]).await;
                assert_eq!(
                    live_code_cell_rows(&live),
                    *rows,
                    "live through block {tip}"
                );
                let bulk = crate::sync::materialize_bulk_artifacts_for_test(&all[..through])
                    .expect("bulk build must succeed");
                let live_raw: Vec<(Vec<u8>, Vec<u8>)> = live
                    .iterator_cf(
                        live.cf_live_code_cells_by_type(),
                        rocksdb::IteratorMode::Start,
                    )
                    .map(|item| {
                        let (key, value) = item.unwrap();
                        (key.to_vec(), value.to_vec())
                    })
                    .collect();
                assert_eq!(
                    raw_live_code_cell_rows(&bulk.activity_rows),
                    live_raw,
                    "bulk through block {tip}: the same keys and value bytes as live"
                );
            }
            // Reorg: synced through 103, rolled back to each fork point, the
            // rows and values are those of a store synced to it.
            for (fork_point, rows) in [(102, &expected[1].1), (101, &expected[0].1)] {
                let store = write_live(&all).await;
                rollback_to(&store, fork_point);
                assert_eq!(
                    live_code_cell_rows(&store),
                    *rows,
                    "rolled back to block {fork_point}"
                );
            }
            let store = write_live(&all).await;
            rollback_to(&store, 100);
            assert!(
                live_code_cell_rows(&store).is_empty(),
                "rolled back to block 100: no code cell lives"
            );
        }

        /// The live code cell rows through ONE live batch of several blocks
        /// (lane "scripts list", round 2): the B chain (deploy, upgrade
        /// under another lock, consume) and block 104, where a Type ID code
        /// cell is created and consumed in one block, all written by one
        /// batch, as live catch-up writes up to 5,000 blocks. The batch's
        /// in-batch reads (`chain_mappings` for the current binding,
        /// `batch_cells` for an input created earlier in the batch), a row
        /// put in one block and deleted in the next inside one journaled
        /// batch, and a row put and deleted in one block: at every tip the
        /// rows of both code-cell indexes, key and value bytes, equal those
        /// of a store synced block by block; at the last tip they equal
        /// bulk's; rolled back into the middle of the batch, those of a store
        /// synced to the fork point.
        #[tokio::test]
        async fn live_code_cell_rows_written_in_one_batch_match_block_by_block_bulk_and_rollback() {
            let mut all = type_id_blocks();
            let create = tx(
                0xe4,
                vec![input(0xe1, 2)],
                vec![
                    (
                        typed_output(500_00000000, lock_with_args(0x44), type_id_script(0xa4)),
                        "0x7f454c460201010004",
                    ),
                    (
                        output(
                            FUNDING_CAPACITY - 2 * CODE_CAPACITY - 2 * FEE - 500_00000000,
                            lock_script(),
                        ),
                        "0x",
                    ),
                ],
            );
            let consume = tx(
                0xe5,
                vec![input(0xe4, 0)],
                vec![(output(500_00000000 - FEE, lock_script()), "0x")],
            );
            all.push(block(
                104,
                AR,
                vec![cellbase_tx(0xc4, 500_00000000), create, consume],
            ));
            async fn write_one_batch(blocks: &[BlockResponseWithCycles]) -> Arc<CkbadgerStore> {
                let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                super::live_dao_fee::seed_pre_parent_header(store.as_ref());
                let indexer = indexer_for_live_write_test(store.clone());
                super::live_dao_fee::write_live_blocks_with_parser_token_daily(
                    &indexer,
                    blocks.to_vec(),
                )
                .await
                .unwrap();
                store
            }
            let rows = |store: &CkbadgerStore| -> Vec<(&'static str, Vec<u8>, Vec<u8>)> {
                let mut rows = Vec::new();
                for (name, cf) in [
                    (
                        "live_code_cells_by_type",
                        store.cf_live_code_cells_by_type(),
                    ),
                    ("cell_by_data_hash", store.cf_cell_by_data_hash()),
                ] {
                    for item in store.iterator_cf(cf, rocksdb::IteratorMode::Start) {
                        let (key, value) = item.unwrap();
                        rows.push((name, key.to_vec(), value.to_vec()));
                    }
                }
                rows
            };
            for tip in 101..=104i64 {
                let through = (tip - 99) as usize;
                let one_batch = write_one_batch(&all[..through]).await;
                let block_by_block = write_live(&all[..through]).await;
                assert_eq!(
                    rows(&one_batch),
                    rows(&block_by_block),
                    "one batch through block {tip} vs a block at a time"
                );
            }
            let one_batch = write_one_batch(&all).await;
            assert_eq!(
                live_code_cell_rows(&one_batch).len(),
                1,
                "fixture: the generic code cell alone lives at 104 (the Type ID cell of 104 was \
                 created and consumed in it)"
            );
            let bulk = crate::sync::materialize_bulk_artifacts_for_test(&all)
                .expect("bulk build must succeed");
            let bulk_rows: Vec<(&'static str, Vec<u8>, Vec<u8>)> =
                raw_live_code_cell_rows(&bulk.activity_rows)
                    .into_iter()
                    .map(|(key, value)| ("live_code_cells_by_type", key, value))
                    .chain({
                        let mut index: Vec<(Vec<u8>, Vec<u8>)> =
                            bulk.cell_by_data_hash.into_iter().collect();
                        index.sort();
                        index
                            .into_iter()
                            .map(|(key, value)| ("cell_by_data_hash", key, value))
                    })
                    .collect();
            assert_eq!(
                rows(&one_batch),
                bulk_rows,
                "one batch vs bulk at block 104"
            );
            for fork_point in [102i64, 103] {
                let store = write_one_batch(&all).await;
                rollback_to(&store, fork_point);
                let synced = write_live(&all[..(fork_point - 99) as usize]).await;
                assert_eq!(
                    rows(&store),
                    rows(&synced),
                    "one batch rolled back to block {fork_point}"
                );
            }
        }
    }
    mod all_stats_dao_parity {
        use super::*;
        use ckbadger_store::AddressBalance;

        fn continuous_chain_with_dao_token_and_name() -> Vec<BlockResponseWithCycles> {
            let mut blocks = super::live_dao_fee::phase_setup_blocks();
            blocks.push(super::live_dao_fee::completion_block(527));
            let names = super::dotcell_live::dotcell_registration_blocks();
            let tokens = super::token_daily_parity::blocks();

            // Block 0 supplies three independent outpoints; every later
            // protocol event spends a canonical output from this one genesis.
            let funding = &mut blocks[0].block.transactions[0];
            funding
                .outputs
                .push(names[0].block.transactions[0].outputs[0].clone());
            funding.outputs_data.push("0x".to_string());
            funding
                .outputs
                .push(tokens[0].block.transactions[0].outputs[0].clone());
            funding.outputs_data.push("0x".to_string());

            let mut create_name = names[1].block.transactions[1].clone();
            create_name.hash = format!("0x{}", hex::encode([0xe1; 32]));
            create_name.inputs[0].previous_output.index = "0x1".to_string();
            let mut mint = tokens[1].block.transactions[1].clone();
            mint.inputs[0].previous_output.index = "0x2".to_string();
            blocks[1].block.transactions.extend([create_name, mint]);

            let mut register_name = names[2].block.transactions[1].clone();
            register_name.hash = format!("0x{}", hex::encode([0xe2; 32]));
            for input in &mut register_name.inputs {
                input.previous_output.tx_hash = format!("0x{}", hex::encode([0xe1; 32]));
            }
            blocks[2]
                .block
                .transactions
                .extend([register_name, tokens[2].block.transactions[1].clone()]);
            // The DAO request encodes the exact deposit block number.
            blocks[2].block.transactions[1].outputs_data[0] =
                format!("0x{}", hex::encode(1_u64.to_le_bytes()));

            for (number, block) in blocks.iter_mut().enumerate() {
                let number = number as u64;
                let header = &mut block.block.header;
                header.number = format!("0x{number:x}");
                header.hash = format!("0x{}", hex::encode(super::live_dao_fee::block_hash(number)));
                header.parent_hash = if number == 0 {
                    format!("0x{}", "00".repeat(32))
                } else {
                    format!(
                        "0x{}",
                        hex::encode(super::live_dao_fee::block_hash(number - 1))
                    )
                };
                header.epoch = format!("0x{:x}", (1800_u64 << 40) | (number << 24));
                let raw_ms = [
                    1_700_063_999_000_u64,
                    1_700_063_998_000,
                    1_700_064_001_000,
                    1_700_063_997_000,
                ][number as usize];
                header.timestamp = format!("0x{raw_ms:x}");
            }
            blocks
        }

        fn stats_dao_rows(store: &CkbadgerStore) -> Vec<(&'static str, Vec<u8>, Vec<u8>)> {
            let mut rows = Vec::new();
            for &name in ckbadger_store::DOMAIN_CFS {
                if name.starts_with("stats_")
                    || name.starts_with("dao_")
                    || name.starts_with("object_outpoint")
                {
                    for row in store.iterator_cf(store.cf(name), rocksdb::IteratorMode::Start) {
                        let (key, value) = row.unwrap();
                        rows.push((name, key.to_vec(), value.to_vec()));
                    }
                }
            }
            rows
        }

        /// The rows without the activity address rows of the buckets before
        /// the tip's: bulk writes the address rows only for the buckets open
        /// at the handoff tip (C-3), live keeps every bucket's until the
        /// coverage floor leaves it, which a chain this short never moves.
        fn without_closed_activity_addr_rows(
            rows: Vec<(&'static str, Vec<u8>, Vec<u8>)>,
            tip_chain_time_ms: i64,
        ) -> Vec<(&'static str, Vec<u8>, Vec<u8>)> {
            use ckbadger_store::keys::{stats_prefix, ActivityBucketKind};
            rows.into_iter()
                .filter(|(cf, key, _)| {
                    let kind = match key.first().copied() {
                        Some(stats_prefix::ACTIVITY_DAILY_ADDR_ROW)
                            if *cf == ckbadger_store::CF_STATS_CHAIN =>
                        {
                            ActivityBucketKind::Daily
                        }
                        Some(stats_prefix::ACTIVITY_HOURLY_ADDR_ROW)
                            if *cf == ckbadger_store::CF_STATS_CHAIN =>
                        {
                            ActivityBucketKind::Hourly
                        }
                        _ => return true,
                    };
                    let bucket = &key[1..1 + kind.bucket_len()];
                    bucket >= kind.bucket_label(tip_chain_time_ms).unwrap().as_bytes()
                })
                .collect()
        }

        fn cell_payload_rows(store: &CkbadgerStore) -> Vec<(Vec<u8>, Vec<u8>)> {
            store
                .iterator_cf(store.cf_cells(), rocksdb::IteratorMode::Start)
                .map(|row| {
                    let (key, value) = row.unwrap();
                    (key.to_vec(), value.to_vec())
                })
                .collect()
        }

        fn assert_stats_dao_rows_eq(
            actual: Vec<(&'static str, Vec<u8>, Vec<u8>)>,
            expected: &[(&'static str, Vec<u8>, Vec<u8>)],
            tip_chain_time_ms: i64,
            phase: &str,
        ) {
            let actual = without_closed_activity_addr_rows(actual, tip_chain_time_ms);
            let filtered = without_closed_activity_addr_rows(expected.to_vec(), tip_chain_time_ms);
            assert_eq!(
                filtered.len(),
                expected.len(),
                "{phase}: bulk writes no address row of a sealed bucket"
            );
            let expected = filtered;
            for (actual_row, expected_row) in actual.iter().zip(&expected) {
                assert_eq!(
                    actual_row,
                    expected_row,
                    "{phase}: first row mismatch: actual={}:0x{} ({} bytes), expected={}:0x{} ({} bytes)",
                    actual_row.0,
                    hex::encode(&actual_row.1),
                    actual_row.2.len(),
                    expected_row.0,
                    hex::encode(&expected_row.1),
                    expected_row.2.len(),
                );
            }
            assert_eq!(actual.len(), expected.len(), "{phase}: stats/DAO row count");
        }

        #[tokio::test]
        async fn bulk_live_batch_shapes_and_replay_match_every_stats_and_dao_row() {
            let _detectors =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = continuous_chain_with_dao_token_and_name();
            let raw_times = blocks
                .iter()
                .map(|block| u64::from_str_radix(&block.block.header.timestamp[2..], 16).unwrap())
                .collect::<Vec<_>>();
            assert!(raw_times[1] < raw_times[0] && raw_times[3] < raw_times[2]);
            assert_ne!(
                ckbadger_common::stats_bucket::stats_day(raw_times[1] as i64).unwrap(),
                ckbadger_common::stats_bucket::stats_day(raw_times[2] as i64).unwrap(),
            );
            let bulk = crate::sync::materialize_bulk_artifacts_with_latest_dao_for_test(&blocks)
                .expect("continuous genesis bulk build");
            let open_live = || {
                let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                let indexer =
                    super::live_dao_fee::indexer_for_genesis_live_write_test(store.clone());
                (store, indexer)
            };
            let (single, single_indexer) = open_live();
            for block in blocks.clone() {
                super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                    &single_indexer,
                    vec![block],
                )
                .await
                .expect("live single block");
            }
            let (multi, multi_indexer) = open_live();
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &multi_indexer,
                blocks.clone(),
            )
            .await
            .expect("live multi-block batch");

            let expected = bulk.stats_dao_rows;
            assert!(expected
                .iter()
                .any(|(cf, _, _)| *cf == ckbadger_store::CF_STATS_DAO));
            assert!(expected
                .iter()
                .any(|(cf, _, _)| *cf == ckbadger_store::CF_STATS_TOKEN));
            assert!(expected
                .iter()
                .any(|(cf, _, _)| *cf == ckbadger_store::store::CF_STATS_IDENTITY));
            assert!(expected.iter().any(|(cf, _, _)| cf.starts_with("dao_")));
            assert!(!bulk.token_rows.tokens.is_empty());
            assert!(!bulk.dotcell.identity_data.is_empty());
            let tip_chain_time_ms = *raw_times.iter().max().unwrap() as i64;
            assert!(
                expected.iter().any(|(_, key, _)| matches!(
                    key.first().copied(),
                    Some(ckbadger_store::keys::STATS_PREFIX_ACTIVITY_DAILY_ADDR_ROW)
                )),
                "the fixture's open day has address rows"
            );
            assert_stats_dao_rows_eq(
                stats_dao_rows(&single),
                &expected,
                tip_chain_time_ms,
                "bulk vs single live",
            );
            assert_stats_dao_rows_eq(
                stats_dao_rows(&multi),
                &expected,
                tip_chain_time_ms,
                "bulk vs multi live",
            );

            let immutable_before = cell_payload_rows(&multi);
            assert!(!immutable_before.is_empty());
            assert_eq!(immutable_before.len(), bulk.cell_payloads.len());
            for (key, value) in &immutable_before {
                assert_eq!(
                    value,
                    &bulk
                        .cell_payloads
                        .get(key)
                        .expect("bulk append-only cell payload")
                        .encode()
                        .unwrap(),
                    "bulk and live append-only payload: outpoint=0x{}",
                    hex::encode(key),
                );
            }
            multi_indexer.writer.cleanup_batch_range(2, 3).unwrap();
            multi_indexer.reconcile_hodl_tracker_with_tip(1).unwrap();
            multi_indexer
                .reconcile_cell_dist_tracker_with_tip(1)
                .unwrap();
            multi_indexer.cell_cache.clear();
            assert_eq!(cell_payload_rows(&multi), immutable_before);
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &multi_indexer,
                blocks[2..].to_vec(),
            )
            .await
            .expect("live replay after shallow fork");
            assert_stats_dao_rows_eq(
                stats_dao_rows(&multi),
                &expected,
                tip_chain_time_ms,
                "bulk vs rollback/replay",
            );
            assert_eq!(cell_payload_rows(&multi), immutable_before);
        }

        /// The continuous chain with one more block: a wallet merging its own
        /// two token cells (a recognised type code that moved no item: the
        /// party's `TAG_TYPE_CALL`, a Script transaction), beside the chain's
        /// DAO deposit, request and completion (a sender whose CKB rose), its
        /// token mint and transfer and its `.cell` registrations.
        fn continuous_chain_with_a_token_merge() -> Vec<BlockResponseWithCycles> {
            let mut blocks = continuous_chain_with_dao_token_and_name();
            let tokens = super::token_daily_parity::blocks();
            // The token transfer of block 2 left the token cells it made; a
            // merge spends two of them under one lock and recreates one.
            let transfer = blocks[2]
                .block
                .transactions
                .iter()
                .find(|tx| tx.hash == tokens[2].block.transactions[1].hash)
                .expect("the chain's token transfer")
                .clone();
            let (merged_lock, token_cells): (crate::rpc::Script, Vec<usize>) = {
                let mut by_lock: BTreeMap<String, Vec<usize>> = BTreeMap::new();
                for (index, output) in transfer.outputs.iter().enumerate() {
                    if output.type_.is_some() {
                        by_lock
                            .entry(format!("{}{}", output.lock.code_hash, output.lock.args))
                            .or_default()
                            .push(index);
                    }
                }
                let (_, indexes) = by_lock
                    .into_iter()
                    .find(|(_, indexes)| indexes.len() >= 2)
                    .expect("the transfer leaves two token cells under one lock");
                (transfer.outputs[indexes[0]].lock.clone(), indexes)
            };
            let token_type = transfer.outputs[token_cells[0]].type_.clone();
            // The amounts the merged cells carry (an owner-mode cell carries
            // none): the merge keeps their sum, so no item moves.
            let total: u128 = token_cells
                .iter()
                .filter_map(|&index| {
                    let data = crate::rpc::parse_hex_to_bytes(&transfer.outputs_data[index]);
                    crate::parser::UdtParser::parse_amount(&data)
                })
                .sum();
            let capacity: u64 = token_cells
                .iter()
                .map(|&index| {
                    u64::from_str_radix(
                        transfer.outputs[index].capacity.trim_start_matches("0x"),
                        16,
                    )
                    .unwrap()
                })
                .sum();
            let merge = crate::rpc::TransactionView {
                hash: format!("0x{}", hex::encode([0xe7; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: token_cells
                    .iter()
                    .map(|&index| crate::rpc::CellInput {
                        since: "0x0".to_string(),
                        previous_output: crate::rpc::OutPoint {
                            tx_hash: transfer.hash.clone(),
                            index: format!("0x{index:x}"),
                        },
                    })
                    .collect(),
                outputs: vec![crate::rpc::CellOutput {
                    capacity: format!("0x{:x}", capacity - 1_000),
                    lock: merged_lock,
                    type_: token_type,
                }],
                outputs_data: vec![format!("0x{}", hex::encode(total.to_le_bytes()))],
                witnesses: vec!["0x".to_string()],
            };
            let template = blocks[3].clone();
            let next_block = |number: u64, txs: Vec<crate::rpc::TransactionView>| {
                let mut next = template.clone();
                next.block.transactions = txs;
                let header = &mut next.block.header;
                header.number = format!("0x{number:x}");
                header.hash = format!("0x{}", hex::encode(super::live_dao_fee::block_hash(number)));
                header.parent_hash = format!(
                    "0x{}",
                    hex::encode(super::live_dao_fee::block_hash(number - 1))
                );
                header.epoch = format!("0x{:x}", (1800_u64 << 40) | (number << 24));
                header.timestamp = format!("0x{:x}", 1_700_063_998_000_u64 + number * 1_000);
                next
            };
            const FUNDS: u64 = 1_000_000_000_000;
            blocks.push(next_block(
                4,
                vec![super::live_dao_fee::cellbase_tx(0xc4, FUNDS), merge],
            ));
            // resync fix round S3: two code cells under a type script that is
            // not Type ID (block 5), one of them consumed (block 6), so the
            // live code cell index has rows to compare.
            let code_type = crate::rpc::Script {
                code_hash: format!("0x{}", "5c".repeat(32)),
                hash_type: "type".to_string(),
                args: "0x01".to_string(),
            };
            let elf = |tag: u8| format!("0x{}{tag:02x}", hex::encode(b"\x7fELF\x02\x01\x01"));
            let output =
                |capacity: u64, type_: Option<crate::rpc::Script>| crate::rpc::CellOutput {
                    capacity: format!("0x{capacity:x}"),
                    lock: super::live_dao_fee::lock_script(),
                    type_,
                };
            let input = |tx_hash: [u8; 32], index: u32| crate::rpc::CellInput {
                since: "0x0".to_string(),
                previous_output: crate::rpc::OutPoint {
                    tx_hash: format!("0x{}", hex::encode(tx_hash)),
                    index: format!("0x{index:x}"),
                },
            };
            let deploy = crate::rpc::TransactionView {
                hash: format!("0x{}", hex::encode([0xe8; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input([0xc4; 32], 0)],
                outputs: vec![
                    output(500_00000000, Some(code_type.clone())),
                    output(500_00000000, Some(code_type)),
                    output(FUNDS - 100_000_000_000 - 1_000, None),
                ],
                outputs_data: vec![elf(1), elf(2), "0x".to_string()],
                witnesses: vec!["0x".to_string()],
            };
            blocks.push(next_block(
                5,
                vec![super::live_dao_fee::cellbase_tx(0xc5, 100_000_000), deploy],
            ));
            let consume = crate::rpc::TransactionView {
                hash: format!("0x{}", hex::encode([0xe9; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input([0xe8; 32], 0)],
                outputs: vec![output(500_00000000 - 1_000, None)],
                outputs_data: vec!["0x".to_string()],
                witnesses: vec!["0x".to_string()],
            };
            blocks.push(next_block(
                6,
                vec![super::live_dao_fee::cellbase_tx(0xc6, 100_000_000), consume],
            ));
            // Tests report NOTE-3: a code cell created and consumed in one
            // block (block 7: one transaction deploys it, the next spends it).
            let deploy_and_spend = crate::rpc::TransactionView {
                hash: format!("0x{}", hex::encode([0xea; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input([0xe8; 32], 2)],
                outputs: vec![
                    output(
                        500_00000000,
                        Some(crate::rpc::Script {
                            code_hash: format!("0x{}", "5c".repeat(32)),
                            hash_type: "type".to_string(),
                            args: "0x01".to_string(),
                        }),
                    ),
                    output(FUNDS - 100_000_000_000 - 500_00000000 - 2_000, None),
                ],
                outputs_data: vec![elf(3), "0x".to_string()],
                witnesses: vec!["0x".to_string()],
            };
            let spent_in_its_block = crate::rpc::TransactionView {
                hash: format!("0x{}", hex::encode([0xeb; 32])),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![input([0xea; 32], 0)],
                outputs: vec![output(500_00000000 - 1_000, None)],
                outputs_data: vec!["0x".to_string()],
                witnesses: vec!["0x".to_string()],
            };
            blocks.push(next_block(
                7,
                vec![
                    super::live_dao_fee::cellbase_tx(0xc7, 100_000_000),
                    deploy_and_spend,
                    spent_in_its_block,
                ],
            ));
            blocks
        }

        /// resync fix round, tests report NOTE-1: a STORE-level comparison of
        /// bulk against live, whole column families, of the rows the re-sync
        /// set's parts 1, 3 and 6 write: `tx_actions` (participants' tags with
        /// the senders bit and `TAG_TYPE_CALL`, the recognised type codes),
        /// `tx_actions_by_bucket` (each transaction's one kind), `addr_txs`
        /// and `addr_txs_by_prefix` (the tags per address), and every
        /// statistics row (the day and hour kind counts), byte for byte, from
        /// bulk build, a block-at-a-time live sync and one live batch, on a
        /// chain with a DAO completion (a sender whose CKB rose), a token
        /// mint, transfer and merge (a recognised code that moved no item)
        /// and `.cell` registrations; and `live_code_cells_by_type` (resync
        /// fix round S3), on two code cells deployed and one consumed, and one
        /// code cell created and consumed in one block, with a rollback of
        /// the last two blocks compared row by row with a store synced to
        /// block 5, and their replay. (A labelled token and a claim before a
        /// token's first cell are held whole on the three shapes elsewhere:
        /// `token_metadata_provenance_parity::a_label_changes_no_stored_token_row_on_either_path`
        /// and `live_token_binding::a_claim_before_the_token_exists_is_not_the_tokens`;
        /// this chain's bulk build takes no label seed.)
        #[tokio::test]
        async fn bulk_and_live_write_the_same_activity_rows_whole() {
            let _detectors =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = continuous_chain_with_a_token_merge();
            let bulk = crate::sync::materialize_bulk_artifacts_with_latest_dao_for_test(&blocks)
                .expect("continuous genesis bulk build");
            let merge = bulk
                .tx_actions_map
                .values()
                .find(|actions| actions.tx_hash == [0xe7u8; 32])
                .expect("the merge's activity row");
            assert!(
                !merge.recognized_type_codes.is_empty()
                    && merge
                        .participants
                        .iter()
                        .any(|party| party.tags & ckbadger_store::types::TAG_TYPE_CALL != 0),
                "fixture: the merge is a recognised code that moved no item: {merge:?}"
            );
            assert!(
                bulk.tx_actions_map.values().any(|actions| actions
                    .participants
                    .iter()
                    .any(|party| party.sent() && party.ckb_delta > 0)),
                "fixture: a sender whose CKB rose"
            );

            let open_live = || {
                let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                let indexer =
                    super::live_dao_fee::indexer_for_genesis_live_write_test(store.clone());
                (store, indexer)
            };
            let (single, single_indexer) = open_live();
            for block in blocks.clone() {
                super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                    &single_indexer,
                    vec![block],
                )
                .await
                .expect("live single block");
            }
            let (multi, multi_indexer) = open_live();
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &multi_indexer,
                blocks.clone(),
            )
            .await
            .expect("live multi-block batch");

            let tip_chain_time_ms = blocks
                .iter()
                .map(|block| i64::from_str_radix(&block.block.header.timestamp[2..], 16).unwrap())
                .max()
                .unwrap();
            for (live, shape) in [(&single, "a block per batch"), (&multi, "one batch")] {
                let rows = crate::sync::bulk_build::collect_activity_rows_for_test(live).unwrap();
                assert_eq!(rows.len(), bulk.activity_rows.len(), "{shape}: row count");
                for (row, expected) in rows.iter().zip(&bulk.activity_rows) {
                    assert_eq!(
                        row,
                        expected,
                        "{shape}: first differing activity row ({}:0x{})",
                        expected.0,
                        hex::encode(&expected.1)
                    );
                }
                assert_stats_dao_rows_eq(
                    stats_dao_rows(live),
                    &bulk.stats_dao_rows,
                    tip_chain_time_ms,
                    shape,
                );
            }

            // resync fix round S3: the live code cells by type script, the
            // second code cell deployed at block 5 left after block 6 consumed
            // the first; a rollback of block 6 restores the first exactly, and
            // the replay leaves the rows bulk writes.
            let code_cells = |store: &CkbadgerStore| {
                crate::sync::bulk_build::collect_activity_rows_for_test(store)
                    .unwrap()
                    .into_iter()
                    .filter(|(cf, _, _)| *cf == ckbadger_store::CF_LIVE_CODE_CELLS_BY_TYPE)
                    .collect::<Vec<_>>()
            };
            let at_tip = code_cells(&multi);
            assert_eq!(
                at_tip.len(),
                1,
                "fixture: one live code cell at the tip (block 7's was created and spent in it)"
            );
            assert_eq!(&at_tip[0].1[32..64], &[0xe8; 32], "the deploy's cell");
            multi_indexer.writer.cleanup_batch_range(6, 7).unwrap();
            multi_indexer.reconcile_hodl_tracker_with_tip(5).unwrap();
            multi_indexer
                .reconcile_cell_dist_tracker_with_tip(5)
                .unwrap();
            multi_indexer.cell_cache.clear();
            // Tests report NOTE-3: the rolled-back rows themselves, against a
            // store synced a block at a time through block 5 (not their count).
            let (through_5, through_5_indexer) = open_live();
            for block in blocks[..6].iter().cloned() {
                super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                    &through_5_indexer,
                    vec![block],
                )
                .await
                .expect("live through block 5");
            }
            assert_eq!(
                code_cells(&multi),
                code_cells(&through_5),
                "the rollback of blocks 6 and 7 restores the rows of block 5"
            );
            assert_eq!(code_cells(&multi).len(), 2, "both deployed code cells");
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &multi_indexer,
                blocks[6..].to_vec(),
            )
            .await
            .expect("live replay after shallow fork");
            assert_eq!(
                crate::sync::bulk_build::collect_activity_rows_for_test(&multi).unwrap(),
                bulk.activity_rows,
                "bulk vs rollback/replay"
            );
        }

        fn bucket_rows(store: &CkbadgerStore) -> Vec<Vec<u8>> {
            store
                .iterator_cf(
                    store.cf_tx_actions_by_bucket(),
                    rocksdb::IteratorMode::Start,
                )
                .map(|row| {
                    let (key, value) = row.unwrap();
                    assert!(value.is_empty(), "bucket rows carry no value");
                    key.to_vec()
                })
                .collect()
        }

        /// `CF_TX_ACTIONS_BY_BUCKET`: bulk materialization, a block-at-a-time
        /// live sync, a multi-block live batch, and a rollback + replay of the
        /// last two blocks must all hold byte-identical rows — one per
        /// non-cellbase transaction, keyed by `classify_global_bucket` of that
        /// transaction's own `TxActions` row — while the append-only store is
        /// never touched by the rollback.
        #[tokio::test]
        async fn bulk_live_batch_shapes_and_replay_write_identical_bucket_rows() {
            use ckbadger_store::GlobalBucket;
            let _detectors =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = continuous_chain_with_dao_token_and_name();
            let bulk = crate::sync::materialize_bulk_artifacts_with_latest_dao_for_test(&blocks)
                .expect("continuous genesis bulk build");

            // Expected rows straight from the TxActions rows bulk persisted.
            let mut expected: Vec<Vec<u8>> = bulk
                .tx_actions_map
                .values()
                .filter_map(|actions| {
                    ckbadger_store::ClassifiedTxActions::classify(actions)
                        .bucket_key()
                        .map(|k| k.to_vec())
                })
                .collect();
            expected.sort();
            let non_cellbase = bulk
                .tx_actions_map
                .values()
                .filter(|a| !a.is_cellbase)
                .count();
            assert_eq!(expected.len(), non_cellbase);
            let buckets: std::collections::BTreeSet<GlobalBucket> = expected
                .iter()
                .map(|k| {
                    ckbadger_store::keys::decode_tx_actions_by_bucket_key(k)
                        .unwrap()
                        .0
                })
                .collect();
            for bucket in [
                GlobalBucket::Dao,
                GlobalBucket::Token,
                GlobalBucket::Identity,
            ] {
                assert!(
                    buckets.contains(&bucket),
                    "fixture covers {bucket:?}: {buckets:?}"
                );
            }
            // The fixture's only protocol actions are `.cell` ones, which are
            // identity actions.
            assert!(
                !buckets.contains(&GlobalBucket::Protocol),
                ".cell transactions classify as Identity: {buckets:?}"
            );
            assert_eq!(bulk.tx_actions_by_bucket, expected, "bulk bucket rows");

            let open_live = || {
                let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                let indexer =
                    super::live_dao_fee::indexer_for_genesis_live_write_test(store.clone());
                (store, indexer)
            };
            let (single, single_indexer) = open_live();
            for block in blocks.clone() {
                super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                    &single_indexer,
                    vec![block],
                )
                .await
                .expect("live single block");
            }
            let (multi, multi_indexer) = open_live();
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &multi_indexer,
                blocks.clone(),
            )
            .await
            .expect("live multi-block batch");
            assert_eq!(bucket_rows(&single), expected, "bulk vs single live");
            assert_eq!(bucket_rows(&multi), expected, "bulk vs multi live");

            let immutable_before = cell_payload_rows(&multi);
            multi_indexer.writer.cleanup_batch_range(2, 3).unwrap();
            let surviving: Vec<Vec<u8>> = expected
                .iter()
                .filter(|k| {
                    ckbadger_store::keys::decode_tx_actions_by_bucket_key(k)
                        .unwrap()
                        .1
                        < 2
                })
                .cloned()
                .collect();
            assert!(surviving.len() < expected.len());
            assert_eq!(
                bucket_rows(&multi),
                surviving,
                "rollback to block 1 deletes exactly the bucket rows of blocks 2 and 3"
            );
            assert_eq!(cell_payload_rows(&multi), immutable_before);
            multi_indexer.reconcile_hodl_tracker_with_tip(1).unwrap();
            multi_indexer
                .reconcile_cell_dist_tracker_with_tip(1)
                .unwrap();
            multi_indexer.cell_cache.clear();
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &multi_indexer,
                blocks[2..].to_vec(),
            )
            .await
            .expect("live replay after shallow fork");
            assert_eq!(bucket_rows(&multi), expected, "bulk vs rollback/replay");
            assert_eq!(cell_payload_rows(&multi), immutable_before);
        }

        fn collection_daily_rows(store: &CkbadgerStore) -> Vec<(Vec<u8>, Vec<u8>)> {
            store
                .iterator_cf(
                    store.cf_collection_activity_daily(),
                    rocksdb::IteratorMode::Start,
                )
                .map(|row| {
                    let (key, value) = row.unwrap();
                    (key.to_vec(), value.to_vec())
                })
                .collect()
        }

        /// ID-COL: the identity collections' `collection_activity_daily` rows
        /// (here the `.cell` registrations, whose feed rows come from the
        /// `dotcell:*` actions) are byte-identical from bulk build, a
        /// block-at-a-time live sync, a multi-block live batch and a rollback
        /// + replay, and equal the fold of the collection rows themselves.
        #[tokio::test]
        async fn bulk_live_batch_shapes_and_replay_write_identical_identity_collection_days() {
            let _detectors =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = continuous_chain_with_dao_token_and_name();
            let bulk = crate::sync::materialize_bulk_artifacts_with_latest_dao_for_test(&blocks)
                .expect("continuous genesis bulk build");
            let expected = bulk.collection_activity_daily.clone();
            let dotcell = ckbadger_store::types::DOTCELL_SENTINEL_COLLECTION;
            assert!(
                expected.iter().any(|(key, _)| key.starts_with(&dotcell)),
                "the fixture writes `.cell` collection days: {expected:?}"
            );

            let open_live = || {
                let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                let indexer =
                    super::live_dao_fee::indexer_for_genesis_live_write_test(store.clone());
                (store, indexer)
            };
            let (single, single_indexer) = open_live();
            for block in blocks.clone() {
                super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                    &single_indexer,
                    vec![block],
                )
                .await
                .expect("live single block");
            }
            let (multi, multi_indexer) = open_live();
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &multi_indexer,
                blocks.clone(),
            )
            .await
            .expect("live multi-block batch");
            assert_eq!(
                collection_daily_rows(&single),
                expected,
                "bulk vs single live"
            );
            assert_eq!(
                collection_daily_rows(&multi),
                expected,
                "bulk vs multi live"
            );

            // The rows are the fold of the persisted collection rows by the
            // store's one rule.
            let mut folded = ckbadger_store::CollectionActivityDailyDeltas::new();
            for row in multi.iterator_cf(
                multi.cf_identity_collection_activities(),
                rocksdb::IteratorMode::Start,
            ) {
                let (key, value) = row.unwrap();
                let (collection, block, _) =
                    ckbadger_store::keys::decode_object_collection_activity_key(&key).unwrap();
                let actions = ckbadger_store::decode_stored_collection_activity(&value).unwrap();
                let chain_time = multi
                    .get_block_header(block)
                    .unwrap()
                    .unwrap()
                    .chain_time_ms;
                folded
                    .add_row(
                        &collection,
                        ckbadger_store::keys::stats_day_yyyymmdd(chain_time).unwrap(),
                        &actions,
                    )
                    .unwrap();
            }
            let folded: Vec<(Vec<u8>, Vec<u8>)> = folded
                .iter()
                .map(|((collection, day), counts)| {
                    (
                        ckbadger_store::keys::encode_collection_activity_daily_key(
                            collection, *day,
                        )
                        .to_vec(),
                        bincode::serialize(counts).unwrap(),
                    )
                })
                .collect();
            assert_eq!(folded, expected, "days are the fold of the collection rows");

            let immutable_before = cell_payload_rows(&multi);
            multi_indexer.writer.cleanup_batch_range(2, 3).unwrap();
            multi_indexer.reconcile_hodl_tracker_with_tip(1).unwrap();
            multi_indexer
                .reconcile_cell_dist_tracker_with_tip(1)
                .unwrap();
            multi_indexer.cell_cache.clear();
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &multi_indexer,
                blocks[2..].to_vec(),
            )
            .await
            .expect("live replay after shallow fork");
            assert_eq!(
                collection_daily_rows(&multi),
                expected,
                "bulk vs rollback/replay"
            );
            assert_eq!(cell_payload_rows(&multi), immutable_before);
        }

        fn addr_balance_rows(store: &CkbadgerStore) -> BTreeMap<Vec<u8>, Vec<u8>> {
            store
                .iterator_cf(store.cf_addr_balance(), rocksdb::IteratorMode::Start)
                .map(|row| {
                    let (key, value) = row.unwrap();
                    (key.to_vec(), value.to_vec())
                })
                .collect()
        }

        /// Per lock: (`addr_txs` rows, of them the rows at tx position 0 —
        /// the block's cellbase).
        fn addr_tx_counts<'a>(
            rows: impl Iterator<Item = (&'a [u8], i32)>,
        ) -> BTreeMap<Vec<u8>, (i64, i64)> {
            let mut counts = BTreeMap::<Vec<u8>, (i64, i64)>::new();
            for (lock, tx_idx) in rows {
                let entry = counts.entry(lock.to_vec()).or_default();
                entry.0 += 1;
                entry.1 += AddressBalance::cellbase_tx_increment(tx_idx == 0);
            }
            counts
        }

        fn live_addr_tx_counts(store: &CkbadgerStore) -> BTreeMap<Vec<u8>, (i64, i64)> {
            let keys: Vec<(Vec<u8>, i32)> = store
                .iterator_cf(store.cf_addr_txs(), rocksdb::IteratorMode::Start)
                .map(|row| {
                    let (key, _) = row.unwrap();
                    let (lock, _, tx_idx) = keys::decode_addr_tx_key(&key).unwrap();
                    (lock.to_vec(), tx_idx)
                })
                .collect();
            addr_tx_counts(keys.iter().map(|(lock, idx)| (lock.as_slice(), *idx)))
        }

        /// Every persisted `AddressBalance` counts exactly its own `addr_txs`
        /// rows in `txs_count`, and exactly the cellbase ones among them in
        /// `cellbase_txs_count`.
        fn assert_tx_counts_match_rows(
            balances: &BTreeMap<Vec<u8>, Vec<u8>>,
            rows: &BTreeMap<Vec<u8>, (i64, i64)>,
            phase: &str,
        ) {
            for (lock, bytes) in balances {
                let balance: AddressBalance = bincode::deserialize(bytes).unwrap();
                let (txs, cellbase_txs) = rows.get(lock).copied().unwrap_or_default();
                assert_eq!(
                    (balance.txs_count, balance.cellbase_txs_count),
                    (txs, cellbase_txs),
                    "{phase}: (txs_count, cellbase_txs_count) of lock 0x{} vs its addr_txs rows",
                    hex::encode(lock)
                );
            }
        }

        /// `AddressBalance.cellbase_txs_count` (W5): bulk materialization, a
        /// block-at-a-time live sync, a multi-block live batch, and a rollback
        /// + replay of the last two blocks all hold byte-identical
        /// `addr_balance` rows, each counting exactly its lock's cellbase
        /// `addr_txs` rows — while the append-only store is never touched.
        #[tokio::test]
        async fn bulk_live_batch_shapes_and_replay_count_cellbase_txs_identically() {
            let _detectors =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let blocks = continuous_chain_with_dao_token_and_name();
            let bulk = crate::sync::materialize_bulk_artifacts_with_latest_dao_for_test(&blocks)
                .expect("continuous genesis bulk build");
            let expected: BTreeMap<Vec<u8>, Vec<u8>> = bulk
                .core
                .address_balances
                .iter()
                .map(|(lock, balance)| (lock.clone(), bincode::serialize(balance).unwrap()))
                .collect();
            let bulk_rows = addr_tx_counts(
                bulk.addr_txs
                    .keys()
                    .map(|(lock, _, tx_idx)| (lock.as_slice(), *tx_idx)),
            );
            assert_tx_counts_match_rows(&expected, &bulk_rows, "bulk");
            // Every block of the fixture opens with a cellbase paying the
            // fixture miner, so the miner holds four cellbase rows.
            let miner_cellbases = bulk_rows.values().map(|(_, cb)| *cb).max().unwrap();
            assert_eq!(miner_cellbases, 4, "fixture miner: {bulk_rows:?}");

            let open_live = || {
                let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                let indexer =
                    super::live_dao_fee::indexer_for_genesis_live_write_test(store.clone());
                (store, indexer)
            };
            let (single, single_indexer) = open_live();
            for block in blocks.clone() {
                super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                    &single_indexer,
                    vec![block],
                )
                .await
                .expect("live single block");
            }
            let (multi, multi_indexer) = open_live();
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &multi_indexer,
                blocks.clone(),
            )
            .await
            .expect("live multi-block batch");
            assert_eq!(addr_balance_rows(&single), expected, "bulk vs single live");
            assert_eq!(addr_balance_rows(&multi), expected, "bulk vs multi live");

            let immutable_before = cell_payload_rows(&multi);
            multi_indexer.writer.cleanup_batch_range(2, 3).unwrap();
            let surviving_rows = live_addr_tx_counts(&multi);
            let surviving_cellbases: i64 = surviving_rows.values().map(|(_, cb)| *cb).sum();
            let all_cellbases: i64 = bulk_rows.values().map(|(_, cb)| *cb).sum();
            assert!(
                surviving_cellbases < all_cellbases,
                "the rollback removes the cellbases of blocks 2 and 3"
            );
            assert_tx_counts_match_rows(
                &addr_balance_rows(&multi),
                &surviving_rows,
                "after rollback to block 1",
            );
            assert_eq!(cell_payload_rows(&multi), immutable_before);
            multi_indexer.reconcile_hodl_tracker_with_tip(1).unwrap();
            multi_indexer
                .reconcile_cell_dist_tracker_with_tip(1)
                .unwrap();
            multi_indexer.cell_cache.clear();
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &multi_indexer,
                blocks[2..].to_vec(),
            )
            .await
            .expect("live replay after shallow fork");
            assert_eq!(
                addr_balance_rows(&multi),
                expected,
                "bulk vs rollback/replay"
            );
            assert_eq!(cell_payload_rows(&multi), immutable_before);
        }

        #[tokio::test]
        async fn orphan_first_seen_at_month_end_replays_into_new_month_like_fresh_sync() {
            let _detectors =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let mut canonical = continuous_chain_with_dao_token_and_name();
            for (block, time) in canonical.iter_mut().zip([
                1_706_716_780_000_u64,
                1_706_716_790_000,
                1_706_716_799_000,
                1_706_716_810_000,
            ]) {
                block.block.header.timestamp = format!("0x{time:x}");
            }
            let mut orphan = canonical[2].clone();
            let orphan_hash = [0xd2; 32];
            orphan.block.header.hash = format!("0x{}", hex::encode(orphan_hash));
            orphan.block.transactions[0].hash = format!("0x{}", hex::encode([0xd3; 32]));
            let mut new_lock = super::live_dao_fee::lock_script();
            new_lock.args = format!("0x{}", "77".repeat(20));
            let lock_hash = crate::parser::ScriptParser::compute_script_hash(&new_lock);
            orphan.block.transactions[0].outputs[0].lock = new_lock.clone();
            canonical[3].block.transactions[0].outputs[0].lock = new_lock;

            let open_live = || {
                let store = Arc::new(CkbadgerStore::open_test_unified_temp().unwrap());
                store
                    .set_secondary_epoch_reward(61_369_863_013_698)
                    .unwrap();
                let indexer =
                    super::live_dao_fee::indexer_for_genesis_live_write_test(store.clone());
                (store, indexer)
            };
            let (replayed, replay_indexer) = open_live();
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &replay_indexer,
                canonical[..2].to_vec(),
            )
            .await
            .unwrap();
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &replay_indexer,
                vec![orphan],
            )
            .await
            .unwrap();
            assert_eq!(
                replayed
                    .get_addr_balance(&lock_hash)
                    .unwrap()
                    .unwrap()
                    .first_seen_block,
                2
            );
            let immutable_before = cell_payload_rows(&replayed);
            replay_indexer.writer.cleanup_batch_range(2, 2).unwrap();
            replay_indexer.reconcile_hodl_tracker_with_tip(1).unwrap();
            replay_indexer
                .reconcile_cell_dist_tracker_with_tip(1)
                .unwrap();
            replay_indexer.cell_cache.clear();
            assert!(replayed.get_addr_balance(&lock_hash).unwrap().is_none());
            assert_eq!(cell_payload_rows(&replayed), immutable_before);
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &replay_indexer,
                canonical[2..].to_vec(),
            )
            .await
            .unwrap();

            let (fresh, fresh_indexer) = open_live();
            super::live_dao_fee::write_live_blocks_with_parser_script_deltas(
                &fresh_indexer,
                canonical,
            )
            .await
            .unwrap();
            let replay_balance = replayed.get_addr_balance(&lock_hash).unwrap().unwrap();
            let fresh_balance = fresh.get_addr_balance(&lock_hash).unwrap().unwrap();
            assert_eq!(replay_balance.first_seen_block, 3);
            assert_eq!(
                bincode::serialize(&replay_balance).unwrap(),
                bincode::serialize(&fresh_balance).unwrap()
            );
            for date in ["20240131", "20240201"] {
                assert_eq!(
                    bincode::serialize(&replayed.get_address_cohort(date).unwrap()).unwrap(),
                    bincode::serialize(&fresh.get_address_cohort(date).unwrap()).unwrap(),
                    "cohort snapshot for {date} differs after replay"
                );
            }
            let replay_cohort = replay_indexer
                .cell_dist_tracker
                .lock()
                .unwrap()
                .cohort_snapshot();
            let fresh_cohort = fresh_indexer
                .cell_dist_tracker
                .lock()
                .unwrap()
                .cohort_snapshot();
            assert_eq!(
                bincode::serialize(&replay_cohort).unwrap(),
                bincode::serialize(&fresh_cohort).unwrap()
            );
            assert_eq!(
                replay_cohort
                    .cohorts
                    .iter()
                    .find(|c| c.cohort_month == "2024-02")
                    .unwrap()
                    .total_balance,
                replay_balance.balance
            );
            let replay_index = replayed.list_addr_txs_recent(&lock_hash, 10, None).unwrap();
            let fresh_index = fresh.list_addr_txs_recent(&lock_hash, 10, None).unwrap();
            assert!(
                !fresh_index.is_empty(),
                "fixture must exercise the address index"
            );
            assert_eq!(
                bincode::serialize(&replay_index).unwrap(),
                bincode::serialize(&fresh_index).unwrap(),
                "replayed address index differs from fresh sync"
            );
        }
    }

    /// v0.8.2 testnet crash loop (2026-11-06): the store's tip block was
    /// orphaned, and the node's next block spends an output that only the
    /// replacement block creates. Reorg detection lived only in the writer and
    /// ran only once a parsed batch arrived, but the parser could not resolve
    /// those inputs, so it retried until its budget ran out and the pipeline
    /// died — on every restart.
    ///
    /// These tests drive the real three-stage pipeline (`run_pipeline`)
    /// against a node-format CKB RocksDB written in a tempdir and read through
    /// the same `CkbChainReader` production uses.
    mod orphan_tip_reorg {
        use super::live_dao_fee::{
            block, block_hash, cellbase_tx, indexer_for_live_write_test, lock_script_b,
            lock_script_c, seed_pre_parent_header, transfer_tx, write_live_block, AR_DEPOSIT,
            FUNDING_CAPACITY,
        };
        use super::*;
        use crate::rpc::TransactionView;
        use crate::sync::adaptive::PARSER_UNRESOLVED_RETRY_DELAY_MS;
        use crate::sync::diagnostics::PARSER_UNRESOLVED_MAX_RETRIES;
        use ckb_store_reader::CkbChainReader;
        use ckb_types::packed;
        use ckb_types::prelude::*;
        use std::sync::atomic::{AtomicI64, AtomicU64};
        use std::time::{Duration, Instant};

        /// CKB's column families, numbered as in ckb-db-schema.
        const CKB_COLUMN_COUNT: usize = 19;
        const CKB_COLUMN_INDEX: &str = "0";
        const CKB_COLUMN_BLOCK_HEADER: &str = "1";
        const CKB_COLUMN_BLOCK_BODY: &str = "2";
        const CKB_COLUMN_BLOCK_UNCLE: &str = "3";
        const CKB_COLUMN_META: &str = "4";
        const CKB_COLUMN_BLOCK_PROPOSAL_IDS: &str = "7";
        const CKB_META_TIP_HEADER_KEY: &[u8] = b"TIP_HEADER";

        /// Fork point, orphaned tip and the node's next block.
        const FORK_POINT: u64 = 100;
        const ORPHAN_TIP: u64 = 101;
        const NEXT_BLOCK: u64 = 102;
        /// `check_and_handle_reorg` first compares the store and the node
        /// `DEEP_FORK_DEPTH` blocks below the tip.
        const FLOOR_BLOCK: u64 = ORPHAN_TIP - crate::config::DEEP_FORK_DEPTH;
        /// Every output must cover its own occupied capacity (61 CKB for a
        /// secp cell), as on chain: the real parser's script deltas would
        /// otherwise drive `owned_knowledge_sum` above `owned_capacity_sum`.
        const CELLBASE_CAPACITY: u64 = 1000_00000000;
        const FEE: u64 = 1_00000000;

        fn hash_b() -> [u8; 32] {
            let mut hash = [0xbbu8; 32];
            hash[0..8].copy_from_slice(&ORPHAN_TIP.to_le_bytes());
            hash
        }

        fn hash_c() -> [u8; 32] {
            let mut hash = [0xccu8; 32];
            hash[0..8].copy_from_slice(&NEXT_BLOCK.to_le_bytes());
            hash
        }

        fn hex32(value: &str) -> [u8; 32] {
            hex::decode(value.trim_start_matches("0x"))
                .expect("fixture hash is hex")
                .try_into()
                .expect("fixture hash is 32 bytes")
        }

        /// The fixture transaction in the node's own molecule encoding.
        fn packed_tx(tx: &TransactionView) -> packed::Transaction {
            let json = serde_json::to_value(tx).expect("serialize fixture tx");
            let view: ckb_jsonrpc_types::TransactionView =
                serde_json::from_value(json).expect("fixture tx is a valid JSON-RPC tx");
            view.inner.into()
        }

        /// The hash the node, and therefore the fetcher, gives this
        /// transaction: computed from its content, not the fixture's label.
        fn node_tx_hash(tx: &TransactionView) -> [u8; 32] {
            packed_tx(tx).calc_tx_hash().unpack()
        }

        /// A node-side transaction: its `hash` field carries the real hash so
        /// the fixture reads the same as what the pipeline will see.
        fn node_tx(mut tx: TransactionView) -> TransactionView {
            tx.hash = format!("0x{}", hex::encode(node_tx_hash(&tx)));
            tx
        }

        /// Cellbases differ only by `since` (the block number) on chain;
        /// without it two cellbases of equal capacity share one tx hash.
        fn node_cellbase(number: u64, capacity: u64) -> TransactionView {
            let mut tx = cellbase_tx(0, capacity);
            tx.inputs[0].since = format!("0x{number:x}");
            node_tx(tx)
        }

        fn node_block(
            number: u64,
            hash: [u8; 32],
            parent_hash: [u8; 32],
            transactions: Vec<TransactionView>,
        ) -> BlockResponseWithCycles {
            let mut node_block = block(number, AR_DEPOSIT, transactions);
            node_block.block.header.hash = format!("0x{}", hex::encode(hash));
            node_block.block.header.parent_hash = format!("0x{}", hex::encode(parent_hash));
            node_block
        }

        /// A CKB node's chain store, written in the node's own layout.
        struct NodeChain {
            db: rocksdb::DB,
        }

        impl NodeChain {
            fn create(path: &std::path::Path) -> Self {
                let mut opts = rocksdb::Options::default();
                opts.create_if_missing(true);
                opts.create_missing_column_families(true);
                let cfs = (0..CKB_COLUMN_COUNT).map(|cf| {
                    rocksdb::ColumnFamilyDescriptor::new(
                        cf.to_string(),
                        rocksdb::Options::default(),
                    )
                });
                let db = rocksdb::DB::open_cf_descriptors(&opts, path, cfs)
                    .expect("create node chain store");
                Self { db }
            }

            fn put(&self, column: &str, key: &[u8], value: &[u8]) {
                let cf = self.db.cf_handle(column).expect("node column exists");
                self.db
                    .put_cf(&cf, key, value)
                    .expect("write node chain store");
            }

            /// `number -> hash` and `hash -> number`: the main-chain index.
            fn put_canonical_hash(&self, number: u64, hash: [u8; 32]) {
                self.put(CKB_COLUMN_INDEX, &number.to_le_bytes(), &hash);
                self.put(CKB_COLUMN_INDEX, &hash, &number.to_le_bytes());
            }

            fn put_block(&self, fixture: &BlockResponseWithCycles) {
                let header = &fixture.block.header;
                let hash = hex32(&header.hash);
                let number = u64::from_str_radix(header.number.trim_start_matches("0x"), 16)
                    .expect("fixture block number is hex");
                let raw_header: ckb_jsonrpc_types::Header =
                    serde_json::from_value(serde_json::json!({
                        "version": header.version,
                        "compact_target": header.compact_target,
                        "timestamp": header.timestamp,
                        "number": header.number,
                        "epoch": header.epoch,
                        "parent_hash": header.parent_hash,
                        "transactions_root": header.transactions_root,
                        "proposals_hash": header.proposals_hash,
                        "extra_hash": header.extra_hash,
                        "dao": header.dao,
                        "nonce": header.nonce,
                    }))
                    .expect("fixture header is a valid JSON-RPC header");
                let header_view = packed::HeaderView::new_builder()
                    .hash(hash.pack())
                    .data(packed::Header::from(raw_header))
                    .build();
                self.put(CKB_COLUMN_BLOCK_HEADER, &hash, header_view.as_slice());
                self.put(
                    CKB_COLUMN_BLOCK_UNCLE,
                    &hash,
                    packed::UncleBlockVecView::default().as_slice(),
                );
                self.put(
                    CKB_COLUMN_BLOCK_PROPOSAL_IDS,
                    &hash,
                    packed::ProposalShortIdVec::default().as_slice(),
                );
                for (index, tx) in fixture.block.transactions.iter().enumerate() {
                    let view = packed_tx(tx).into_view();
                    let stored = packed::TransactionView::new_builder()
                        .hash(view.hash())
                        .witness_hash(view.witness_hash())
                        .data(view.data())
                        .build();
                    let mut key = hash.to_vec();
                    key.extend_from_slice(
                        &u32::try_from(index)
                            .expect("fixture tx index fits u32")
                            .to_be_bytes(),
                    );
                    self.put(CKB_COLUMN_BLOCK_BODY, &key, stored.as_slice());
                }
                self.put_canonical_hash(number, hash);
            }

            fn set_tip(&self, hash: [u8; 32]) {
                self.put(CKB_COLUMN_META, CKB_META_TIP_HEADER_KEY, &hash);
            }

            /// Persist everything and close, so the indexer's secondary reader
            /// sees it on open.
            fn close(self) {
                for cf in 0..CKB_COLUMN_COUNT {
                    let handle = self
                        .db
                        .cf_handle(&cf.to_string())
                        .expect("node column exists");
                    self.db.flush_cf(&handle).expect("flush node chain store");
                }
            }
        }

        /// `check_and_handle_reorg` reads the store-side header at its
        /// bounded-search floor; the fixture's seeded canonical prefix holds
        /// it, with the hash the node holds there.
        fn assert_floor_header_seeded(store: &CkbadgerStore) {
            assert_eq!(
                store
                    .get_block_header(i64::try_from(FLOOR_BLOCK).unwrap())
                    .unwrap()
                    .map(|header| header.hash),
                Some(block_hash(FLOOR_BLOCK).to_vec()),
                "fixture: the store holds the floor block the node holds"
            );
        }

        #[derive(Debug, PartialEq, Eq)]
        enum CellState {
            Live,
            Consumed { at_block: i64, by_tx: [u8; 32] },
            Absent,
        }

        /// Exactly one of: a live marker, a consumed record, or nothing.
        fn cell_state(store: &CkbadgerStore, tx_hash: [u8; 32], index: i16) -> CellState {
            let key = ckbadger_store::keys::encode_outpoint(&tx_hash, index);
            let live = store
                .get_live_cell_by_outpoint_key(&key, store)
                .expect("read live marker");
            let consumed = store
                .get_consumed_cell_info(&tx_hash, index, store)
                .expect("read consumed record");
            match (live, consumed) {
                (Some(_), None) => CellState::Live,
                // The consumed record points at the consuming transaction's
                // canonical position; its identity is the tx_index row there.
                (None, Some(consumed)) => CellState::Consumed {
                    at_block: consumed.consumed_at_block,
                    by_tx: store
                        .get_tx_index(consumed.consumed_at_block, consumed.consumed_tx_idx)
                        .expect("read the consuming tx's index row")
                        .unwrap_or_else(|| {
                            panic!(
                                "outpoint 0x{}:{index} is consumed at ({}, {}), where no \
                                 transaction is indexed",
                                hex::encode(tx_hash),
                                consumed.consumed_at_block,
                                consumed.consumed_tx_idx
                            )
                        })
                        .tx_hash,
                },
                (None, None) => CellState::Absent,
                (Some(_), Some(_)) => panic!(
                    "outpoint 0x{}:{index} is both live and consumed",
                    hex::encode(tx_hash)
                ),
            }
        }

        /// What block C (the node's child of B) carries besides its cellbase.
        enum NextBlock {
            /// A transaction spending B's transfer output — a cell the store
            /// can only learn about by indexing B (the production incident).
            SpendsReplacementOutput,
            /// Nothing that needs B: the batch resolves, reaches the writer,
            /// and the writer's own stale-fork check handles the reorg.
            CellbaseOnly,
        }

        /// A store holding P (100) and A (101), where A spends P's cellbase.
        struct StoreWithTipA {
            store: Arc<CkbadgerStore>,
            indexer: Indexer,
            hash_a: [u8; 32],
            orphan_spend: [u8; 32],
            dir: tempfile::TempDir,
        }

        async fn store_with_tip_a() -> StoreWithTipA {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let indexer = indexer_for_live_write_test(store.clone());
            store
                .set_secondary_epoch_reward(61_369_863_013_698)
                .unwrap();
            seed_pre_parent_header(store.as_ref());
            assert_floor_header_seeded(store.as_ref());

            // A is canonical when it is written.
            write_live_block(
                &indexer,
                block(
                    FORK_POINT,
                    AR_DEPOSIT,
                    vec![cellbase_tx(0xc0, FUNDING_CAPACITY)],
                ),
            )
            .await
            .unwrap();
            let orphan_spend = [0xa2u8; 32];
            write_live_block(
                &indexer,
                block(
                    ORPHAN_TIP,
                    AR_DEPOSIT,
                    vec![
                        cellbase_tx(0xa1, CELLBASE_CAPACITY),
                        transfer_tx(0xa2, 0xc0, FUNDING_CAPACITY - FEE, lock_script_b()),
                    ],
                ),
            )
            .await
            .unwrap();
            let hash_a = block_hash(ORPHAN_TIP);
            assert_eq!(
                store_tip(&store),
                Some((i64::try_from(ORPHAN_TIP).unwrap(), hash_a.to_vec())),
                "fixture: the store's tip is A"
            );
            StoreWithTipA {
                store,
                indexer,
                hash_a,
                orphan_spend,
                dir,
            }
        }

        fn store_tip(store: &CkbadgerStore) -> Option<(i64, Vec<u8>)> {
            store
                .get_sync_tip_block()
                .unwrap()
                .map(|(number, header)| (number, header.hash))
        }

        /// Point the indexer at the node chain store, as `Indexer::new` does,
        /// with a short poll so the writer's idle branch runs every 100 ms.
        /// What `attach_node` gives the indexer besides the node chain store.
        struct AttachedNode {
            /// The node's JSON-RPC endpoint. It records every call and
            /// answers each with a null result.
            rpc: wiremock::MockServer,
            _incident_dir: tempfile::TempDir,
        }

        async fn attach_node(indexer: &mut Indexer, node_dir: &std::path::Path) -> AttachedNode {
            indexer.ckb_store = Some(Arc::new(
                CkbChainReader::open(node_dir.to_str().unwrap())
                    .expect("open the node chain store as the indexer does"),
            ));
            indexer.config.poll_interval_ms = 50;
            let rpc = wiremock::MockServer::start().await;
            wiremock::Mock::given(wiremock::matchers::method("POST"))
                .respond_with(
                    wiremock::ResponseTemplate::new(200).set_body_json(
                        serde_json::json!({"jsonrpc": "2.0", "id": 1, "result": null}),
                    ),
                )
                .mount(&rpc)
                .await;
            indexer.rpc = CkbRpcClient::new(rpc.uri());
            let incident_dir = tempfile::tempdir().unwrap();
            indexer.incident_dir = incident_dir.path().to_path_buf();
            AttachedNode {
                rpc,
                _incident_dir: incident_dir,
            }
        }

        /// How many `get_transaction` calls the indexer made to the node:
        /// the parser's unresolved-input RPC probe is the only caller.
        async fn node_get_transaction_calls(node: &AttachedNode) -> usize {
            node.rpc
                .received_requests()
                .await
                .expect("the mock node records requests")
                .iter()
                .filter(|request| {
                    serde_json::from_slice::<serde_json::Value>(&request.body)
                        .ok()
                        .and_then(|body| body.get("method").cloned())
                        == Some(serde_json::json!("get_transaction"))
                })
                .count()
        }

        struct OrphanTipScenario {
            store: Arc<CkbadgerStore>,
            indexer: Indexer,
            hash_a: [u8; 32],
            orphan_spend: [u8; 32],
            b_spend_hash: [u8; 32],
            c_spend_hash: Option<[u8; 32]>,
            node: AttachedNode,
            _dirs: Vec<tempfile::TempDir>,
        }

        /// Store: P and A. Node: P, then B (101, also spending P's cellbase)
        /// and C (102, child of B).
        async fn orphan_tip_scenario(next: NextBlock) -> OrphanTipScenario {
            let StoreWithTipA {
                store,
                mut indexer,
                hash_a,
                orphan_spend,
                dir,
            } = store_with_tip_a().await;

            // The node replaced A with B and built C on B.
            let b_spend = node_tx(transfer_tx(
                0,
                0xc0,
                FUNDING_CAPACITY - FEE,
                lock_script_c(),
            ));
            let b_spend_hash = hex32(&b_spend.hash);
            let mut c_transactions = vec![node_cellbase(NEXT_BLOCK, CELLBASE_CAPACITY)];
            let c_spend_hash = match next {
                NextBlock::SpendsReplacementOutput => {
                    let mut c_spend =
                        transfer_tx(0, 0, FUNDING_CAPACITY - 2 * FEE, lock_script_b());
                    c_spend.inputs[0].previous_output.tx_hash = b_spend.hash.clone();
                    let c_spend = node_tx(c_spend);
                    let hash = hex32(&c_spend.hash);
                    c_transactions.push(c_spend);
                    Some(hash)
                }
                NextBlock::CellbaseOnly => None,
            };
            let block_b = node_block(
                ORPHAN_TIP,
                hash_b(),
                block_hash(FORK_POINT),
                vec![node_cellbase(ORPHAN_TIP, CELLBASE_CAPACITY), b_spend],
            );
            let block_c = node_block(NEXT_BLOCK, hash_c(), hash_b(), c_transactions);
            let node_dir = tempfile::tempdir().unwrap();
            let node = NodeChain::create(node_dir.path());
            node.put_canonical_hash(FLOOR_BLOCK, block_hash(FLOOR_BLOCK));
            node.put_canonical_hash(FORK_POINT, block_hash(FORK_POINT));
            node.put_block(&block_b);
            node.put_block(&block_c);
            node.set_tip(hash_c());
            node.close();
            let node = attach_node(&mut indexer, node_dir.path()).await;

            OrphanTipScenario {
                store,
                indexer,
                hash_a,
                orphan_spend,
                b_spend_hash,
                c_spend_hash,
                node,
                _dirs: vec![dir, node_dir],
            }
        }

        /// The parser's whole unresolved-input budget, in wall-clock time.
        fn parser_budget() -> Duration {
            Duration::from_millis(
                u64::try_from(PARSER_UNRESOLVED_MAX_RETRIES).unwrap()
                    * PARSER_UNRESOLVED_RETRY_DELAY_MS,
            )
        }

        /// Run the real pipeline until the store's tip is the node's C, then
        /// shut it down. The deadline outlasts the parser's budget, so a
        /// parser that gives up surfaces as the pipeline's own error.
        async fn run_pipeline_until_store_follows_node(scenario: &OrphanTipScenario) -> Duration {
            let store = &scenario.store;
            let indexer = &scenario.indexer;
            let deadline = parser_budget() + Duration::from_secs(60);
            let started = Instant::now();
            let pipeline = indexer.run_pipeline();
            tokio::pin!(pipeline);
            let outcome: std::result::Result<(), String> = loop {
                tokio::select! {
                    result = &mut pipeline => {
                        break Err(format!(
                            "the pipeline exited after {:?} while the store still held block {:?} \
                             instead of reorganizing onto the node's chain: {:?}",
                            started.elapsed(),
                            store_tip(store).map(|(n, h)| (n, hex::encode(h))),
                            result
                        ));
                    }
                    _ = tokio::time::sleep(Duration::from_millis(50)) => {
                        let tip = store_tip(store);
                        if tip == Some((i64::try_from(NEXT_BLOCK).unwrap(), hash_c().to_vec())) {
                            break Ok(());
                        }
                        if started.elapsed() > deadline {
                            break Err(format!(
                                "no reorg after {:?}: store tip {:?}",
                                started.elapsed(),
                                tip.map(|(n, h)| (n, hex::encode(h)))
                            ));
                        }
                    }
                }
            };
            let elapsed = started.elapsed();
            if let Err(failure) = outcome {
                panic!("{failure}");
            }
            indexer.shutdown.request();
            pipeline
                .await
                .expect("the pipeline stops cleanly on shutdown");
            elapsed
        }

        /// The store now holds the node's chain: A rolled back to the fork
        /// point, B and C written, and the fetcher was reset to refetch.
        fn assert_store_follows_node(scenario: &OrphanTipScenario) {
            let store = &scenario.store;
            assert!(
                scenario.indexer.pipeline_reset_epoch.load(Ordering::SeqCst) >= 1,
                "the fetcher was reset to refetch from the fork point"
            );
            let event = store
                .get_latest_reorg_event()
                .unwrap()
                .expect("the writer recorded the reorg")
                .event;
            assert_eq!(
                (
                    event.fork_point,
                    event.old_tip,
                    event.old_tip_hash.as_slice()
                ),
                (
                    i64::try_from(FORK_POINT).unwrap(),
                    i64::try_from(ORPHAN_TIP).unwrap(),
                    scenario.hash_a.as_slice()
                ),
                "rolled back from orphan A to the fork point"
            );
            assert_eq!(
                store
                    .get_block_header(i64::try_from(ORPHAN_TIP).unwrap())
                    .unwrap()
                    .map(|h| h.hash),
                Some(hash_b().to_vec()),
                "block 101 is now the node's B"
            );
            assert_eq!(store.get_tx_location(&scenario.orphan_spend).unwrap(), None);
            assert_eq!(
                store.get_tx_location(&scenario.b_spend_hash).unwrap(),
                Some((i64::try_from(ORPHAN_TIP).unwrap(), 1))
            );
            let block = |n: u64| i64::try_from(n).unwrap();
            assert_eq!(
                cell_state(store, [0xc0u8; 32], 0),
                CellState::Consumed {
                    at_block: block(ORPHAN_TIP),
                    by_tx: scenario.b_spend_hash
                },
                "P's cellbase output is spent by B's transfer, not A's"
            );
            assert_eq!(
                cell_state(store, scenario.orphan_spend, 0),
                CellState::Absent,
                "A's output is gone with A"
            );
            match scenario.c_spend_hash {
                Some(c_spend_hash) => {
                    assert_eq!(
                        store.get_tx_location(&c_spend_hash).unwrap(),
                        Some((block(NEXT_BLOCK), 1))
                    );
                    assert_eq!(
                        cell_state(store, scenario.b_spend_hash, 0),
                        CellState::Consumed {
                            at_block: block(NEXT_BLOCK),
                            by_tx: c_spend_hash
                        },
                        "B's output is spent by C"
                    );
                    assert_eq!(cell_state(store, c_spend_hash, 0), CellState::Live);
                }
                None => assert_eq!(cell_state(store, scenario.b_spend_hash, 0), CellState::Live),
            }
        }

        fn scoped_test_log() -> tracing::subscriber::DefaultGuard {
            tracing::subscriber::set_default(
                tracing_subscriber::fmt()
                    .with_test_writer()
                    .with_ansi(false)
                    .with_max_level(tracing::Level::INFO)
                    .finish(),
            )
        }

        /// The production failure, end to end. The fetcher starts at 102;
        /// C's input exists only in B, which the store never saw.
        ///
        /// Before the fix the parser waited for "writer progress" that could
        /// never come, gave up after its 240-retry budget, and the pipeline
        /// terminated with `parser_reason=unresolved input cells after max
        /// retries`, while the writer, which never received a batch, never
        /// compared the store's tip with the node.
        #[tokio::test]
        async fn parser_hands_an_orphaned_tip_to_the_writer_instead_of_exhausting_its_budget() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let _log = scoped_test_log();
            let scenario = orphan_tip_scenario(NextBlock::SpendsReplacementOutput).await;

            let elapsed = run_pipeline_until_store_follows_node(&scenario).await;

            assert!(
                elapsed < parser_budget(),
                "the reorg must land before the parser could have spent its budget: {elapsed:?}"
            );
            assert_store_follows_node(&scenario);
            // The node can say nothing useful about outputs of a block the
            // store never indexed; asking it is pure load while the parser
            // waits, which a deep-fork pause can make indefinite.
            assert_eq!(
                node_get_transaction_calls(&scenario.node).await,
                0,
                "no node RPC probe while the orphaned tip waits for the writer"
            );
        }

        /// The same orphaned tip when the node's next block needs nothing from
        /// B: the parser resolves the batch, and the writer's stale-fork check
        /// (first block's parent is not the stored tip) runs the reorg. This
        /// path predates the fix and shares its post-reorg sequence.
        #[tokio::test]
        async fn writer_stale_fork_check_reorganizes_when_the_next_batch_resolves() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let _log = scoped_test_log();
            let scenario = orphan_tip_scenario(NextBlock::CellbaseOnly).await;

            run_pipeline_until_store_follows_node(&scenario).await;

            assert_store_follows_node(&scenario);
        }

        /// The node still holds A at 101: it switched back after the parser's
        /// batch was fetched, so it is the batch, not the store, that is
        /// stale. The writer's check finds no divergence, leaves the store
        /// alone, and resets the pipeline so the fetcher reads the node again.
        #[tokio::test]
        async fn requested_reorg_check_without_divergence_only_resets_the_pipeline() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let _log = scoped_test_log();
            let StoreWithTipA {
                store,
                mut indexer,
                hash_a,
                orphan_spend,
                dir: _dir,
            } = store_with_tip_a().await;
            let node_dir = tempfile::tempdir().unwrap();
            let node = NodeChain::create(node_dir.path());
            node.put_canonical_hash(FLOOR_BLOCK, block_hash(FLOOR_BLOCK));
            node.put_canonical_hash(FORK_POINT, block_hash(FORK_POINT));
            node.put_canonical_hash(ORPHAN_TIP, hash_a);
            node.set_tip(hash_a);
            node.close();
            let _node = attach_node(&mut indexer, node_dir.path()).await;

            let committed_tip = AtomicI64::new(i64::try_from(FORK_POINT).unwrap());
            let (stale_batch_tx, mut parse_rx) = tokio::sync::mpsc::channel::<u64>(4);
            stale_batch_tx.send(NEXT_BLOCK).await.unwrap();
            let pending_txs = AtomicU64::new(7);
            let report = crate::sync::diagnostics::OrphanedTipReport {
                batch_epoch: 0,
                start_block: NEXT_BLOCK,
                first_parent_hash: hash_b().to_vec(),
            };
            let mut streak = crate::sync::diagnostics::NoDivergenceStreak::default();

            indexer
                .run_parser_requested_reorg_check(
                    &report,
                    &committed_tip,
                    &mut parse_rx,
                    &pending_txs,
                    &mut streak,
                )
                .await
                .expect("a check that finds no divergence succeeds");

            assert_eq!(
                indexer.pipeline_reset_epoch.load(Ordering::SeqCst),
                1,
                "the pipeline was reset so the stale batch is dropped and refetched"
            );
            assert!(
                parse_rx.try_recv().is_err(),
                "queued parsed batches drained"
            );
            assert_eq!(pending_txs.load(Ordering::Relaxed), 0);
            assert_eq!(
                store_tip(&store),
                Some((i64::try_from(ORPHAN_TIP).unwrap(), hash_a.to_vec())),
                "the store keeps A"
            );
            assert!(store.get_latest_reorg_event().unwrap().is_none());
            assert_eq!(
                store.get_tx_location(&orphan_spend).unwrap(),
                Some((i64::try_from(ORPHAN_TIP).unwrap(), 1))
            );
            assert_eq!(
                committed_tip.load(Ordering::SeqCst),
                i64::try_from(FORK_POINT).unwrap(),
                "nothing was rolled back, so the parser cache keeps its committed tip"
            );
        }

        /// The parser-requested check lands on a fork deeper than
        /// `DEEP_FORK_DEPTH`: the store and the node disagree at the bounded
        /// search floor too. Like the stale-fork branch, the writer records the
        /// deep fork, resets the pipeline, drains, and pauses 30 s; nothing is
        /// rolled back. Tokio time is paused, so the pause costs nothing.
        #[tokio::test]
        async fn requested_reorg_check_on_a_deep_fork_records_it_and_pauses() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let _log = scoped_test_log();
            let StoreWithTipA {
                store,
                mut indexer,
                hash_a,
                orphan_spend,
                dir: _dir,
            } = store_with_tip_a().await;
            let node_dir = tempfile::tempdir().unwrap();
            let node = NodeChain::create(node_dir.path());
            node.put_canonical_hash(FLOOR_BLOCK, [0xddu8; 32]);
            node.put_canonical_hash(ORPHAN_TIP, hash_b());
            node.set_tip(hash_b());
            node.close();
            let _node = attach_node(&mut indexer, node_dir.path()).await;

            let committed_tip = AtomicI64::new(i64::try_from(FORK_POINT).unwrap());
            let (stale_batch_tx, mut parse_rx) = tokio::sync::mpsc::channel::<u64>(4);
            stale_batch_tx.send(NEXT_BLOCK).await.unwrap();
            let pending_txs = AtomicU64::new(7);
            let report = crate::sync::diagnostics::OrphanedTipReport {
                batch_epoch: 0,
                start_block: NEXT_BLOCK,
                first_parent_hash: hash_b().to_vec(),
            };
            let mut streak = crate::sync::diagnostics::NoDivergenceStreak::default();

            tokio::time::pause();
            let started = tokio::time::Instant::now();
            indexer
                .run_parser_requested_reorg_check(
                    &report,
                    &committed_tip,
                    &mut parse_rx,
                    &pending_txs,
                    &mut streak,
                )
                .await
                .expect("a deep fork pauses instead of failing");

            assert!(
                started.elapsed() >= Duration::from_secs(30),
                "the writer pauses 30 s, as the stale-fork branch does"
            );
            assert_eq!(indexer.pipeline_reset_epoch.load(Ordering::SeqCst), 1);
            assert!(
                parse_rx.try_recv().is_err(),
                "queued parsed batches drained"
            );
            assert_eq!(pending_txs.load(Ordering::Relaxed), 0);
            let deep_fork = indexer
                .repo
                .get_deep_fork_info()
                .unwrap()
                .expect("the deep fork is recorded for the operator");
            assert_eq!(
                (
                    deep_fork.fork_point,
                    deep_fork.db_tip,
                    deep_fork.chain_tip_hash.as_slice()
                ),
                (
                    i64::try_from(FLOOR_BLOCK).unwrap(),
                    i64::try_from(ORPHAN_TIP).unwrap(),
                    hash_b().as_slice()
                )
            );
            assert!(indexer.repo.has_unresolved_deep_fork().unwrap());
            assert_eq!(
                store_tip(&store),
                Some((i64::try_from(ORPHAN_TIP).unwrap(), hash_a.to_vec())),
                "a deep fork rolls nothing back"
            );
            let event = store
                .get_latest_reorg_event()
                .unwrap()
                .expect("the deep fork is logged as a reorg event")
                .event;
            assert_eq!(
                (event.kind, event.orphaned_blocks),
                (ckbadger_store::types::ReorgEventKind::Deep, 0)
            );
            assert_eq!(
                store.get_tx_location(&orphan_spend).unwrap(),
                Some((i64::try_from(ORPHAN_TIP).unwrap(), 1))
            );
            assert_eq!(
                committed_tip.load(Ordering::SeqCst),
                i64::try_from(FORK_POINT).unwrap()
            );
        }

        /// A node whose block 102 does not extend its own block 101: the
        /// store holds A at 101 and so does the node, but 102 names B as its
        /// parent. No reorg check can find a divergence, so before the fix
        /// the writer reset the pipeline every couple of seconds, forever.
        async fn inconsistent_node(
            next: NextBlock,
        ) -> (StoreWithTipA, AttachedNode, tempfile::TempDir) {
            let mut seeded = store_with_tip_a().await;
            let mut c_transactions = vec![node_cellbase(NEXT_BLOCK, CELLBASE_CAPACITY)];
            match next {
                NextBlock::SpendsReplacementOutput => {
                    // An input no store and no batch holds, like B's output.
                    c_transactions.push(node_tx(transfer_tx(
                        0,
                        0xee,
                        FUNDING_CAPACITY - FEE,
                        lock_script_b(),
                    )));
                }
                NextBlock::CellbaseOnly => {}
            }
            let block_c = node_block(NEXT_BLOCK, hash_c(), hash_b(), c_transactions);
            let node_dir = tempfile::tempdir().unwrap();
            let node = NodeChain::create(node_dir.path());
            node.put_canonical_hash(FLOOR_BLOCK, block_hash(FLOOR_BLOCK));
            node.put_canonical_hash(FORK_POINT, block_hash(FORK_POINT));
            node.put_canonical_hash(ORPHAN_TIP, seeded.hash_a);
            node.put_block(&block_c);
            node.set_tip(hash_c());
            node.close();
            let attached = attach_node(&mut seeded.indexer, node_dir.path()).await;
            (seeded, attached, node_dir)
        }

        /// Run the pipeline until it stops on its own and return its error.
        async fn run_pipeline_until_it_stops(indexer: &Indexer) -> anyhow::Error {
            let deadline = Duration::from_secs(60);
            let pipeline = indexer.run_pipeline();
            match tokio::time::timeout(deadline, pipeline).await {
                Ok(Ok(())) => panic!("the pipeline returned Ok without a shutdown request"),
                Ok(Err(error)) => error,
                Err(_) => panic!(
                    "the pipeline was still running after {deadline:?}: {} pipeline resets and \
                     counting, the store tip still {:?}",
                    indexer.pipeline_reset_epoch.load(Ordering::SeqCst),
                    store_tip(indexer.writer.store()).map(|(n, h)| (n, hex::encode(h)))
                ),
            }
        }

        fn assert_no_divergence_bail(error: &anyhow::Error, seeded: &StoreWithTipA, source: &str) {
            let message = format!("{error:#}");
            for expected in [
                "10 consecutive reorg checks found no divergence".to_string(),
                format!(
                    "db_tip={ORPHAN_TIP}, stored_hash=0x{}",
                    hex::encode(seeded.hash_a)
                ),
                format!(
                    "the {source} batch starting at block {NEXT_BLOCK} names parent 0x{}",
                    hex::encode(hash_b())
                ),
            ] {
                assert!(
                    message.contains(&expected),
                    "missing `{expected}` in: {message}"
                );
            }
            assert_eq!(
                store_tip(&seeded.store),
                Some((i64::try_from(ORPHAN_TIP).unwrap(), seeded.hash_a.to_vec())),
                "nothing was rolled back"
            );
            assert!(seeded.store.get_latest_reorg_event().unwrap().is_none());
            assert_one_no_divergence_incident(&seeded.indexer, &message);
        }

        /// The bail leaves an incident record, as a dying worker does: crash
        /// triage reads these files, and a supervisor restarting into the same
        /// bail must not leave the operator with nothing but a log tail.
        fn assert_one_no_divergence_incident(indexer: &Indexer, bail: &str) {
            let incidents: Vec<serde_json::Value> = std::fs::read_dir(&indexer.incident_dir)
                .expect("the incidents dir exists")
                .map(|entry| {
                    let path = entry.expect("incident dir entry").path();
                    serde_json::from_slice(&std::fs::read(&path).expect("read incident file"))
                        .expect("incident file is JSON")
                })
                .filter(|report: &serde_json::Value| {
                    report["reason"] == serde_json::json!("pipeline_no_divergence_loop")
                })
                .collect();
            assert_eq!(
                incidents.len(),
                1,
                "exactly one pipeline_no_divergence_loop incident in {}",
                indexer.incident_dir.display()
            );
            let detail = incidents[0]["detail"]
                .as_str()
                .expect("incident detail is text");
            assert!(
                detail.contains(bail),
                "the incident carries the bail text: {detail}"
            );
        }

        #[tokio::test]
        async fn inconsistent_node_stops_the_pipeline_through_the_parser_requested_check() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let _log = scoped_test_log();
            let (seeded, _node, _node_dir) =
                inconsistent_node(NextBlock::SpendsReplacementOutput).await;

            let error = run_pipeline_until_it_stops(&seeded.indexer).await;

            assert_no_divergence_bail(&error, &seeded, "parser-reported orphaned tip");
        }

        #[tokio::test]
        async fn inconsistent_node_stops_the_pipeline_through_the_stale_fork_check() {
            let _guard =
                crate::db::writer::activities::test_detector_override::without_extra_detectors();
            let _log = scoped_test_log();
            let (seeded, _node, _node_dir) = inconsistent_node(NextBlock::CellbaseOnly).await;

            let error = run_pipeline_until_it_stops(&seeded.indexer).await;

            assert_no_divergence_bail(&error, &seeded, "stale-fork");
        }
    }
}
