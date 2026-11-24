//! Read-only, node-backed evidence for an indexed Fiber channel. The current
//! commitment is the writer's tracked outpoint, which may have been replaced
//! by a partial settlement after the original force-close transaction.
use anyhow::{anyhow, bail, ensure, Context, Result};
use axum::extract::{Path, State};
use ckbadger_indexer::{
    parser::{fiber as protocol, registry::Network},
    rpc::TransactionView,
};
use ckbadger_store::types::{CachedBlockHeader, FiberChannel, FiberChannelState, LiveCellInfo};
use serde::Serialize;
use std::sync::Arc;

use super::{
    canonical_header,
    delay::{decode_delay, delay_fields, FiberDelay, FiberDelaySince, FiberEpochDelay},
    format_hex,
};
use crate::{
    response::{ok, ApiError, ApiResult},
    utils::parse_hash32,
    AppState,
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FiberChannelEvidenceResponse {
    pub channel_id: String,
    pub funding: FiberCellEvidence,
    pub current_commitment: Option<FiberCommitmentEvidence>,
    pub opening_party_flows: Vec<FiberPartyFlow>,
    pub stages: Vec<FiberStageEvidence>,
    pub settlement_outputs: Vec<FiberSettlementOutput>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FiberCellEvidence {
    pub tx_hash: String,
    pub output_index: u32,
    pub block_number: i64,
    pub capacity: String,
    pub lock_code_hash: String,
    pub lock_hash_type: String,
    pub lock_args: String,
    pub is_live: bool,
    pub consumed_by_tx: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FiberCommitmentEvidence {
    #[serde(flatten)]
    pub cell: FiberCellEvidence,
    /// `args[0..20]`; `None` for the testnet P2WSH layout, whose keys are in
    /// its witness script.
    pub pubkey_hash: Option<String>,
    /// The P2WSH layout's args: the blake2b-160 of the witness script that
    /// holds the delay and the keys, revealed only when the cell is spent.
    /// `None` for every other layout.
    pub witness_script_hash: Option<String>,
    /// The delay `since` the args carry, an exact u64 decimal string; `None`
    /// for the P2WSH layout.
    pub delay_epoch: Option<String>,
    /// `delay_epoch` when it is a valid relative epoch `since` (the channel
    /// response's one decoder).
    pub delay_epoch_decoded: Option<FiberEpochDelay>,
    /// `delay_epoch` when it is any other value; exactly one of the two is
    /// set whenever `delay_epoch` is.
    pub delay_since: Option<FiberDelaySince>,
    /// `args[28..36]`; `None` for the P2WSH layout.
    pub version: Option<String>,
    pub settlement_hash: Option<String>,
    pub settlement_flag: Option<u8>,
    /// `legacy36`, `legacy56`, `full57`, `full58` or `p2wsh20`.
    pub lock_format: String,
    /// The delay rule this commitment answers to: `firstSettlementDelay`
    /// (ready epoch and whether the tip reached it), or, with both `None`,
    /// `firstSettlementDelayNotRelativeEpoch`,
    /// `subsequentSettlementNoReappliedDelay`, `legacyFormatRuleUnverified`
    /// or `witnessScriptDelay`.
    pub epoch_lock: String,
    pub ready_epoch: Option<String>,
    pub epoch_lock_met_at_tip: Option<bool>,
    pub tip_epoch: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FiberPartyFlow {
    pub lock_script_hash: String,
    /// All opening inputs controlled by this lock; not a signed channel allocation.
    pub opening_input_capacity: String,
    /// All opening outputs to this lock, including change and unrelated outputs.
    pub opening_output_capacity: String,
    /// Input minus output, includes transaction fee and any other activity.
    pub observed_net_input: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FiberStageEvidence {
    pub stage: String,
    pub tx_hash: String,
    pub block_number: i64,
    pub timestamp: String,
    /// The stage block's epoch, `number+index/length` (exact fraction).
    pub epoch: String,
    pub inputs: usize,
    pub outputs: usize,
    pub witness_count: usize,
    /// The transaction's fee, shannons: THE fee, the one the indexer stored
    /// for it (`TxIndexEntry.fee`) and its transaction page states — the
    /// inputs' capacity plus the compensation of any Nervos DAO withdrawal it
    /// completes, minus the outputs' (so a stage that completes a withdrawal
    /// has outputs larger than its inputs and a fee all the same); `0` for a
    /// cellbase (a miner can lock the block's reward under a funding lock),
    /// which spends no cell.
    pub fee: String,
    /// Capacity of the channel cells (cells with a Fiber role: funding or
    /// commitment lock) this stage consumed; `None` when it consumed none (an
    /// ordinary opening). A splice's opening consumes the old channel's
    /// funding cell, so it is set there.
    pub channel_input: Option<String>,
    /// `channel_only`: every input was a channel cell, so the fee came out of
    /// the channel balance (its split between the parties is an off-chain
    /// agreement, not on chain). `outside_inputs`: at least one other input.
    /// `cellbase`: the stage is a block's cellbase, which pays no fee.
    pub fee_source: String,
    /// What each observed party put in and took out in this transaction.
    pub party_flows: Vec<FiberStagePartyFlow>,
}

/// What one observed party's cells put into a stage and took out: the
/// capacities of cells, not a fee. A Nervos DAO withdrawal's compensation is
/// in no input cell, so a party that completes one in the stage shows it in
/// `outputCapacity` and `netReceived`, beside what it took from the channel.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FiberStagePartyFlow {
    pub lock_script_hash: String,
    /// Inputs locked by the party's lock: the capacities of the cells it spent.
    pub input_capacity: String,
    /// Outputs to the party's lock (payout and change alike).
    pub output_capacity: String,
    /// `outputCapacity − inputCapacity`.
    pub net_received: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FiberSettlementOutput {
    pub tx_hash: String,
    pub output_index: u32,
    pub owner_lock_hash: String,
    pub observed_party: bool,
    pub capacity: String,
}

/// Whether `inputs` are a cellbase's: one input, the null out point (all-zero
/// transaction hash, index `0xffffffff`), as CKB defines a cellbase
/// (`TransactionView::is_cellbase`). It spends no cell.
fn is_cellbase_input(inputs: &[ckbadger_indexer::rpc::CellInput]) -> Result<bool> {
    let [input] = inputs else {
        return Ok(false);
    };
    Ok(parse_hex(&input.previous_output.tx_hash)?
        .iter()
        .all(|byte| *byte == 0)
        && parse_u64(&input.previous_output.index)? == u64::from(u32::MAX))
}

/// The outpoints `inputs` spend, in order; none for a cellbase's.
fn input_outpoints(inputs: &[ckbadger_indexer::rpc::CellInput]) -> Result<Vec<(Vec<u8>, i16)>> {
    if is_cellbase_input(inputs)? {
        return Ok(Vec::new());
    }
    inputs
        .iter()
        .map(|input| {
            Ok((
                parse_hex(&input.previous_output.tx_hash)?,
                i16::try_from(parse_u64(&input.previous_output.index)?)?,
            ))
        })
        .collect()
}

fn parse_hex(value: &str) -> Result<Vec<u8>> {
    hex::decode(
        value
            .strip_prefix("0x")
            .ok_or_else(|| anyhow!("missing 0x prefix: {value}"))?,
    )
    .with_context(|| format!("invalid hex {value}"))
}

fn parse_u64(value: &str) -> Result<u64> {
    let hex = value
        .strip_prefix("0x")
        .ok_or_else(|| anyhow!("missing 0x prefix: {value}"))?;
    u64::from_str_radix(hex, 16).with_context(|| format!("invalid u64 {value}"))
}

fn hash_type_byte(value: &str) -> Result<u8> {
    match value {
        "data" => Ok(0),
        "type" => Ok(1),
        "data1" => Ok(2),
        "data2" => Ok(4),
        _ => Err(anyhow!("invalid Fiber output hash_type {value}")),
    }
}

fn output_lock_hash(output: &ckbadger_indexer::rpc::CellOutput) -> Result<Vec<u8>> {
    let code = parse_hex(&output.lock.code_hash)?;
    ensure!(
        code.len() == 32,
        "Fiber output lock code hash width {}",
        code.len()
    );
    Ok(crate::utils::address::compute_script_hash(
        &code,
        hash_type_byte(&output.lock.hash_type)?,
        &parse_hex(&output.lock.args)?,
    ))
}

fn canonical_raw_tx(state: &AppState, hash: &[u8], expected_block: i64) -> Result<TransactionView> {
    use ckb_types::prelude::*;
    ensure!(
        hash.len() == 32,
        "Fiber transaction hash width {}",
        hash.len()
    );
    let (block, _, indexed) = state.store.get_tx_by_hash(hash)?.ok_or_else(|| {
        anyhow!(
            "Fiber transaction 0x{} missing canonical index",
            hex::encode(hash)
        )
    })?;
    ensure!(
        block == expected_block,
        "Fiber transaction 0x{} indexed at {block}, expected {expected_block}",
        hex::encode(hash)
    );
    let reader = state.ckb_store.as_ref().ok_or_else(|| {
        anyhow!(
            "Fiber on-chain evidence requires local CKB RocksDB reader: tx=0x{}",
            hex::encode(hash)
        )
    })?;
    let id: [u8; 32] = hash.try_into()?;
    let (tx, node_block) = reader
        .get_transaction_with_block_number(&id)?
        .ok_or_else(|| {
            anyhow!(
                "Fiber transaction 0x{} missing from local CKB store",
                hex::encode(hash)
            )
        })?;
    ensure!(
        node_block as i128 == i128::from(block) && tx.hash().as_slice() == hash,
        "Fiber transaction 0x{} local node location/hash differs from canonical index",
        hex::encode(hash)
    );
    ensure!(
        usize::try_from(indexed.outputs_count)? == tx.outputs().len(),
        "Fiber transaction 0x{} output count differs from canonical index",
        hex::encode(hash)
    );
    Ok(super::super::transactions::indexer_tx_view(
        &ckb_store_reader::convert_transaction_view(&tx),
    ))
}

/// The network whose Fiber deployments decide a cell's role, as the indexer
/// of this API's store decided it.
fn fiber_network(state: &AppState) -> Network {
    Network::from_is_mainnet(state.ckb_network == "mainnet")
}

/// The parser's one role function over a canonical cell, exactly as the
/// indexer decided the cell's role.
fn cell_role(network: Network, cell: &LiveCellInfo) -> Result<protocol::FiberCellRole<'_>> {
    protocol::fiber_cell_role(
        network,
        &cell.lock_code_hash,
        cell.lock_hash_type,
        &cell.lock_args,
        cell.type_code_hash.is_some(),
        cell.data_size,
    )
}

/// Whether a canonical cell is a Fiber channel cell: a cell carrying a Fiber
/// lock whose pair runs no Fiber lock on this network, or whose bytes no
/// deployed lock accepts, is an ordinary cell.
fn is_channel_cell(network: Network, cell: &LiveCellInfo) -> Result<bool> {
    Ok(cell_role(network, cell)? != protocol::FiberCellRole::Ordinary)
}

fn cell_evidence(version: &super::super::asset_history::CanonicalCellVersion) -> FiberCellEvidence {
    FiberCellEvidence {
        tx_hash: version.response.tx_hash.clone(),
        output_index: version.response.output_index as u32,
        block_number: version.response.block_number,
        capacity: version.response.capacity.clone(),
        lock_code_hash: version.response.lock.code_hash.clone(),
        lock_hash_type: version.response.lock.hash_type.clone(),
        lock_args: version.response.lock.args.clone(),
        is_live: version.response.is_live,
        consumed_by_tx: version.response.consumed_by_tx.clone(),
    }
}

/// An epoch as `number+index/length`, the one rendering for every Fiber epoch.
fn epoch_label(header: &CachedBlockHeader) -> String {
    format!(
        "{}+{}/{}",
        header.epoch_number, header.epoch_index, header.epoch_length
    )
}

/// One stage transaction with its exact accounting: every input's capacity
/// comes from the canonical cell it spends, every output's from the node
/// bytes, and its fee is the one the indexer stored for the transaction.
/// The channel a stage belongs to: whose cells and which parties to account.
struct StageChannel<'a> {
    state: &'a AppState,
    id: &'a [u8],
    participants: &'a [Vec<u8>],
}

fn stage(
    channel: &StageChannel<'_>,
    stage: &str,
    hash: &[u8],
    header: &CachedBlockHeader,
    block: i64,
    tx: &TransactionView,
) -> Result<FiberStageEvidence> {
    let StageChannel {
        state,
        id,
        participants,
    } = *channel;
    use super::super::asset_history::canonical_versions_at;
    let mut channel_in = 0u128;
    let mut channel_inputs = 0usize;
    let mut party_in = vec![0u128; participants.len()];
    for previous in canonical_versions_at(state, id, &input_outpoints(&tx.inputs)?)? {
        let capacity = u128::try_from(previous.cell.capacity)?;
        if is_channel_cell(fiber_network(state), &previous.cell)? {
            channel_inputs += 1;
            channel_in = channel_in
                .checked_add(capacity)
                .ok_or_else(|| anyhow!("Fiber {stage} channel input overflow"))?;
        }
        let previous_lock_hash = previous.cell.lock_script_hash();
        for (party, sum) in participants.iter().zip(party_in.iter_mut()) {
            if previous_lock_hash.as_slice() == party.as_slice() {
                *sum = sum
                    .checked_add(capacity)
                    .ok_or_else(|| anyhow!("Fiber {stage} party input overflow"))?;
            }
        }
    }
    let mut party_out = vec![0u128; participants.len()];
    for output in &tx.outputs {
        let capacity = u128::from(parse_u64(&output.capacity)?);
        let owner = output_lock_hash(output)?;
        for (party, sum) in participants.iter().zip(party_out.iter_mut()) {
            if &owner == party {
                *sum = sum
                    .checked_add(capacity)
                    .ok_or_else(|| anyhow!("Fiber {stage} party output overflow"))?;
            }
        }
    }
    let cellbase = is_cellbase_input(&tx.inputs)?;
    // THE fee: the one the indexer stored for the transaction, which the
    // transaction page states (the write path counts a completed DAO
    // withdrawal's compensation; a cellbase's is 0). A negative one is the
    // indexer's broken invariant.
    let (indexed_block, _, indexed) = state.store.get_tx_by_hash(hash)?.ok_or_else(|| {
        anyhow!(
            "Fiber {stage} 0x{} missing canonical index",
            hex::encode(hash)
        )
    })?;
    ensure!(
        indexed_block == block,
        "Fiber {stage} 0x{} indexed at {indexed_block}, expected {block}",
        hex::encode(hash)
    );
    let fee = u128::try_from(indexed.fee).map_err(|_| {
        anyhow!(
            "Fiber {stage} 0x{} at block {block}: negative stored fee {}",
            hex::encode(hash),
            indexed.fee
        )
    })?;
    let party_flows = participants
        .iter()
        .zip(party_in.iter().zip(party_out.iter()))
        .map(|(party, (input, output))| {
            Ok(FiberStagePartyFlow {
                lock_script_hash: format_hex(party),
                input_capacity: input.to_string(),
                output_capacity: output.to_string(),
                net_received: (i128::try_from(*output)? - i128::try_from(*input)?).to_string(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(FiberStageEvidence {
        stage: stage.into(),
        tx_hash: format_hex(hash),
        block_number: block,
        timestamp: header.timestamp.to_string(),
        epoch: epoch_label(header),
        inputs: tx.inputs.len(),
        outputs: tx.outputs.len(),
        witness_count: tx.witnesses.len(),
        fee: fee.to_string(),
        channel_input: (channel_inputs > 0).then(|| channel_in.to_string()),
        fee_source: if cellbase {
            "cellbase"
        } else if channel_inputs == tx.inputs.len() {
            "channel_only"
        } else {
            "outside_inputs"
        }
        .into(),
        party_flows,
    })
}

/// Add a relative epoch fraction to the tracked cell's creation epoch, using
/// exact integer arithmetic. Neither calendar days nor wall time enter it.
fn ready_epoch(header: &CachedBlockHeader, part: &FiberEpochDelay) -> Result<String> {
    ensure!(
        header.epoch_length > 0
            && header.epoch_index >= 0
            && header.epoch_index < header.epoch_length,
        "Fiber commitment creation header invalid epoch fraction"
    );
    let den = i128::from(header.epoch_length)
        .checked_mul(i128::from(part.length))
        .ok_or_else(|| anyhow!("Fiber epoch denominator overflow"))?;
    let num = i128::from(header.epoch_index)
        .checked_mul(i128::from(part.length))
        .and_then(|v| v.checked_add(i128::from(part.index) * i128::from(header.epoch_length)))
        .ok_or_else(|| anyhow!("Fiber epoch numerator overflow"))?;
    let whole = i128::from(header.epoch_number)
        .checked_add(i128::from(part.epochs))
        .and_then(|v| v.checked_add(num / den))
        .ok_or_else(|| anyhow!("Fiber epoch overflow"))?;
    let remainder = num % den;
    let divisor = gcd(remainder, den);
    Ok(format!(
        "{}+{}/{}",
        whole,
        remainder / divisor,
        den / divisor
    ))
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn epoch_at_or_after(header: &CachedBlockHeader, target: &str) -> Result<bool> {
    let (whole, fraction) = target
        .split_once('+')
        .ok_or_else(|| anyhow!("invalid target epoch"))?;
    let (num, den) = fraction
        .split_once('/')
        .ok_or_else(|| anyhow!("invalid target fraction"))?;
    let (whole, num, den) = (
        whole.parse::<i128>()?,
        num.parse::<i128>()?,
        den.parse::<i128>()?,
    );
    ensure!(
        den > 0 && num >= 0 && num < den,
        "invalid target epoch fraction {target}"
    );
    ensure!(
        header.epoch_length > 0
            && header.epoch_index >= 0
            && header.epoch_index < header.epoch_length,
        "Fiber tip header invalid epoch fraction"
    );
    let header_whole = i128::from(header.epoch_number);
    if header_whole != whole {
        return Ok(header_whole > whole);
    }
    let left = i128::from(header.epoch_index)
        .checked_mul(den)
        .ok_or_else(|| anyhow!("Fiber tip epoch comparison overflow"))?;
    let right = num
        .checked_mul(i128::from(header.epoch_length))
        .ok_or_else(|| anyhow!("Fiber target epoch comparison overflow"))?;
    Ok(left >= right)
}

/// The delay rule of a commitment whose args carry its delay, from its
/// settlement flag. The delay is decoded only by the branch that reads it, a
/// first settlement: its ready epoch is computed when the delay is a valid
/// relative epoch `since` and is not computed for any other value.
fn commitment_epoch_rule(
    flag: Option<u8>,
    delay: u64,
    header: &CachedBlockHeader,
    tip: &CachedBlockHeader,
) -> Result<(String, Option<String>, Option<bool>)> {
    match flag {
        Some(0) => match decode_delay(delay) {
            FiberDelay::RelativeEpoch(delay) => {
                let ready = ready_epoch(header, &delay)?;
                let met = epoch_at_or_after(tip, &ready)?;
                Ok(("firstSettlementDelay".into(), Some(ready), Some(met)))
            }
            // The first-settlement path compares the spend's `since` with the
            // delay as a relative epoch; for any other value this API has no
            // readiness it can compute, and claims none.
            FiberDelay::Since(_) => Ok(("firstSettlementDelayNotRelativeEpoch".into(), None, None)),
        },
        // fiber-scripts commitment-lock main.rs (v0.6.0 and 0.7.0):
        // `is_first_settlement = args[56] == 0x00`, so every other flag value
        // is a later settlement, whose party-settlement since is not checked.
        // A subsequent commitment can still have other HTLC and tx validity
        // conditions.
        Some(_) => Ok(("subsequentSettlementNoReappliedDelay".into(), None, None)),
        // The daric 36- and 56-byte locks (mainnet v1-v2) carry no flag; their
        // delay rule is not asserted here.
        None => Ok(("legacyFormatRuleUnverified".into(), None, None)),
    }
}

fn is_updated_commitment(close_tx_hash: Option<&[u8]>, tracked_tx_hash: &[u8]) -> bool {
    close_tx_hash != Some(tracked_tx_hash)
}

fn build_evidence(
    state: &AppState,
    id: &[u8],
    ch: &FiberChannel,
) -> Result<FiberChannelEvidenceResponse> {
    use super::super::{
        asset_history::{canonical_version_at, canonical_versions_at},
        asset_protocol::raw_transaction,
    };
    let index = i16::try_from(ch.funding_output_index)
        .context("Fiber funding output index out of range")?;
    let funding = canonical_version_at(state, id, &ch.funding_tx_hash, index)?;
    ensure!(
        funding.response.block_number == ch.open_block
            && funding.cell.capacity == i64::try_from(ch.capacity)?,
        "Fiber channel 0x{} funding location/capacity mismatch",
        hex::encode(id)
    );
    let network = fiber_network(state);
    // The indexer opens a channel only on a cell the role function calls a
    // funding cell and stores the pubkey hash it reads; anything else here is
    // the indexer's own state contradicting the chain.
    let protocol::FiberCellRole::Funding(funding_args) = cell_role(network, &funding.cell)? else {
        bail!(
            "Fiber channel 0x{} funding output 0x{}:{} is not a funding cell the role function accepts",
            hex::encode(id),
            hex::encode(&ch.funding_tx_hash),
            ch.funding_output_index
        );
    };
    ensure!(
        funding_args.pubkey_hash.as_slice() == ch.funding_lock_args.as_slice(),
        "Fiber channel 0x{} stored funding lock differs from canonical output",
        hex::encode(id)
    );
    let opening_tx = raw_transaction(state, &funding)?;
    let channel = StageChannel {
        state,
        id,
        participants: &ch.participants,
    };
    let opening_header = canonical_header(&state.store, ch.open_block)?;
    let mut stages = vec![stage(
        &channel,
        "opening",
        &ch.funding_tx_hash,
        &opening_header,
        ch.open_block,
        &opening_tx,
    )?];
    let mut flows = Vec::new();
    let opening_inputs = canonical_versions_at(state, id, &input_outpoints(&opening_tx.inputs)?)?;
    for party in &ch.participants {
        let mut inputs = 0u128;
        for previous in &opening_inputs {
            if previous.cell.lock_script_hash().as_slice() == party.as_slice() {
                inputs = inputs
                    .checked_add(u128::try_from(previous.cell.capacity)?)
                    .ok_or_else(|| anyhow!("Fiber opening input capacity overflow"))?;
            }
        }
        let mut outputs = 0u128;
        for output in &opening_tx.outputs {
            if &output_lock_hash(output)? == party {
                outputs = outputs
                    .checked_add(u128::from(parse_u64(&output.capacity)?))
                    .ok_or_else(|| anyhow!("Fiber opening output capacity overflow"))?;
            }
        }
        flows.push(FiberPartyFlow {
            lock_script_hash: format_hex(party),
            opening_input_capacity: inputs.to_string(),
            opening_output_capacity: outputs.to_string(),
            observed_net_input: (i128::try_from(inputs)? - i128::try_from(outputs)?).to_string(),
        });
    }
    let mut settlement_outputs = Vec::new();
    if ch.state != FiberChannelState::Open {
        let close_hash = ch
            .close_tx_hash
            .as_ref()
            .ok_or_else(|| anyhow!("closed Fiber channel missing close transaction"))?;
        let close_block = ch
            .close_block
            .ok_or_else(|| anyhow!("closed Fiber channel missing close block"))?;
        let tx = canonical_raw_tx(state, close_hash, close_block)?;
        ensure!(
            tx.inputs.iter().any(
                |input| parse_hex(&input.previous_output.tx_hash).ok().as_deref()
                    == Some(ch.funding_tx_hash.as_slice())
                    && parse_u64(&input.previous_output.index).ok()
                        == Some(u64::from(ch.funding_output_index))
            ),
            "Fiber channel 0x{} close transaction does not consume funding outpoint",
            hex::encode(id)
        );
        ensure!(
            funding.response.consumed_by_tx.as_deref() == Some(format_hex(close_hash).as_str()),
            "Fiber channel 0x{} funding consumer differs from close transaction",
            hex::encode(id)
        );
        stages.push(stage(
            &channel,
            "close",
            close_hash,
            &canonical_header(&state.store, close_block)?,
            close_block,
            &tx,
        )?);
    }
    let current_commitment = if let Some(hash) = &ch.commitment_tx_hash {
        let output_index = ch
            .commitment_output_index
            .ok_or_else(|| anyhow!("Fiber tracked commitment missing output index"))?;
        let version = canonical_version_at(state, id, hash, i16::try_from(output_index)?)?;
        let tx = raw_transaction(state, &version)?;
        // The indexer tracks only cells the role function calls commitment
        // cells, so any other role is the indexer's own state contradicting
        // the chain.
        let protocol::FiberCellRole::Commitment(lock) = cell_role(network, &version.cell)? else {
            bail!(
                "Fiber tracked commitment 0x{}:{output_index} is not a commitment cell the role function accepts: args_len={}",
                hex::encode(hash),
                version.cell.lock_args.len()
            );
        };
        ensure!(
            lock.delay_epoch() == ch.delay_epoch,
            "Fiber commitment 0x{}:{output_index} delay differs from indexed channel",
            hex::encode(hash)
        );
        let header = canonical_header(&state.store, version.response.block_number)?;
        let (_, tip) = state
            .store
            .get_sync_tip_block()?
            .ok_or_else(|| anyhow!("Fiber evidence missing indexed tip"))?;
        let (args, witness_script_hash) = match lock {
            protocol::CommitmentLock::Args(args) => (Some(args), None),
            protocol::CommitmentLock::WitnessScriptHash(hash) => (None, Some(format_hex(hash))),
        };
        let (epoch_lock, ready, met) = match args {
            Some(args) => {
                commitment_epoch_rule(args.settlement_flag(), args.delay_epoch, &header, &tip)
                    .with_context(|| {
                        format!("Fiber commitment 0x{}:{output_index}", hex::encode(hash))
                    })?
            }
            // The 2024 testnet P2WSH lock keeps its delay in the witness
            // script, which only the spend reveals: no rule is read from the
            // args, and no readiness is claimed.
            None => ("witnessScriptDelay".into(), None, None),
        };
        let (delay_epoch_decoded, delay_since) = delay_fields(lock.delay_epoch());
        if is_updated_commitment(ch.close_tx_hash.as_deref(), hash) {
            stages.push(stage(
                &channel,
                "currentCommitment",
                hash,
                &header,
                version.response.block_number,
                &tx,
            )?);
        }
        if ch.state == FiberChannelState::ForceClosed {
            ensure!(
                version.response.is_live,
                "Fiber channel 0x{} force-close tracked commitment is not live",
                hex::encode(id)
            );
        }
        if ch.state == FiberChannelState::Settled {
            ensure!(
                version.response.consumed_by_tx.as_deref()
                    == ch
                        .settlement_tx_hash
                        .as_ref()
                        .map(|h| format_hex(h))
                        .as_deref(),
                "Fiber channel 0x{} tracked commitment consumer differs from settlement",
                hex::encode(id)
            );
        }
        Some(FiberCommitmentEvidence {
            cell: cell_evidence(&version),
            pubkey_hash: args.map(|args| format_hex(args.pubkey_hash)),
            witness_script_hash,
            delay_epoch: lock.delay_epoch().map(|delay| delay.to_string()),
            delay_epoch_decoded,
            delay_since,
            version: args.map(|args| args.version.to_string()),
            settlement_hash: args
                .and_then(|args| args.settlement_hash())
                .map(|hash| format_hex(hash)),
            settlement_flag: args.and_then(|args| args.settlement_flag()),
            lock_format: lock.layout_name().into(),
            epoch_lock,
            ready_epoch: ready,
            epoch_lock_met_at_tip: met,
            tip_epoch: epoch_label(&tip),
        })
    } else {
        ensure!(
            ch.commitment_output_index.is_none()
                && ch.delay_epoch.is_none()
                && ch.state != FiberChannelState::ForceClosed
                && ch.state != FiberChannelState::Settled,
            "Fiber channel 0x{} missing tracked commitment",
            hex::encode(id)
        );
        None
    };
    if ch.state == FiberChannelState::Settled {
        let hash = ch
            .settlement_tx_hash
            .as_ref()
            .ok_or_else(|| anyhow!("settled Fiber channel missing settlement transaction"))?;
        let block = ch
            .settlement_block
            .ok_or_else(|| anyhow!("settled Fiber channel missing settlement block"))?;
        let tx = canonical_raw_tx(state, hash, block)?;
        stages.push(stage(
            &channel,
            "settlement",
            hash,
            &canonical_header(&state.store, block)?,
            block,
            &tx,
        )?);
        for (index, output) in tx.outputs.iter().enumerate() {
            let owner = output_lock_hash(output)?;
            settlement_outputs.push(FiberSettlementOutput {
                tx_hash: format_hex(hash),
                output_index: u32::try_from(index)?,
                observed_party: ch.participants.contains(&owner),
                owner_lock_hash: format_hex(&owner),
                capacity: u128::from(parse_u64(&output.capacity)?).to_string(),
            });
        }
    }
    Ok(FiberChannelEvidenceResponse {
        channel_id: format_hex(id),
        funding: cell_evidence(&funding),
        current_commitment,
        opening_party_flows: flows,
        stages,
        settlement_outputs,
    })
}

pub(super) async fn get_channel_evidence(
    State(state): State<Arc<AppState>>,
    Path(channel_id): Path<String>,
) -> ApiResult<FiberChannelEvidenceResponse> {
    let id = parse_hash32(&channel_id, "channel_id")?;
    let ch = state
        .store
        .get_fiber_channel(&id)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Fiber channel not found"))?;
    if state.ckb_store.is_none() {
        return Err(ApiError::internal(format!(
            "Fiber on-chain evidence requires local CKB RocksDB reader: channel={channel_id}"
        )));
    }
    let result = tokio::task::spawn_blocking(move || build_evidence(&state, &id, &ch))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;
    ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A delay the test knows to be a valid relative epoch, decoded.
    fn relative_epoch(raw: u64) -> FiberEpochDelay {
        match decode_delay(raw) {
            FiberDelay::RelativeEpoch(delay) => delay,
            other => panic!("{raw:#x} is not a relative epoch: {other:?}"),
        }
    }

    #[test]
    fn since_zero_fraction_normalizes_and_ready_epoch_is_exact() {
        let mut header = CachedBlockHeader {
            hash: vec![],
            timestamp: 0,
            epoch_number: 100,
            epoch_index: 2,
            epoch_length: 3,
            dao: vec![],
            transactions_count: 0,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 0,
        };
        assert_eq!(
            ready_epoch(&header, &relative_epoch(0xa000_0000_0000_0001)).unwrap(),
            "101+2/3"
        );
        assert!(epoch_at_or_after(&header, "100+2/3").unwrap());
        header.epoch_index = 1;
        assert!(!epoch_at_or_after(&header, "100+2/3").unwrap());
        assert_eq!(
            ready_epoch(&header, &relative_epoch(0xa000_0200_0000_0001)).unwrap(),
            "101+1/3"
        );
        header.epoch_number = i64::MAX;
        header.epoch_index = i32::MAX - 1;
        header.epoch_length = i32::MAX;
        assert!(epoch_at_or_after(&header, "100+0/1").unwrap());
        assert!(!epoch_at_or_after(&header, "9223372036854775808+0/1").unwrap());
    }

    #[test]
    fn subsequent_partial_payout_has_no_reapplied_delay_and_legacy_is_unknown() {
        // Actual Fiber force-close 0xa4c598… later produced the tracked
        // commitment in 0x11ab778…; the modern contract's flag 1 represents
        // that later cell. Source: nervosnetwork/fiber-scripts,
        // contracts/commitment-lock/src/main.rs, main branch, lines 1732-38,
        // 2151-55, 2197-2201, 2263-69 (reviewed 2026-10-28).
        // https://github.com/nervosnetwork/fiber-scripts/blob/main/contracts/commitment-lock/src/main.rs
        let mut header = CachedBlockHeader {
            hash: vec![],
            timestamp: 0,
            epoch_number: 100,
            epoch_index: 0,
            epoch_length: 1,
            dao: vec![],
            transactions_count: 0,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 0,
        };
        let delay = 0xa001_0000_0000_0006;
        let (_, ready, met) = commitment_epoch_rule(Some(1), delay, &header, &header).unwrap();
        assert!(ready.is_none() && met.is_none());
        // The lock reads any non-zero flag as a later settlement.
        for flag in [2u8, 0xff] {
            let (rule, ready, met) =
                commitment_epoch_rule(Some(flag), delay, &header, &header).unwrap();
            assert_eq!(rule, "subsequentSettlementNoReappliedDelay");
            assert!(ready.is_none() && met.is_none());
        }
        assert_eq!(
            commitment_epoch_rule(None, delay, &header, &header)
                .unwrap()
                .0,
            "legacyFormatRuleUnverified"
        );
        let (_, ready, met) = commitment_epoch_rule(Some(0), delay, &header, &header).unwrap();
        assert_eq!(ready.as_deref(), Some("106+0/1"));
        assert_eq!(met, Some(false));
        header.epoch_number = 106;
        assert_eq!(
            commitment_epoch_rule(Some(0), delay, &header, &header)
                .unwrap()
                .1
                .as_deref(),
            Some("112+0/1")
        );
        let close = hex::decode("a4c598859bfcb32180bf58893f150388ecf5e2eaf876de00aba539b9cb0a4396")
            .unwrap();
        let tracked =
            hex::decode("11ab7787b5f36a2513db3a0ab83595b716ec1316a7ae5b05ef542347389ac9ed")
                .unwrap();
        assert!(is_updated_commitment(Some(&close), &tracked));
        assert!(!is_updated_commitment(Some(&tracked), &tracked));
    }

    /// Re-sync round B, rule 5 (old lane C5, plan rvom D3): only a first settlement reads the delay. There a delay
    /// that is not a valid relative epoch `since` (another metric, absolute,
    /// reserved bits, a bad fraction) gives a rule with no readiness; a later
    /// settlement and a daric layout never decode it, whatever it is.
    #[test]
    fn only_a_first_settlement_reads_the_delay_and_claims_no_readiness_it_cannot_compute() {
        let header = CachedBlockHeader {
            hash: vec![],
            timestamp: 0,
            epoch_number: 100,
            epoch_index: 0,
            epoch_length: 1,
            dao: vec![],
            transactions_count: 0,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 0,
        };
        for delay in [
            42,
            0x8000_0000_0000_0064,
            0x2000_0a00_0300_00b4,
            0xa100_0000_0000_0006,
            0xa000_0200_0200_0001,
            0xe000_0000_0000_0006,
        ] {
            assert_eq!(
                commitment_epoch_rule(Some(0), delay, &header, &header).unwrap(),
                (
                    "firstSettlementDelayNotRelativeEpoch".to_string(),
                    None,
                    None
                ),
                "{delay:#x}"
            );
            assert_eq!(
                commitment_epoch_rule(Some(1), delay, &header, &header)
                    .unwrap()
                    .0,
                "subsequentSettlementNoReappliedDelay"
            );
            assert_eq!(
                commitment_epoch_rule(None, delay, &header, &header)
                    .unwrap()
                    .0,
                "legacyFormatRuleUnverified"
            );
        }
    }
}
