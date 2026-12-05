use std::borrow::Cow;

use anyhow::{anyhow, Context, Result};

use ckbadger_store::types::LiveCellSummary;

use rustc_hash::{FxBuildHasher, FxHashSet};

use super::facts::{
    CellFacts, CellProtocolFacts, DaoCellState, DaoCompensationArs, FactsArena, OutPointKey,
    Reread, ResolvedInputFacts, ResolvedTxFacts,
};
use super::interner::{FrozenIdentityView, IdentityLiveness};
use super::live_cells::{ConsumeContext, LiveCellExtras, LiveCellOwner, LiveCellSlot};
use crate::parser::dao::UnpairedWithdrawingCellError;
use crate::parser::protocol_cell::{reads_back_with_consumed_side, ItemStandard};
use crate::parser::DaoParser;
use crate::sync::types::InternId;

#[derive(Debug, Default)]
pub(crate) struct BulkSequencer {
    live_cells: LiveCellOwner,
    /// The block-end live-cell summary of the last block resolved.
    last_live_cell_summary: Option<LiveCellSummary>,
    /// The live cells an item protocol's read refused (the unreadable-protocol
    /// marker's cells; protocol infrastructure is not one): a transaction
    /// that consumes one of them under a frozen item's type script reads the
    /// item back with its consumed side (store layout 15). Empty, and asked
    /// of no input, on a chain with no such cell.
    unread_cells: FxHashSet<OutPointKey>,
    /// Each frozen item's frozen state, recorded at its freeze
    /// (`facts::freeze_inputs`) and ended at the item's next readable
    /// creation ([`Self::end_freeze_records`]), where the object reducer's
    /// insert finds its row frozen and clears the mark: so a record exists
    /// exactly while its item's row carries the unread mark. Asked only
    /// while it holds one: never on a chain with no frozen item.
    frozen: hashbrown::HashMap<FrozenKey, FrozenRecord, FxBuildHasher>,
}

/// A frozen item's state as its freeze recorded it.
#[derive(Debug, Clone)]
struct FrozenRecord {
    facts: CellProtocolFacts,
    mark: ckbadger_store::UnreadMark,
    owner_lock_hash: [u8; 32],
}

/// The key of a freeze record: the frozen item's standard and id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FrozenKey {
    standard: ItemStandard,
    id: Box<[u8]>,
}

/// A created item's key borrowed from its facts, which finds its freeze
/// record without allocating an id: it hashes as [`FrozenKey`] does (the
/// same fields in the same order; an id slice hashes as the boxed one).
#[derive(Hash)]
struct FrozenKeyRef<'a> {
    standard: ItemStandard,
    id: &'a [u8],
}

impl hashbrown::Equivalent<FrozenKey> for FrozenKeyRef<'_> {
    fn equivalent(&self, key: &FrozenKey) -> bool {
        self.standard == key.standard && self.id == &*key.id
    }
}

impl BulkSequencer {
    /// Resolve without the interner's view (tests and test materializers):
    /// a chain whose items freeze needs [`Self::resolve_with_view`].
    pub(crate) fn resolve<'a>(
        &mut self,
        arena: &'a FactsArena,
    ) -> Result<Vec<ResolvedTxFacts<'a>>> {
        self.resolve_inner(arena, None, None)
    }

    /// Resolve with the interner's view, which keeps a frozen item's holder.
    pub(crate) fn resolve_with_view<'a>(
        &mut self,
        arena: &'a FactsArena,
        view: &FrozenIdentityView,
    ) -> Result<Vec<ResolvedTxFacts<'a>>> {
        self.resolve_inner(arena, None, Some(view))
    }

    pub(crate) fn resolve_with_liveness<'a>(
        &mut self,
        arena: &'a FactsArena,
        liveness: &mut IdentityLiveness,
        view: &FrozenIdentityView,
    ) -> Result<Vec<ResolvedTxFacts<'a>>> {
        self.resolve_inner(arena, Some(liveness), Some(view))
    }

    fn resolve_inner<'a>(
        &mut self,
        arena: &'a FactsArena,
        mut liveness: Option<&mut IdentityLiveness>,
        view: Option<&FrozenIdentityView>,
    ) -> Result<Vec<ResolvedTxFacts<'a>>> {
        validate_block_partition(arena, self.last_live_cell_summary.as_ref())?;
        let mut resolved_txs = Vec::with_capacity(arena.txs.len());
        let mut next_block_index = 0usize;

        for (tx_position, tx) in arena.txs.iter().enumerate() {
            let block = arena.blocks.get(next_block_index).ok_or_else(|| {
                anyhow!(
                    "bulk sequencer transaction is not covered by a block: tx_position={} blocks={}",
                    tx_position,
                    arena.blocks.len(),
                )
            })?;
            if tx.block_number != block.number || tx.block_hash != block.hash {
                return Err(anyhow!(
                    "bulk live-cell summary tx/block mismatch: block={} block_hash=0x{} tx_block={} tx_block_hash=0x{} tx=0x{} tx_index={}",
                    block.number,
                    hex::encode(block.hash),
                    tx.block_number,
                    hex::encode(tx.block_hash),
                    hex::encode(tx.hash),
                    tx.tx_index,
                ));
            }
            let mut resolved_inputs = Vec::with_capacity(tx.input_outpoints.len());

            if !tx.is_cellbase {
                for (input_position, outpoint) in tx.input_outpoints.iter().enumerate() {
                    let input_index = i32::try_from(input_position).map_err(|_| {
                        anyhow!(
                            "input index exceeds i32: tx=0x{} tx_index={} input_index={}",
                            hex::encode(tx.hash),
                            tx.tx_index,
                            input_position
                        )
                    })?;
                    let resolved = self.live_cells.consume(
                        outpoint,
                        &ConsumeContext {
                            block_number: tx.block_number,
                            tx_hash: tx.hash,
                            tx_index: tx.tx_index,
                            input_index,
                        },
                    )?;
                    if let Some(liveness) = liveness.as_deref_mut() {
                        release_input_identities(liveness, &resolved).with_context(|| {
                            format!(
                                "failed to release consumed live-cell identities: block={} tx=0x{} tx_index={} input_index={} outpoint=0x{}:{}",
                                tx.block_number,
                                hex::encode(tx.hash),
                                tx.tx_index,
                                input_index,
                                hex::encode(outpoint.tx_hash),
                                outpoint.index,
                            )
                        })?;
                    }
                    resolved_inputs.push(resolved);
                }
            }

            let outputs = arena.cells.get(tx.output_range.clone()).ok_or_else(|| {
                anyhow!(
                    "tx output range out of bounds: block={} tx=0x{} tx_index={} output_start={} output_end={} arena_cells={}",
                    tx.block_number,
                    hex::encode(tx.hash),
                    tx.tx_index,
                    tx.output_range.start,
                    tx.output_range.end,
                    arena.cells.len()
                )
            })?;

            // The unreadable cells the transaction consumes, by type script
            // (store layout 15, the way back): asked only while the chain
            // holds one.
            let mut unread_inputs = Vec::new();
            if !self.unread_cells.is_empty() {
                for input in &resolved_inputs {
                    if input.protocol_facts.is_none() && self.unread_cells.remove(&input.outpoint) {
                        unread_inputs.push(input.type_script_hash_id.ok_or_else(|| {
                            anyhow!(
                                "a consumed unreadable protocol cell has no type script: block={} tx=0x{} outpoint=0x{}:{}",
                                tx.block_number,
                                hex::encode(tx.hash),
                                hex::encode(input.outpoint.tx_hash),
                                input.outpoint.index
                            )
                        })?);
                    }
                }
            }

            // The freeze rule (store layout 15): a transaction whose facts
            // carry an unreadable output moves the facts of each input whose
            // item it leaves unread to its `TxUnread`; every other
            // transaction pays this one branch.
            let mut unread = tx.unread.clone();
            if let Some(unread) = unread.as_mut() {
                super::facts::freeze_inputs(
                    unread,
                    &mut resolved_inputs,
                    outputs,
                    tx.block_number,
                    tx.tx_index,
                    &tx.hash,
                    view,
                )?;
                for frozen in &unread.frozen {
                    if let Some((standard, id)) = frozen.facts.item_key() {
                        let key = FrozenKey {
                            standard,
                            id: id.into(),
                        };
                        // An item frozen again while frozen keeps its first
                        // freeze's record, its mark as the reducer's row's
                        // (`UnreadMark::after_freeze`: the second frozen
                        // cell's capacities beside the first's).
                        match self.frozen.get_mut(&key) {
                            Some(record) => {
                                record.mark = record.mark.frozen_again(frozen.mark)?;
                            }
                            None => {
                                self.frozen.insert(
                                    key,
                                    FrozenRecord {
                                        facts: frozen.facts.clone(),
                                        mark: frozen.mark,
                                        owner_lock_hash: frozen.owner_lock_hash,
                                    },
                                );
                            }
                        }
                    }
                }
            }
            // The way back (store layout 15): the freeze records this
            // transaction's readable creations end, and the frozen items it
            // reads back with their consumed side. Asked only while a record
            // exists (one branch a transaction on a chain with none).
            if !self.frozen.is_empty() {
                let rereads =
                    self.end_freeze_records(&unread_inputs, &resolved_inputs, outputs, tx)?;
                if !rereads.is_empty() {
                    unread.get_or_insert_with(Box::default).rereads = rereads;
                }
            }

            let request_output_ars = resolve_request_output_ars(
                outputs,
                &resolved_inputs,
                tx.block_number,
                tx.hash,
                tx.tx_index,
                tx.block_dao_ar,
            )?;
            for (output_pos, cell) in outputs.iter().enumerate() {
                if let Some(liveness) = liveness.as_deref_mut() {
                    retain_cell_identities(liveness, cell).with_context(|| {
                        format!(
                            "failed to retain created live-cell identities: block={} tx=0x{} tx_index={} outpoint=0x{}:{}",
                            tx.block_number,
                            hex::encode(tx.hash),
                            tx.tx_index,
                            hex::encode(cell.outpoint.tx_hash),
                            cell.outpoint.index,
                        )
                    })?;
                }
                self.live_cells.insert_created(
                    cell.outpoint,
                    LiveCellSlot::from_cell_facts(cell)?,
                    LiveCellExtras::from_cell_facts(cell, request_output_ars[output_pos]),
                    super::facts::CellProtocolFacts::kept_while_live(&cell.protocol_facts),
                )?;
            }
            // The cells the read refused (protocol infrastructure aside),
            // which a later transaction may consume to read a frozen item
            // back.
            if let Some(unread) = tx.unread.as_deref() {
                for (index, cell) in &unread.outputs {
                    if cell.infrastructure {
                        continue;
                    }
                    let output = usize::try_from(*index)
                        .ok()
                        .and_then(|index| outputs.get(index))
                        .ok_or_else(|| {
                            anyhow!(
                                "an unreadable output lies outside its transaction: tx=0x{} output_index={index}",
                                hex::encode(tx.hash)
                            )
                        })?;
                    self.unread_cells.insert(output.outpoint);
                }
            }

            resolved_txs.push(ResolvedTxFacts {
                tx_hash: tx.hash,
                block_number: tx.block_number,
                block_hash: tx.block_hash,
                timestamp_ms: tx.timestamp_ms,
                chain_time_ms: tx.chain_time_ms,
                block_dao_ar: tx.block_dao_ar,
                tx_index: tx.tx_index,
                dotbit_action: tx.dotbit_action.clone(),
                resolved_inputs,
                cells: Cow::Borrowed(outputs),
                unread,
            });

            let processed_txs = tx_position.checked_add(1).ok_or_else(|| {
                anyhow!(
                    "bulk sequencer processed transaction count overflow: tx_position={}",
                    tx_position
                )
            })?;
            if processed_txs == block.tx_range.end {
                self.last_live_cell_summary =
                    Some(self.live_cells.summary(block.number, &block.hash)?);
                next_block_index = next_block_index.checked_add(1).ok_or_else(|| {
                    anyhow!(
                        "bulk sequencer block index overflow: block_index={}",
                        next_block_index
                    )
                })?;
            }
        }

        if next_block_index != arena.blocks.len() {
            return Err(anyhow!(
                "bulk sequencer did not finalize every block summary: finalized_blocks={} arena_blocks={} txs={}",
                next_block_index,
                arena.blocks.len(),
                arena.txs.len(),
            ));
        }

        Ok(resolved_txs)
    }

    pub(crate) fn live_count(&self) -> usize {
        self.live_cells.live_count()
    }

    pub(crate) fn live_slots(
        &self,
    ) -> impl Iterator<Item = (&super::facts::OutPointKey, &super::live_cells::LiveCellSlot)> {
        self.live_cells.live_slots()
    }

    /// The live cell at `outpoint`, if it is live: the run's live set, the
    /// one the final snapshot writes the live markers from.
    pub(crate) fn live_slot(
        &self,
        outpoint: &super::facts::OutPointKey,
    ) -> Option<&super::live_cells::LiveCellSlot> {
        self.live_cells.live_slot(outpoint)
    }

    pub(crate) fn live_cells_bytes(&self) -> u64 {
        self.live_cells.estimated_bytes() + std::mem::size_of::<Option<LiveCellSummary>>() as u64
    }

    pub(crate) fn last_live_cell_summary(&self) -> Option<&LiveCellSummary> {
        self.last_live_cell_summary.as_ref()
    }
}

fn validate_block_partition(
    arena: &FactsArena,
    previous_summary: Option<&LiveCellSummary>,
) -> Result<()> {
    if arena.blocks.is_empty() {
        if arena.txs.is_empty() {
            return Ok(());
        }
        return Err(anyhow!(
            "bulk sequencer has transactions without blocks: txs={}",
            arena.txs.len()
        ));
    }

    let mut expected_tx_start = 0usize;
    let mut previous_number = previous_summary.map(|summary| summary.tip_block_number);
    for block in &arena.blocks {
        if block.tx_range.start != expected_tx_start
            || block.tx_range.end <= block.tx_range.start
            || block.tx_range.end > arena.txs.len()
        {
            return Err(anyhow!(
                "invalid bulk block transaction partition: block={} range={}..{} expected_start={} arena_txs={}",
                block.number,
                block.tx_range.start,
                block.tx_range.end,
                expected_tx_start,
                arena.txs.len(),
            ));
        }
        let actual_tx_count = block.tx_range.end - block.tx_range.start;
        let declared_tx_count = usize::try_from(block.transactions_count).map_err(|_| {
            anyhow!(
                "negative bulk block transaction count: block={} transactions_count={}",
                block.number,
                block.transactions_count,
            )
        })?;
        if declared_tx_count != actual_tx_count {
            return Err(anyhow!(
                "bulk block transaction count/range mismatch: block={} transactions_count={} range_count={}",
                block.number,
                declared_tx_count,
                actual_tx_count,
            ));
        }
        if let Some(previous_number) = previous_number {
            let expected_number = previous_number.checked_add(1).ok_or_else(|| {
                anyhow!(
                    "bulk live-cell summary block number overflow after block {}",
                    previous_number
                )
            })?;
            if block.number != expected_number {
                return Err(anyhow!(
                    "non-contiguous bulk live-cell summary block sequence: previous_block={} expected_block={} actual_block={}",
                    previous_number,
                    expected_number,
                    block.number,
                ));
            }
        }
        expected_tx_start = block.tx_range.end;
        previous_number = Some(block.number);
    }

    if expected_tx_start != arena.txs.len() {
        return Err(anyhow!(
            "bulk sequencer block ranges do not cover all transactions: covered_txs={} arena_txs={}",
            expected_tx_start,
            arena.txs.len(),
        ));
    }
    Ok(())
}

impl BulkSequencer {
    /// The way back (store layout 15): each readable output of the
    /// transaction that is an item with a freeze record ends that record,
    /// for its row is read again here (the object reducer's insert finds it
    /// frozen, late-consumes it and clears the mark). The one rule,
    /// `protocol_cell::reads_back_with_consumed_side`, says how: when the
    /// transaction consumes a cell the read refused under the output's type
    /// script (`unread_inputs`), the record becomes a [`Reread`], the frozen
    /// state as the transaction's consumed side; when it does not, the
    /// record is dropped, and the late consume is the row's alone; so it is
    /// when the transaction also consumes a readable cell of the item (the
    /// rule's second condition, which the live path asks alike). Either way
    /// no record outlives its item's frozen row.
    ///
    /// One lookup per created item, with a key borrowed from its facts.
    fn end_freeze_records(
        &mut self,
        unread_inputs: &[InternId],
        resolved_inputs: &[ResolvedInputFacts],
        outputs: &[CellFacts],
        tx: &super::facts::TxFacts,
    ) -> Result<Vec<Reread>> {
        let mut rereads = Vec::new();
        for cell in outputs {
            let Some((standard, id)) = cell
                .protocol_facts
                .as_ref()
                .and_then(CellProtocolFacts::item_key)
            else {
                continue;
            };
            let Some(record) = self.frozen.remove(&FrozenKeyRef { standard, id }) else {
                continue;
            };
            let script = cell.type_script_hash_id.ok_or_else(|| {
                anyhow!(
                    "a readable item's output has no type script: block={} tx=0x{} outpoint=0x{}:{}",
                    tx.block_number,
                    hex::encode(tx.hash),
                    hex::encode(cell.outpoint.tx_hash),
                    cell.outpoint.index
                )
            })?;
            // The transaction's consumed readable items: its inputs that
            // keep their facts (those it freezes have none here).
            let consumed_readable_items = resolved_inputs
                .iter()
                .filter_map(|input| input.protocol_facts.as_ref()?.item_key());
            if reads_back_with_consumed_side(
                unread_inputs,
                &script,
                (standard, id),
                consumed_readable_items,
            ) {
                rereads.push(Reread {
                    facts: record.facts,
                    mark: record.mark,
                    owner_lock_hash: record.owner_lock_hash,
                });
            }
        }
        Ok(rereads)
    }
}

fn retain_cell_identities(
    liveness: &mut IdentityLiveness,
    cell: &super::facts::CellFacts,
) -> Result<()> {
    liveness.retain(cell.lock_script_hash_id)?;
    liveness.retain(cell.lock_code_hash_id)?;
    liveness.retain(cell.lock_args_id)?;
    if let Some(id) = cell.type_script_hash_id {
        liveness.retain(id)?;
    }
    if let Some(id) = cell.type_code_hash_id {
        liveness.retain(id)?;
    }
    if let Some(id) = cell.type_args_id {
        liveness.retain(id)?;
    }
    Ok(())
}

fn release_input_identities(
    liveness: &mut IdentityLiveness,
    input: &ResolvedInputFacts,
) -> Result<()> {
    liveness.release(input.lock_script_hash_id)?;
    liveness.release(input.lock_code_hash_id)?;
    liveness.release(input.lock_args_id)?;
    if let Some(id) = input.type_script_hash_id {
        liveness.release(id)?;
    }
    if let Some(id) = input.type_code_hash_id {
        liveness.release(id)?;
    }
    if let Some(id) = input.type_args_id {
        liveness.release(id)?;
    }
    Ok(())
}

/// Resolve DAO compensation AR values for withdraw-request outputs.
///
/// Per RFC 0023: "For a deposit cell at input index `i`, a withdrawing cell
/// MUST be created at output index `i`."  Matching is therefore positional —
/// the lock script may change between deposit and withdraw-request.
///
/// Where the bulk build first meets a transaction's inputs and outputs
/// together, before any owner reads it, the one pairing
/// ([`DaoParser::first_unpaired_withdrawing_output`]) refuses a withdrawing
/// output no deposit stands behind ([`UnpairedWithdrawingCellError`]), in the
/// live DAO writer's words: the bulk build stops at the block that creates it.
/// A transaction with no withdrawing output returns before either loop.
fn resolve_request_output_ars(
    outputs: &[super::facts::CellFacts],
    resolved_inputs: &[ResolvedInputFacts],
    block_number: i64,
    tx_hash: [u8; 32],
    tx_index: i32,
    block_dao_ar: u64,
) -> Result<Vec<Option<DaoCompensationArs>>> {
    let has_any_request = outputs
        .iter()
        .any(|c| matches!(c.dao_state, Some(DaoCellState::WithdrawRequest { .. })));
    if !has_any_request {
        return Ok(vec![None; outputs.len()]);
    }

    let mut matched = vec![None; outputs.len()];

    for (input_index, input) in resolved_inputs.iter().enumerate() {
        match input.dao_state {
            Some(DaoCellState::Deposit) => {}
            // A withdrawing cell is paired by its completion, a cell with no
            // DAO state has no request, and a cell in no DAO lifecycle
            // (`DaoPhase::Unspendable`) cannot be spent (the DAO owner
            // refuses one, naming it).
            None
            | Some(DaoCellState::WithdrawRequest { .. })
            | Some(DaoCellState::Unspendable { .. }) => continue,
        }

        // RFC 0023 positional rule: deposit at input[i] → withdraw-request at output[i]
        let output = outputs.get(input_index).ok_or_else(|| {
            anyhow!(
                "DAO deposit at input index {} has no corresponding output: block={} tx=0x{} tx_index={}",
                input_index,
                block_number,
                hex::encode(tx_hash),
                tx_index,
            )
        })?;

        match output.dao_state {
            Some(DaoCellState::WithdrawRequest {
                deposit_block_number,
            }) => {
                if deposit_block_number != input.created_at_block {
                    return Err(anyhow!(
                        "DAO withdraw-request at output {} deposit_block mismatch: expected={} actual={} block={} tx=0x{} tx_index={}",
                        input_index,
                        input.created_at_block,
                        deposit_block_number,
                        block_number,
                        hex::encode(tx_hash),
                        tx_index,
                    ));
                }
                matched[input_index] = Some(DaoCompensationArs {
                    deposit_ar: input.created_by_block_dao_ar,
                    withdraw_request_ar: block_dao_ar,
                });
            }
            _ => {
                return Err(anyhow!(
                    "DAO deposit at input {} expected withdraw-request at same output position, found {:?}: block={} tx=0x{} tx_index={}",
                    input_index,
                    output.dao_state,
                    block_number,
                    hex::encode(tx_hash),
                    tx_index,
                ));
            }
        }
    }

    let withdrawing =
        outputs
            .iter()
            .enumerate()
            .filter_map(|(index, output)| match output.dao_state {
                Some(DaoCellState::WithdrawRequest {
                    deposit_block_number,
                }) => Some((index, deposit_block_number)),
                None | Some(DaoCellState::Deposit) | Some(DaoCellState::Unspendable { .. }) => None,
            });
    if let Some((index, named_block)) =
        DaoParser::first_unpaired_withdrawing_output(withdrawing, |index| {
            matches!(
                resolved_inputs.get(index).and_then(|input| input.dao_state),
                Some(DaoCellState::Deposit)
            )
        })
    {
        let named_block = u64::try_from(named_block).map_err(|_| {
            anyhow!(
                "negative block number in a withdrawing DAO cell's facts: block={} tx=0x{} tx_index={} output={} named_block={}",
                block_number,
                hex::encode(tx_hash),
                tx_index,
                index,
                named_block,
            )
        })?;
        return Err(
            UnpairedWithdrawingCellError::new(&tx_hash, index, block_number, named_block).into(),
        );
    }

    Ok(matched)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::bulk_build::facts::{
        BlockFacts, CellFacts, CellSemanticTag, FactsArena, OutPointKey, TxFacts,
    };
    use crate::sync::bulk_build::interner::IdentityLiveness;
    use crate::sync::types::InternId;

    fn build_sample_facts_arena() -> FactsArena {
        FactsArena {
            blocks: vec![BlockFacts {
                number: 14_000_321,
                hash: [0x10; 32],
                timestamp_ms: 1_704_067_200_000,
                chain_time_ms: 1_704_067_200_000,
                epoch_number: 42,
                epoch_index: 0,
                epoch_length: 1800,
                dao: [0x00; 32],
                compact_target: 0x1a08a97e,
                uncles_count: 0,
                proposals_count: 0,
                miner_lock_hash: None,
                transactions_count: 2,
                tx_range: 0..2,
            }],
            txs: vec![
                TxFacts {
                    hash: [0xaa; 32],
                    block_number: 14_000_321,
                    block_hash: [0x10; 32],
                    timestamp_ms: 1_704_067_200_000,
                    chain_time_ms: 1_704_067_200_000,
                    block_dao_ar: 10_000_000_000,
                    tx_index: 0,
                    is_cellbase: true,
                    inputs_count: 1,
                    outputs_count: 1,
                    tx_size: 120,
                    cycles: Some(0),
                    dotbit_action: None,
                    input_outpoints: Vec::new(),
                    output_range: 0..1,
                    unread: None,
                },
                TxFacts {
                    hash: [0xbb; 32],
                    block_number: 14_000_321,
                    block_hash: [0x10; 32],
                    timestamp_ms: 1_704_067_200_000,
                    chain_time_ms: 1_704_067_200_000,
                    block_dao_ar: 10_000_000_000,
                    tx_index: 1,
                    is_cellbase: false,
                    inputs_count: 1,
                    outputs_count: 1,
                    tx_size: 144,
                    cycles: Some(1_000),
                    dotbit_action: None,
                    input_outpoints: vec![OutPointKey::new([0xaa; 32], 0)],
                    output_range: 1..2,
                    unread: None,
                },
            ],
            cells: vec![
                CellFacts {
                    outpoint: OutPointKey::new([0xaa; 32], 0),
                    created_at_block: 14_000_321,
                    created_by_block_dao_ar: 10_000_000_000,
                    capacity: 100_00000000,
                    lock_script_hash_id: InternId::new(0),
                    lock_code_hash_id: InternId::new(1),
                    lock_hash_type: 1,
                    lock_args_id: InternId::new(2),
                    type_script_hash_id: None,
                    type_code_hash_id: None,
                    type_hash_type: None,
                    type_args_id: None,
                    occupied_capacity: 61_00000000,
                    data_size: 0,
                    data: Vec::new(),
                    data_hash: Some([0x31; 32]),
                    udt_amount: None,
                    semantic_tag: CellSemanticTag::Plain,
                    dao_state: None,
                    protocol_facts: None,
                },
                CellFacts {
                    outpoint: OutPointKey::new([0xbb; 32], 0),
                    created_at_block: 14_000_321,
                    created_by_block_dao_ar: 10_000_000_000,
                    capacity: 99_00000000,
                    lock_script_hash_id: InternId::new(2),
                    lock_code_hash_id: InternId::new(3),
                    lock_hash_type: 1,
                    lock_args_id: InternId::new(4),
                    type_script_hash_id: None,
                    type_code_hash_id: None,
                    type_hash_type: None,
                    type_args_id: None,
                    occupied_capacity: 61_00000000,
                    data_size: 0,
                    data: Vec::new(),
                    data_hash: Some([0x32; 32]),
                    udt_amount: None,
                    semantic_tag: CellSemanticTag::Plain,
                    dao_state: None,
                    protocol_facts: None,
                },
            ],
        }
    }

    #[test]
    fn sequencer_emits_resolved_tx_facts_in_tx_order() {
        let arena = build_sample_facts_arena();
        let resolved = BulkSequencer::default().resolve(&arena).expect("resolve");

        assert_eq!(resolved[0].tx_index, 0);
        assert_eq!(resolved[1].tx_index, 1);
        assert_eq!(resolved[0].block_dao_ar, 10_000_000_000);
        assert_eq!(resolved[0].block_hash, [0x10; 32]);
        assert_eq!(resolved[0].timestamp_ms, 1_704_067_200_000);
    }

    #[test]
    fn sequencer_exposes_consumed_inputs_to_reducers_without_db_reads() {
        let arena = build_sample_facts_arena();
        let resolved = BulkSequencer::default().resolve(&arena).expect("resolve");

        assert_eq!(resolved[1].resolved_inputs.len(), 1);
        assert_eq!(resolved[1].resolved_inputs[0].capacity, 100_00000000);
        assert_eq!(
            resolved[1].resolved_inputs[0].occupied_capacity,
            61_00000000
        );
    }

    #[test]
    fn sequencer_keeps_the_last_block_end_summary() {
        let mut sequencer = BulkSequencer::default();
        let base_block = 14_000_321i64;

        for offset in 0..40u8 {
            let mut arena = build_sample_facts_arena();
            let block_number = base_block + i64::from(offset);
            let block_hash = [offset + 1; 32];
            let cellbase_hash = [0x40 + offset; 32];
            let spend_hash = [0x80 + offset; 32];
            arena.blocks[0].number = block_number;
            arena.blocks[0].hash = block_hash;
            for tx in &mut arena.txs {
                tx.block_number = block_number;
                tx.block_hash = block_hash;
            }
            arena.txs[0].hash = cellbase_hash;
            arena.txs[1].hash = spend_hash;
            arena.txs[1].input_outpoints = vec![OutPointKey::new(cellbase_hash, 0)];
            arena.cells[0].outpoint = OutPointKey::new(cellbase_hash, 0);
            arena.cells[1].outpoint = OutPointKey::new(spend_hash, 0);
            for cell in &mut arena.cells {
                cell.created_at_block = block_number;
            }

            sequencer.resolve(&arena).unwrap();
        }

        let last = sequencer.last_live_cell_summary().unwrap();
        assert_eq!(last.tip_block_number, base_block + 39);
        assert_eq!(last.live_cells().unwrap(), 40);
        assert_eq!(last.plain, 40);
    }

    #[test]
    fn sequencer_tracks_only_end_of_batch_live_identity_references() {
        let arena = build_sample_facts_arena();
        let mut sequencer = BulkSequencer::default();
        let mut liveness = IdentityLiveness::default();
        liveness.ensure_slots(5);

        let interner = crate::sync::bulk_build::interner::IdentityInterner::default();
        let view = interner.snapshot_for_reads();
        let resolved = sequencer
            .resolve_with_liveness(&arena, &mut liveness, &view)
            .expect("resolve with liveness");
        drop(resolved);

        assert_eq!(liveness.live_refs(InternId::new(0)), Some(0));
        assert_eq!(liveness.live_refs(InternId::new(1)), Some(0));
        assert_eq!(liveness.live_refs(InternId::new(2)), Some(1));
        assert_eq!(liveness.live_refs(InternId::new(3)), Some(1));
        assert_eq!(liveness.live_refs(InternId::new(4)), Some(1));

        let mut reclaimable = liveness
            .drain_zero_candidates()
            .into_iter()
            .map(InternId::as_usize)
            .collect::<Vec<_>>();
        reclaimable.sort_unstable();
        assert_eq!(reclaimable, vec![0, 1]);
    }

    #[test]
    fn sequencer_preserves_protocol_facts_on_resolved_inputs() {
        let mut arena = build_sample_facts_arena();
        arena.cells[0].protocol_facts = Some(super::super::facts::CellProtocolFacts::Spore(
            super::super::facts::SporeProtocolFacts {
                spore_id: [0x44; 32],
                content_type: "image/png".to_string(),
                content: b"payload".to_vec(),
                cluster_id: Some([0x55; 32]),
            },
        ));

        let resolved = BulkSequencer::default().resolve(&arena).expect("resolve");

        match resolved[1].resolved_inputs[0]
            .protocol_facts
            .as_ref()
            .expect("protocol facts")
        {
            super::super::facts::CellProtocolFacts::Spore(spore) => {
                assert_eq!(spore.spore_id, [0x44; 32]);
                assert_eq!(spore.cluster_id, Some([0x55; 32]));
                assert_eq!(spore.content_type, "image/png");
                assert_eq!(spore.content, b"payload");
            }
            other => panic!("expected spore protocol facts, got {other:?}"),
        }
    }

    #[test]
    fn sequencer_borrows_output_cells_from_arena() {
        let arena = build_sample_facts_arena();
        let resolved = BulkSequencer::default().resolve(&arena).expect("resolve");

        assert!(matches!(resolved[0].cells, Cow::Borrowed(_)));
        assert_eq!(resolved[0].cells.as_ptr(), arena.cells[0..1].as_ptr());
    }

    /// Regression: block 5733774 crashed because the DAO withdraw-request
    /// matching required lock_script_hash_id equality.  CKB DAO allows
    /// changing the lock script during Phase 1 (RFC 0023).  After the fix,
    /// positional matching (input[i] → output[i]) is used instead.
    #[test]
    fn resolve_request_output_ars_allows_lock_script_change() {
        let deposit_ar = 10_000_000_000u64;
        let block_dao_ar = 10_500_000_000u64;
        let deposit_block = 5_668_752i64;

        // Deposit cell uses lock_script_hash_id 100
        let deposit_input = ResolvedInputFacts {
            outpoint: OutPointKey::new([0x6e; 32], 0),
            created_at_block: deposit_block,
            created_by_block_dao_ar: deposit_ar,
            capacity: 200_00000000,
            occupied_capacity: 102_00000000,
            data_size: 0,
            data_hash: None,
            udt_amount: None,
            lock_script_hash_id: InternId::new(100),
            lock_code_hash_id: InternId::new(1),
            lock_hash_type: 1,
            lock_args_id: InternId::new(2),
            type_script_hash_id: Some(InternId::new(10)),
            type_code_hash_id: Some(InternId::new(11)),
            type_hash_type: Some(1),
            type_args_id: Some(InternId::new(12)),
            semantic_tag: CellSemanticTag::Dao,
            dao_state: Some(DaoCellState::Deposit),
            dao_compensation_ars: None,
            protocol_facts: None,
        };

        // Withdraw-request output uses DIFFERENT lock_script_hash_id 999
        let request_output = CellFacts {
            outpoint: OutPointKey::new([0x1d; 32], 0),
            created_at_block: 5_733_774,
            created_by_block_dao_ar: block_dao_ar,
            capacity: 200_00000000,
            occupied_capacity: 102_00000000,
            udt_amount: None,
            lock_script_hash_id: InternId::new(999), // different!
            lock_code_hash_id: InternId::new(50),
            lock_hash_type: 1,
            lock_args_id: InternId::new(51),
            type_script_hash_id: Some(InternId::new(10)),
            type_code_hash_id: Some(InternId::new(11)),
            type_hash_type: Some(1),
            type_args_id: Some(InternId::new(12)),
            data_size: 8,
            data: deposit_block.to_le_bytes().to_vec(),
            data_hash: None,
            semantic_tag: CellSemanticTag::Dao,
            dao_state: Some(DaoCellState::WithdrawRequest {
                deposit_block_number: deposit_block,
            }),
            protocol_facts: None,
        };

        let result = resolve_request_output_ars(
            &[request_output],
            &[deposit_input],
            5_733_774,
            [0x1d; 32],
            1,
            block_dao_ar,
        );

        let matched = result.expect("should match despite different lock scripts");
        let ars = matched[0].expect("output 0 should have compensation ARs");
        assert_eq!(ars.deposit_ar, deposit_ar);
        assert_eq!(ars.withdraw_request_ar, block_dao_ar);
    }

    /// Code review 2026-12-04 (D1, option B): beside the request of the
    /// deposit spent at input 0, a withdrawing output at index 1, where the
    /// transaction spends no deposit (it has one input), is refused by the one
    /// pairing, naming the cell, its block and the block its data names; the
    /// request alone is paired.
    #[test]
    fn resolve_request_output_ars_refuses_a_withdrawing_output_no_deposit_stands_behind() {
        let deposit_block = 5_668_752i64;
        let block_number = 5_733_774i64;
        let deposit_input = ResolvedInputFacts {
            outpoint: OutPointKey::new([0x6e; 32], 0),
            created_at_block: deposit_block,
            created_by_block_dao_ar: 10_000_000_000,
            capacity: 200_00000000,
            occupied_capacity: 102_00000000,
            data_size: 0,
            data_hash: None,
            udt_amount: None,
            lock_script_hash_id: InternId::new(100),
            lock_code_hash_id: InternId::new(1),
            lock_hash_type: 1,
            lock_args_id: InternId::new(2),
            type_script_hash_id: Some(InternId::new(10)),
            type_code_hash_id: Some(InternId::new(11)),
            type_hash_type: Some(1),
            type_args_id: Some(InternId::new(12)),
            semantic_tag: CellSemanticTag::Dao,
            dao_state: Some(DaoCellState::Deposit),
            dao_compensation_ars: None,
            protocol_facts: None,
        };
        let withdrawing = |index: u32| CellFacts {
            outpoint: OutPointKey::new([0x1d; 32], index),
            created_at_block: block_number,
            created_by_block_dao_ar: 10_500_000_000,
            capacity: 200_00000000,
            occupied_capacity: 102_00000000,
            udt_amount: None,
            lock_script_hash_id: InternId::new(999),
            lock_code_hash_id: InternId::new(50),
            lock_hash_type: 1,
            lock_args_id: InternId::new(51),
            type_script_hash_id: Some(InternId::new(10)),
            type_code_hash_id: Some(InternId::new(11)),
            type_hash_type: Some(1),
            type_args_id: Some(InternId::new(12)),
            data_size: 8,
            data: deposit_block.to_le_bytes().to_vec(),
            data_hash: None,
            semantic_tag: CellSemanticTag::Dao,
            dao_state: Some(DaoCellState::WithdrawRequest {
                deposit_block_number: deposit_block,
            }),
            protocol_facts: None,
        };
        let error = resolve_request_output_ars(
            &[withdrawing(0), withdrawing(1)],
            std::slice::from_ref(&deposit_input),
            block_number,
            [0x1d; 32],
            1,
            10_500_000_000,
        )
        .expect_err("a withdrawing output at index 1 with no input there is refused");
        assert_eq!(
            error.downcast_ref::<UnpairedWithdrawingCellError>(),
            Some(&UnpairedWithdrawingCellError::new(
                &[0x1d; 32],
                1,
                block_number,
                deposit_block as u64
            )),
            "{error:#}"
        );

        let paired = resolve_request_output_ars(
            &[withdrawing(0)],
            &[deposit_input],
            block_number,
            [0x1d; 32],
            1,
            10_500_000_000,
        )
        .expect("the request at its deposit's index is paired");
        assert!(paired[0].is_some());
    }

    /// A readable Spore output under the type script `script`.
    fn spore_output(id: u8, script: usize) -> CellFacts {
        let mut cell = build_sample_facts_arena().cells[1].clone();
        cell.type_script_hash_id = Some(InternId::new(script));
        cell.protocol_facts = Some(CellProtocolFacts::Spore(
            super::super::facts::SporeProtocolFacts {
                spore_id: [id; 32],
                content_type: "text/plain".to_string(),
                content: b"spore".to_vec(),
                cluster_id: None,
            },
        ));
        cell
    }

    fn spore_record(id: u8) -> (FrozenKey, FrozenRecord) {
        let facts = spore_output(id, 0).protocol_facts.unwrap();
        (
            FrozenKey {
                standard: ItemStandard::Spore,
                id: Box::new([id; 32]),
            },
            FrozenRecord {
                facts,
                mark: ckbadger_store::UnreadMark {
                    block_number: 2,
                    tx_index: 1,
                    capacity: 1_000,
                    occupied_capacity: 100,
                    lock_hash: [0x61; 32],
                },
                owner_lock_hash: [0x61; 32],
            },
        )
    }

    /// Store layout 15, the way back: every readable creation of an item
    /// with a freeze record ends the record. With an unreadable input under
    /// the item's type script it is the transaction's re-read (its frozen
    /// state the consumed side); without one it is dropped (the late
    /// consume is the row's alone). A record whose item is not created
    /// stays. The created item's record is found by a key borrowed from its
    /// facts, which hashes as the owned key.
    #[test]
    fn a_readable_creation_ends_its_items_freeze_record_with_or_without_an_unreadable_input() {
        use std::hash::BuildHasher;
        let mut sequencer = BulkSequencer::default();
        for id in [0x12, 0x13, 0x14] {
            let (key, record) = spore_record(id);
            sequencer.frozen.insert(key, record);
        }
        let owned = spore_record(0x12).0;
        assert_eq!(
            FxBuildHasher.hash_one(&owned),
            FxBuildHasher.hash_one(FrozenKeyRef {
                standard: ItemStandard::Spore,
                id: &[0x12; 32],
            }),
            "the borrowed key hashes as the owned one"
        );
        let tx = build_sample_facts_arena().txs[1].clone();
        // Spore 0x12 under script 12, whose unreadable cell the transaction
        // consumes; Spore 0x13 under script 13, whose it does not.
        let rereads = sequencer
            .end_freeze_records(
                &[InternId::new(12)],
                &[],
                &[spore_output(0x12, 12), spore_output(0x13, 13)],
                &tx,
            )
            .expect("end the records");
        assert_eq!(rereads.len(), 1, "{rereads:?}");
        assert_eq!(
            rereads[0].facts.item_key(),
            Some((ItemStandard::Spore, &[0x12; 32][..]))
        );
        assert_eq!(rereads[0].mark.block_number, 2);
        assert_eq!(rereads[0].owner_lock_hash, [0x61; 32]);
        let left: Vec<_> = sequencer.frozen.keys().cloned().collect();
        assert_eq!(
            left,
            vec![spore_record(0x14).0],
            "only the item not created keeps its record"
        );
        // Created again, neither has a record: nothing is read back.
        let rereads = sequencer
            .end_freeze_records(&[InternId::new(12)], &[], &[spore_output(0x12, 12)], &tx)
            .expect("no record");
        assert!(rereads.is_empty());
        // A transaction that also consumes a readable cell of the item ends
        // its record and reads nothing back (`reads_back_with_consumed_side`).
        let readable_input = ResolvedInputFacts {
            outpoint: OutPointKey::new([0x6e; 32], 0),
            created_at_block: 1,
            created_by_block_dao_ar: 10_000_000_000,
            capacity: 1_000,
            occupied_capacity: 100,
            data_size: 5,
            data_hash: None,
            udt_amount: None,
            lock_script_hash_id: InternId::new(100),
            lock_code_hash_id: InternId::new(1),
            lock_hash_type: 1,
            lock_args_id: InternId::new(2),
            type_script_hash_id: Some(InternId::new(14)),
            type_code_hash_id: Some(InternId::new(11)),
            type_hash_type: Some(1),
            type_args_id: Some(InternId::new(15)),
            semantic_tag: CellSemanticTag::Spore,
            dao_state: None,
            dao_compensation_ars: None,
            protocol_facts: spore_output(0x14, 14).protocol_facts,
        };
        let rereads = sequencer
            .end_freeze_records(
                &[InternId::new(14)],
                &[readable_input],
                &[spore_output(0x14, 14)],
                &tx,
            )
            .expect("end the record");
        assert!(rereads.is_empty(), "{rereads:?}");
        assert!(sequencer.frozen.is_empty(), "the record is ended");
    }
}
