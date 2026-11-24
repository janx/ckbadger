//! Fiber channel writer: processes TxActions and updates CF_FIBER_CHANNELS state.
//!
//! Scans protocol_actions for `protocol == "fiber"` and applies lifecycle
//! state transitions (open, close, force_close, settlement) to the channel store.

use anyhow::Result;
use tracing::warn;

use ckbadger_store::batch::StoreBatch;
use ckbadger_store::keys;
use ckbadger_store::types::{FiberChannel, FiberChannelState, TxActions};

use crate::parser::fiber::{parse_commitment_lock_args, CommitmentLock};

/// Per-transaction tally of Fiber event outcomes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FiberEventSummary {
    pub applied: usize,
    pub skipped_unknown_action: usize,
}

/// Process Fiber channel lifecycle events from a TxActions.
///
/// Scans TX-level `protocol_actions` for `protocol == "fiber"`,
/// reads the action/metadata, and applies state transitions to
/// CF_FIBER_CHANNELS, CF_ADDR_FIBER_CHANNELS, and
/// CF_FIBER_CHANNEL_BY_COMMITMENT.
pub fn process_fiber_channel_events(
    batch: &mut StoreBatch<'_>,
    tx_actions: &TxActions,
) -> Result<()> {
    apply_fiber_channel_events(batch, tx_actions).map(|_| ())
}

/// Same as [`process_fiber_channel_events`], returning the outcome tally so the
/// skip paths are observable (and assertable) rather than silently ignored.
pub(crate) fn apply_fiber_channel_events(
    batch: &mut StoreBatch<'_>,
    tx_actions: &TxActions,
) -> Result<FiberEventSummary> {
    let mut summary = FiberEventSummary::default();

    for action in &tx_actions.protocol_actions {
        if action.protocol != "fiber" {
            continue;
        }

        let metadata = action.metadata_value().map_err(|e| {
            anyhow::anyhow!(
                "failed to decode fiber metadata for tx 0x{} action={}: {}",
                hex::encode(&tx_actions.tx_hash),
                action.action,
                e
            )
        })?;

        match action.action.as_str() {
            "channel_open" => {
                handle_channel_open(batch, tx_actions, &metadata)?;
                summary.applied += 1;
            }
            "channel_close" => {
                handle_channel_close(batch, tx_actions, &metadata)?;
                summary.applied += 1;
            }
            "force_close" => {
                handle_force_close(batch, tx_actions, &metadata)?;
                summary.applied += 1;
            }
            "settlement" => {
                handle_settlement(batch, tx_actions, &metadata)?;
                summary.applied += 1;
            }
            "commitment_revocation" => {
                handle_commitment_revocation(batch, tx_actions, &metadata)?;
                summary.applied += 1;
            }
            other => {
                summary.skipped_unknown_action += 1;
                warn!(
                    action = other,
                    tx_hash = %hex::encode(&tx_actions.tx_hash),
                    "unknown fiber action, skipping"
                );
            }
        }
    }

    Ok(summary)
}

/// An event naming a channel the indexer never recorded is an invariant
/// violation, not a chain shape: every fiber lock cell that can be consumed was
/// created by a tx this indexer already processed, so the open must exist.
/// The bulk reducer has always failed here; the live path now matches, so both
/// paths share one failure policy.
fn unknown_channel_error(
    tx_actions: &TxActions,
    action: &str,
    lookup_key: &str,
    lookup_value: String,
) -> anyhow::Error {
    anyhow::anyhow!(
        "fiber {} references a channel with no indexed open: tx=0x{} block={} block_hash=0x{} {}={}",
        action,
        hex::encode(&tx_actions.tx_hash),
        tx_actions.block_number,
        hex::encode(&tx_actions.block_hash),
        lookup_key,
        lookup_value
    )
}

/// Handle `channel_open`: create a new FiberChannel with state Open.
fn handle_channel_open(
    batch: &mut StoreBatch<'_>,
    tx_actions: &TxActions,
    metadata: &serde_json::Value,
) -> Result<()> {
    let (funding_tx_hash, funding_output_index) =
        parse_channel_outpoint(metadata, "channel_open", &tx_actions.tx_hash)?;

    let capacity_str = match metadata.get("capacity").and_then(|v| v.as_str()) {
        Some(s) => s,
        None => {
            anyhow::bail!(
                "fiber channel_open missing capacity metadata in tx 0x{} — detector bug",
                hex::encode(&tx_actions.tx_hash)
            );
        }
    };

    let capacity: u64 = capacity_str.parse().map_err(|e| {
        anyhow::anyhow!(
            "fiber channel_open: failed to parse capacity '{}': {}",
            capacity_str,
            e
        )
    })?;

    // Compute channel_id
    let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, funding_output_index);
    if let Some(existing) = batch.get_fiber_channel(&channel_id)? {
        anyhow::bail!(
            "duplicate fiber channel_open: tx=0x{} channel_id=0x{} existing_open_block={} existing_state={:?}",
            hex::encode(&tx_actions.tx_hash),
            hex::encode(&channel_id),
            existing.open_block,
            existing.state
        );
    }

    // Funding lock args identify the channel's aggregated pubkey and are
    // persisted on the row, so a missing value is an invariant violation — the
    // bulk reducer has always failed here rather than storing empty args.
    let funding_lock_args_hex = metadata
        .get("fundingLockArgs")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "fiber channel_open missing fundingLockArgs metadata in tx 0x{} block={} — detector bug",
                hex::encode(&tx_actions.tx_hash),
                tx_actions.block_number
            )
        })?;
    let funding_lock_args = decode_hex_with_prefix(funding_lock_args_hex).ok_or_else(|| {
        anyhow::anyhow!(
            "fiber channel_open: failed to decode fundingLockArgs hex '{}' in tx 0x{}",
            funding_lock_args_hex,
            hex::encode(&tx_actions.tx_hash)
        )
    })?;

    // Channel participants come from the detector: the tx's non-fiber owners,
    // sorted. Reading them from `tx_actions.participants` instead would fold in
    // the funding/commitment lock owners, which are not participants of the
    // channel they implement — and would diverge from the bulk reducer.
    let participants = parse_participants(metadata, &tx_actions.tx_hash)?;

    // UDT-funded channels carry the funding output's type script hash and
    // token amount. Both keys are present together or not at all.
    let (udt_type_hash, udt_amount) = parse_udt_fields(metadata, &tx_actions.tx_hash)?;

    let channel = FiberChannel {
        funding_tx_hash: funding_tx_hash.to_vec(),
        funding_output_index,
        state: FiberChannelState::Open,
        capacity,
        udt_type_hash,
        udt_amount,
        open_block: tx_actions.block_number,
        open_timestamp: tx_actions.timestamp,
        close_tx_hash: None,
        close_block: None,
        close_timestamp: None,
        commitment_tx_hash: None,
        commitment_output_index: None,
        delay_epoch: None,
        settlement_tx_hash: None,
        settlement_block: None,
        settlement_timestamp: None,
        participants: participants.clone(),
        funding_lock_args: funding_lock_args.clone(),
    };

    batch.put_fiber_channel(&channel_id, &channel);

    // Index by participant address
    for participant in &participants {
        batch.put_addr_fiber_channel(participant, &channel_id);
    }

    Ok(())
}

/// Handle `channel_close`: cooperative close (funding lock consumed, no commitment output).
fn handle_channel_close(
    batch: &mut StoreBatch<'_>,
    tx_actions: &TxActions,
    metadata: &serde_json::Value,
) -> Result<()> {
    let (funding_tx_hash, funding_output_index) =
        parse_channel_outpoint(metadata, "channel_close", &tx_actions.tx_hash)?;
    let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, funding_output_index);
    let Some(mut channel) = batch.get_fiber_channel(&channel_id)? else {
        return Err(unknown_channel_error(
            tx_actions,
            "channel_close",
            "funding_outpoint",
            format!(
                "0x{}:{}",
                hex::encode(&funding_tx_hash),
                funding_output_index
            ),
        ));
    };
    if channel.state != FiberChannelState::Open {
        anyhow::bail!(
            "fiber channel_close expected open channel: tx=0x{} funding_outpoint=0x{}:{} channel_id=0x{} state={:?}",
            hex::encode(&tx_actions.tx_hash),
            hex::encode(&funding_tx_hash),
            funding_output_index,
            hex::encode(&channel_id),
            channel.state
        );
    }

    channel.state = FiberChannelState::CooperativelyClosed;
    channel.close_tx_hash = Some(tx_actions.tx_hash.clone());
    channel.close_block = Some(tx_actions.block_number);
    channel.close_timestamp = Some(tx_actions.timestamp);

    batch.put_fiber_channel(&channel_id, &channel);

    Ok(())
}

/// Handle `force_close`: funding lock consumed + commitment lock output.
fn handle_force_close(
    batch: &mut StoreBatch<'_>,
    tx_actions: &TxActions,
    metadata: &serde_json::Value,
) -> Result<()> {
    let (funding_tx_hash, funding_output_index) =
        parse_channel_outpoint(metadata, "force_close", &tx_actions.tx_hash)?;
    let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, funding_output_index);
    let Some(mut channel) = batch.get_fiber_channel(&channel_id)? else {
        return Err(unknown_channel_error(
            tx_actions,
            "force_close",
            "funding_outpoint",
            format!(
                "0x{}:{}",
                hex::encode(&funding_tx_hash),
                funding_output_index
            ),
        ));
    };
    if channel.state != FiberChannelState::Open {
        anyhow::bail!(
            "fiber force_close expected open channel: tx=0x{} funding_outpoint=0x{}:{} channel_id=0x{} state={:?}",
            hex::encode(&tx_actions.tx_hash),
            hex::encode(&funding_tx_hash),
            funding_output_index,
            hex::encode(&channel_id),
            channel.state
        );
    }

    channel.state = FiberChannelState::ForceClosed;
    channel.close_tx_hash = Some(tx_actions.tx_hash.clone());
    channel.close_block = Some(tx_actions.block_number);
    channel.close_timestamp = Some(tx_actions.timestamp);

    // Commitment enrichment: the same fields, parsed the same way, as the bulk
    // reducer writes (`bulk_build::owners::fiber::apply_commitment_enrichment`).
    let commitment_args =
        commitment_args_metadata(metadata, "force_close", "commitmentLockArgs", tx_actions)?;
    let commitment_parsed = parse_tracked_commitment(
        &commitment_args,
        "force_close",
        "commitmentLockArgs",
        tx_actions,
    )?;
    let commitment_output_index = parse_commitment_output_index(
        metadata,
        "force_close",
        "commitmentOutputIndex",
        tx_actions,
    )?;
    let commitment_hash = blake2b_hash(&commitment_args);
    if let Some(existing_channel_id) = batch.get_fiber_channel_id_by_commitment(&commitment_hash)? {
        if existing_channel_id != channel_id {
            anyhow::bail!(
                "fiber force_close duplicate commitment mapping: tx=0x{} commitment_hash=0x{} existing_channel_id=0x{} new_channel_id=0x{}",
                hex::encode(&tx_actions.tx_hash),
                hex::encode(&commitment_hash),
                hex::encode(existing_channel_id),
                hex::encode(&channel_id)
            );
        }
    }
    apply_commitment_enrichment(
        &mut channel,
        &tx_actions.tx_hash,
        &commitment_parsed,
        commitment_output_index,
    );
    batch.put_fiber_channel_by_commitment(&commitment_hash, &channel_id);

    batch.put_fiber_channel(&channel_id, &channel);

    Ok(())
}

/// Handle `settlement`: commitment lock consumed.
fn handle_settlement(
    batch: &mut StoreBatch<'_>,
    tx_actions: &TxActions,
    metadata: &serde_json::Value,
) -> Result<()> {
    let commitment_args_hex = match metadata.get("commitmentLockArgs").and_then(|v| v.as_str()) {
        Some(s) => s,
        None => {
            anyhow::bail!(
                "fiber settlement missing commitmentLockArgs metadata in tx 0x{} — detector bug",
                hex::encode(&tx_actions.tx_hash)
            );
        }
    };

    let commitment_args = decode_hex_with_prefix(commitment_args_hex).ok_or_else(|| {
        anyhow::anyhow!(
            "fiber settlement: failed to decode commitmentLockArgs hex '{}' in tx 0x{}",
            commitment_args_hex,
            hex::encode(&tx_actions.tx_hash)
        )
    })?;
    let commitment_hash = blake2b_hash(&commitment_args);

    let Some(channel_id) = batch.get_fiber_channel_id_by_commitment(&commitment_hash)? else {
        return Err(unknown_channel_error(
            tx_actions,
            "settlement",
            "commitment_hash",
            format!(
                "0x{} (commitment_lock_args={commitment_args_hex})",
                hex::encode(&commitment_hash)
            ),
        ));
    };

    // The commitment index and the channel record are written together, so a
    // resolved channel_id with no channel behind it is an indexer invariant
    // violation, not a chain shape.
    let mut channel = batch.get_fiber_channel(&channel_id)?.ok_or_else(|| {
        anyhow::anyhow!(
            "fiber settlement missing channel state: tx=0x{} channel_id=0x{} commitment_hash=0x{}",
            hex::encode(&tx_actions.tx_hash),
            hex::encode(&channel_id),
            hex::encode(&commitment_hash)
        )
    })?;
    if channel.state != FiberChannelState::ForceClosed {
        anyhow::bail!(
            "fiber settlement expected force-closed channel: tx=0x{} channel_id=0x{} commitment_hash=0x{} state={:?}",
            hex::encode(&tx_actions.tx_hash),
            hex::encode(&channel_id),
            hex::encode(&commitment_hash),
            channel.state
        );
    }

    channel.state = FiberChannelState::Settled;
    channel.settlement_tx_hash = Some(tx_actions.tx_hash.clone());
    channel.settlement_block = Some(tx_actions.block_number);
    channel.settlement_timestamp = Some(tx_actions.timestamp);

    batch.put_fiber_channel(&channel_id, &channel);

    Ok(())
}

/// Handle `commitment_revocation`: commitment-lock input consumed + new commitment-lock output.
/// Rotates the commitment hash index to the new commitment args.
fn handle_commitment_revocation(
    batch: &mut StoreBatch<'_>,
    tx_actions: &TxActions,
    metadata: &serde_json::Value,
) -> Result<()> {
    let old_args_hex = match metadata
        .get("oldCommitmentLockArgs")
        .and_then(|v| v.as_str())
    {
        Some(s) => s,
        None => {
            anyhow::bail!(
                "fiber commitment_revocation missing oldCommitmentLockArgs metadata in tx 0x{} — detector bug",
                hex::encode(&tx_actions.tx_hash)
            );
        }
    };
    let old_args = decode_hex_with_prefix(old_args_hex).ok_or_else(|| {
        anyhow::anyhow!(
            "fiber commitment_revocation: failed to decode oldCommitmentLockArgs hex '{}' in tx 0x{}",
            old_args_hex,
            hex::encode(&tx_actions.tx_hash)
        )
    })?;
    let new_args = commitment_args_metadata(
        metadata,
        "commitment_revocation",
        "newCommitmentLockArgs",
        tx_actions,
    )?;
    let new_commitment_parsed = parse_tracked_commitment(
        &new_args,
        "commitment_revocation",
        "newCommitmentLockArgs",
        tx_actions,
    )?;

    let old_hash = blake2b_hash(&old_args);
    let new_hash = blake2b_hash(&new_args);

    let Some(channel_id) = batch.get_fiber_channel_id_by_commitment(&old_hash)? else {
        return Err(unknown_channel_error(
            tx_actions,
            "commitment_revocation",
            "commitment_hash",
            format!(
                "0x{} (old_commitment_lock_args={old_args_hex})",
                hex::encode(&old_hash)
            ),
        ));
    };

    // As in settlement: the index resolved, so the channel record must exist.
    let mut channel = batch.get_fiber_channel(&channel_id)?.ok_or_else(|| {
        anyhow::anyhow!(
            "fiber commitment_revocation missing channel state: tx=0x{} channel_id=0x{} commitment_hash=0x{}",
            hex::encode(&tx_actions.tx_hash),
            hex::encode(&channel_id),
            hex::encode(&old_hash)
        )
    })?;
    if channel.state != FiberChannelState::ForceClosed {
        anyhow::bail!(
            "fiber commitment_revocation expected force-closed channel: tx=0x{} channel_id=0x{} commitment_hash=0x{} state={:?}",
            hex::encode(&tx_actions.tx_hash),
            hex::encode(&channel_id),
            hex::encode(&old_hash),
            channel.state
        );
    }
    if let Some(existing_channel_id) = batch.get_fiber_channel_id_by_commitment(&new_hash)? {
        if existing_channel_id != channel_id {
            anyhow::bail!(
                "fiber commitment_revocation duplicate new commitment mapping: tx=0x{} commitment_hash=0x{} existing_channel_id=0x{} new_channel_id=0x{}",
                hex::encode(&tx_actions.tx_hash),
                hex::encode(&new_hash),
                hex::encode(existing_channel_id),
                hex::encode(&channel_id)
            );
        }
    }

    // Update commitment metadata to the NEW commitment output, keep state
    // ForceClosed — identical to the bulk reducer's rotation.
    let new_commitment_output_index = parse_commitment_output_index(
        metadata,
        "commitment_revocation",
        "newCommitmentOutputIndex",
        tx_actions,
    )?;
    apply_commitment_enrichment(
        &mut channel,
        &tx_actions.tx_hash,
        &new_commitment_parsed,
        new_commitment_output_index,
    );

    // Rotate commitment hash index: remove old, insert new
    batch.delete_fiber_channel_by_commitment(&old_hash);
    batch.put_fiber_channel_by_commitment(&new_hash, &channel_id);
    batch.put_fiber_channel(&channel_id, &channel);

    Ok(())
}

/// Apply the commitment-cell enrichment shared by `force_close` and
/// `commitment_revocation`.
///
/// This is the single calculation path for a channel's commitment fields: both
/// the live writer (here) and the bulk reducer call it, so a channel row is
/// identical whichever path indexed it. `delay_epoch` always comes from the
/// commitment lock args of the commitment cell named by this event (`None`
/// for the testnet P2WSH layout, whose delay is in the witness script).
pub(crate) fn apply_commitment_enrichment(
    channel: &mut FiberChannel,
    commitment_tx_hash: &[u8],
    commitment_lock: &CommitmentLock<'_>,
    commitment_output_index: u32,
) {
    channel.commitment_tx_hash = Some(commitment_tx_hash.to_vec());
    channel.commitment_output_index = Some(commitment_output_index);
    channel.delay_epoch = commitment_lock.delay_epoch();
}

/// Decode a commitment-lock-args metadata field: the raw args bytes, which
/// key the commitment index.
fn commitment_args_metadata(
    metadata: &serde_json::Value,
    action: &str,
    key: &str,
    tx_actions: &TxActions,
) -> Result<Vec<u8>> {
    let args_hex = metadata.get(key).and_then(|v| v.as_str()).ok_or_else(|| {
        anyhow::anyhow!(
            "fiber {} missing {} metadata in tx 0x{} block={} — detector bug",
            action,
            key,
            hex::encode(&tx_actions.tx_hash),
            tx_actions.block_number
        )
    })?;
    let args = decode_hex_with_prefix(args_hex).ok_or_else(|| {
        anyhow::anyhow!(
            "fiber {}: failed to decode {} hex '{}' in tx 0x{} block={}",
            action,
            key,
            args_hex,
            hex::encode(&tx_actions.tx_hash),
            tx_actions.block_number
        )
    })?;
    Ok(args)
}

/// The commitment args of the cell an event tracks. The detector emits these
/// events only for cells the role function accepted on this network (20-byte
/// P2WSH args only under the testnet Type ID), so args fitting no layout here
/// are a detector bug (an invariant violation), never a chain shape.
fn parse_tracked_commitment<'a>(
    args: &'a [u8],
    action: &str,
    key: &str,
    tx_actions: &TxActions,
) -> Result<CommitmentLock<'a>> {
    if let Ok(witness_script_hash) = <&[u8; 20]>::try_from(args) {
        return Ok(CommitmentLock::WitnessScriptHash(witness_script_hash));
    }
    parse_commitment_lock_args(args).map(CommitmentLock::Args).ok_or_else(|| {
        anyhow::anyhow!(
            "fiber {}: {} fits no commitment-lock layout in tx 0x{} block={} args_len={} — detector bug",
            action,
            key,
            hex::encode(&tx_actions.tx_hash),
            tx_actions.block_number,
            args.len()
        )
    })
}

/// Read a commitment output index emitted by the detector.
fn parse_commitment_output_index(
    metadata: &serde_json::Value,
    action: &str,
    key: &str,
    tx_actions: &TxActions,
) -> Result<u32> {
    let value = metadata.get(key).and_then(|v| v.as_u64()).ok_or_else(|| {
        anyhow::anyhow!(
            "fiber {} missing {} metadata in tx 0x{} block={} — detector bug",
            action,
            key,
            hex::encode(&tx_actions.tx_hash),
            tx_actions.block_number
        )
    })?;
    u32::try_from(value).map_err(|_| {
        anyhow::anyhow!(
            "fiber {} {} exceeds u32 range in tx 0x{} block={}: {}",
            action,
            key,
            hex::encode(&tx_actions.tx_hash),
            tx_actions.block_number,
            value
        )
    })
}

/// Read the channel participants named by the detector (the tx's non-fiber
/// owners, already sorted).
fn parse_participants(metadata: &serde_json::Value, event_tx_hash: &[u8]) -> Result<Vec<Vec<u8>>> {
    let entries = metadata
        .get("participants")
        .and_then(|v| v.as_array())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "fiber channel_open missing participants metadata in tx 0x{} — detector bug",
                hex::encode(event_tx_hash)
            )
        })?;
    if entries.is_empty() {
        anyhow::bail!(
            "fiber channel_open has no non-fiber participants in tx 0x{}",
            hex::encode(event_tx_hash)
        );
    }
    entries
        .iter()
        .map(|entry| {
            let hex_str = entry.as_str().ok_or_else(|| {
                anyhow::anyhow!(
                    "fiber channel_open participant is not a string in tx 0x{}",
                    hex::encode(event_tx_hash)
                )
            })?;
            decode_hex_with_prefix(hex_str).ok_or_else(|| {
                anyhow::anyhow!(
                    "fiber channel_open participant '{}' is not valid hex in tx 0x{}",
                    hex_str,
                    hex::encode(event_tx_hash)
                )
            })
        })
        .collect()
}

/// Read the funding cell's UDT identity. Both keys are written together by the
/// detector, so exactly one of them being present is a detector bug.
fn parse_udt_fields(
    metadata: &serde_json::Value,
    event_tx_hash: &[u8],
) -> Result<(Option<Vec<u8>>, Option<u128>)> {
    let type_hash_hex = metadata.get("udtTypeHash").and_then(|v| v.as_str());
    let amount_str = metadata.get("udtAmount").and_then(|v| v.as_str());

    match (type_hash_hex, amount_str) {
        (None, None) => Ok((None, None)),
        (Some(type_hash_hex), Some(amount_str)) => {
            let type_hash = decode_hex_with_prefix(type_hash_hex).ok_or_else(|| {
                anyhow::anyhow!(
                    "fiber channel_open: failed to decode udtTypeHash hex '{}' in tx 0x{}",
                    type_hash_hex,
                    hex::encode(event_tx_hash)
                )
            })?;
            let amount: u128 = amount_str.parse().map_err(|e| {
                anyhow::anyhow!(
                    "fiber channel_open: failed to parse udtAmount '{}' in tx 0x{}: {}",
                    amount_str,
                    hex::encode(event_tx_hash),
                    e
                )
            })?;
            Ok((Some(type_hash), Some(amount)))
        }
        _ => anyhow::bail!(
            "fiber channel_open has udtTypeHash/udtAmount partially set in tx 0x{} — detector bug",
            hex::encode(event_tx_hash)
        ),
    }
}

fn parse_channel_outpoint(
    metadata: &serde_json::Value,
    action: &str,
    event_tx_hash: &[u8],
) -> Result<(Vec<u8>, u32)> {
    let outpoint_hex = metadata
        .get("channelOutpoint")
        .and_then(|value| value.as_str())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "fiber {} missing channelOutpoint metadata in tx 0x{} — detector bug",
                action,
                hex::encode(event_tx_hash)
            )
        })?;
    let outpoint = decode_hex_with_prefix(outpoint_hex).ok_or_else(|| {
        anyhow::anyhow!(
            "fiber {} has invalid channelOutpoint hex '{}' in tx 0x{}",
            action,
            outpoint_hex,
            hex::encode(event_tx_hash)
        )
    })?;
    if outpoint.len() != keys::FIBER_OUTPOINT_SIZE {
        anyhow::bail!(
            "fiber {} channelOutpoint must be {} bytes, got {} in tx 0x{}",
            action,
            keys::FIBER_OUTPOINT_SIZE,
            outpoint.len(),
            hex::encode(event_tx_hash)
        );
    }

    Ok(keys::decode_fiber_outpoint(&outpoint))
}

/// Decode a hex string, optionally prefixed with "0x".
fn decode_hex_with_prefix(hex_str: &str) -> Option<Vec<u8>> {
    let stripped = hex_str.strip_prefix("0x").unwrap_or(hex_str);
    hex::decode(stripped).ok()
}

/// Compute blake2b-256 hash using CKB personalization.
fn blake2b_hash(data: &[u8]) -> Vec<u8> {
    use ckb_hash::new_blake2b;
    let mut hasher = new_blake2b();
    hasher.update(data);
    let mut hash = vec![0u8; 32];
    hasher.finalize(&mut hash);
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use ckbadger_store::batch::StoreBatch;
    use ckbadger_store::types::{ParticipantDelta, ProtocolAction};
    use ckbadger_store::CkbadgerStore;
    use tempfile::TempDir;

    fn make_tx_actions(
        tx_hash: &[u8],
        block_number: i64,
        timestamp: i64,
        participants: Vec<ParticipantDelta>,
        protocol_actions: Vec<ProtocolAction>,
    ) -> TxActions {
        TxActions {
            tx_hash: tx_hash.to_vec(),
            block_hash: vec![0xBB; 32],
            block_number,
            tx_index: 1,
            timestamp,
            is_cellbase: false,
            protocol_actions,
            type_calls: vec![],
            lock_calls: vec![],
            recognized_type_codes: vec![],
            participants,
        }
    }

    fn make_participant(lock_hash: &[u8]) -> ParticipantDelta {
        ParticipantDelta {
            id: ckbadger_store::types::ParticipantId::lock(lock_hash).unwrap(),
            ckb_delta: 0,
            used_delta: 0,
            item_deltas: vec![],
            tags: 0,
            roles: 0,
        }
    }

    /// Convenience: build TxActions from a single participant + fiber action.
    /// Replicates the old test pattern of `make_owner_with_fiber_action` + `make_bundle`.
    fn make_tx_actions_with_fiber_action(
        tx_hash: &[u8],
        block_number: i64,
        timestamp: i64,
        lock_hash: &[u8],
        action: &str,
        metadata: serde_json::Value,
    ) -> TxActions {
        make_tx_actions(
            tx_hash,
            block_number,
            timestamp,
            vec![make_participant(lock_hash)],
            vec![ProtocolAction::new("fiber", action, metadata)],
        )
    }

    /// Convenience: build TxActions from multiple participants + fiber action.
    fn make_tx_actions_with_participants_fiber_action(
        tx_hash: &[u8],
        block_number: i64,
        timestamp: i64,
        lock_hashes: &[&[u8]],
        action: &str,
        metadata: serde_json::Value,
    ) -> TxActions {
        let participants = lock_hashes.iter().map(|lh| make_participant(lh)).collect();
        make_tx_actions(
            tx_hash,
            block_number,
            timestamp,
            participants,
            vec![ProtocolAction::new("fiber", action, metadata)],
        )
    }

    /// Default participant used by fixtures that do not care about the
    /// participant set (matches `make_tx_actions_with_fiber_action`'s owner).
    const DEFAULT_PARTICIPANT: [u8; 32] = [0xAA; 32];

    fn make_channel_open_metadata(
        funding_tx_hash: &[u8],
        output_index: u32,
        capacity: u64,
        funding_lock_args: &[u8],
    ) -> serde_json::Value {
        make_channel_open_metadata_with_participants(
            funding_tx_hash,
            output_index,
            capacity,
            funding_lock_args,
            &[&DEFAULT_PARTICIPANT[..]],
        )
    }

    fn make_channel_open_metadata_with_participants(
        funding_tx_hash: &[u8],
        output_index: u32,
        capacity: u64,
        funding_lock_args: &[u8],
        participants: &[&[u8]],
    ) -> serde_json::Value {
        let channel_outpoint = channel_outpoint_hex(funding_tx_hash, output_index);

        serde_json::json!({
            "event": "channel_open",
            "channelOutpoint": channel_outpoint,
            "capacity": capacity.to_string(),
            "fundingLockArgs": format!("0x{}", hex::encode(funding_lock_args)),
            "participants": participants
                .iter()
                .map(|p| format!("0x{}", hex::encode(p)))
                .collect::<Vec<_>>(),
        })
    }

    fn channel_outpoint_hex(funding_tx_hash: &[u8], output_index: u32) -> String {
        format!(
            "0x{}",
            hex::encode(keys::encode_fiber_outpoint(funding_tx_hash, output_index))
        )
    }

    #[test]
    fn test_channel_open_creates_channel() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];

        let metadata =
            make_channel_open_metadata(&funding_tx_hash, 0, 500_00000000, &funding_lock_args);
        let actions = make_tx_actions_with_fiber_action(
            &[0x40; 32],
            5000,
            1_700_000_000,
            &participant,
            "channel_open",
            metadata,
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &actions).unwrap();
        batch.commit().unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::Open);
        assert_eq!(channel.capacity, 500_00000000);
        assert_eq!(channel.funding_tx_hash, funding_tx_hash.to_vec());
        assert_eq!(channel.funding_output_index, 0);
        assert_eq!(channel.open_block, 5000);
        assert_eq!(channel.funding_lock_args, funding_lock_args.to_vec());
        assert!(channel.participants.contains(&participant.to_vec()));

        // Verify addr_fiber_channel index
        let addr_channels = store.list_addr_fiber_channels(&participant, 10).unwrap();
        assert_eq!(addr_channels.len(), 1);
        assert_eq!(addr_channels[0].0, channel_id);
    }

    #[test]
    fn test_channel_close_updates_state() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];

        // First open the channel
        let open_metadata =
            make_channel_open_metadata(&funding_tx_hash, 0, 500_00000000, &funding_lock_args);
        let open_actions = make_tx_actions_with_fiber_action(
            &[0x40; 32],
            5000,
            1_700_000_000,
            &participant,
            "channel_open",
            open_metadata,
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &open_actions).unwrap();
        batch.commit().unwrap();

        // Now close the channel
        let close_metadata = serde_json::json!({
            "event": "channel_close",
            "channelOutpoint": channel_outpoint_hex(&funding_tx_hash, 0),
            "capacity": "50000000000",
            "fundingLockArgs": format!("0x{}", hex::encode(funding_lock_args)),
        });
        let close_actions = make_tx_actions_with_fiber_action(
            &[0x41; 32],
            5001,
            1_700_000_010,
            &participant,
            "channel_close",
            close_metadata,
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &close_actions).unwrap();
        batch.commit().unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::CooperativelyClosed);
        assert_eq!(channel.close_tx_hash, Some(vec![0x41; 32]));
        assert_eq!(channel.close_block, Some(5001));
    }

    #[test]
    fn test_channel_open_and_close_in_same_uncommitted_batch() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];

        let open_actions = make_tx_actions_with_fiber_action(
            &funding_tx_hash,
            5000,
            1_700_000_000,
            &participant,
            "channel_open",
            make_channel_open_metadata(&funding_tx_hash, 0, 500_00000000, &funding_lock_args),
        );
        let close_actions = make_tx_actions_with_fiber_action(
            &[0x41; 32],
            5016,
            1_700_000_160,
            &participant,
            "channel_close",
            serde_json::json!({
                "event": "channel_close",
                "channelOutpoint": channel_outpoint_hex(&funding_tx_hash, 0),
                "capacity": "50000000000",
                "fundingLockArgs": format!("0x{}", hex::encode(funding_lock_args)),
            }),
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &open_actions).unwrap();
        process_fiber_channel_events(&mut batch, &close_actions).unwrap();
        batch.commit().unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::CooperativelyClosed);
        assert_eq!(channel.open_block, 5000);
        assert_eq!(channel.close_block, Some(5016));
        assert_eq!(channel.close_tx_hash, Some(vec![0x41; 32]));
    }

    #[test]
    fn test_force_close_revocation_and_settlement_in_same_uncommitted_batch() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];

        let mut commitment_args_v1 = vec![0xDD; 20];
        commitment_args_v1.extend_from_slice(&100u64.to_le_bytes());
        commitment_args_v1.extend_from_slice(&1u64.to_be_bytes());
        commitment_args_v1.extend_from_slice(&[0xE1; 20]);
        commitment_args_v1.push(0x01);

        let mut commitment_args_v2 = vec![0xDD; 20];
        commitment_args_v2.extend_from_slice(&100u64.to_le_bytes());
        commitment_args_v2.extend_from_slice(&2u64.to_be_bytes());
        commitment_args_v2.extend_from_slice(&[0xE2; 20]);
        commitment_args_v2.push(0x01);

        let open_actions = make_tx_actions_with_fiber_action(
            &funding_tx_hash,
            5000,
            1_700_000_000,
            &participant,
            "channel_open",
            make_channel_open_metadata(&funding_tx_hash, 0, 500_00000000, &funding_lock_args),
        );
        let force_close_actions = make_tx_actions_with_fiber_action(
            &[0x42; 32],
            5001,
            1_700_000_010,
            &participant,
            "force_close",
            serde_json::json!({
                "event": "force_close",
                "channelOutpoint": channel_outpoint_hex(&funding_tx_hash, 0),
                "capacity": "50000000000",
                "fundingLockArgs": format!("0x{}", hex::encode(funding_lock_args)),
                "commitmentLockArgs": format!("0x{}", hex::encode(&commitment_args_v1)),
                "commitmentOutputIndex": 0,
            }),
        );
        let revocation_actions = make_tx_actions_with_fiber_action(
            &[0x44; 32],
            5002,
            1_700_000_020,
            &participant,
            "commitment_revocation",
            serde_json::json!({
                "event": "commitment_revocation",
                "oldCommitmentLockArgs": format!("0x{}", hex::encode(&commitment_args_v1)),
                "newCommitmentLockArgs": format!("0x{}", hex::encode(&commitment_args_v2)),
                "newCommitmentOutputIndex": 0,
            }),
        );
        let settlement_actions = make_tx_actions_with_fiber_action(
            &[0x46; 32],
            5003,
            1_700_000_030,
            &participant,
            "settlement",
            serde_json::json!({
                "event": "settlement",
                "capacity": "50000000000",
                "commitmentLockArgs": format!("0x{}", hex::encode(&commitment_args_v2)),
            }),
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &open_actions).unwrap();
        process_fiber_channel_events(&mut batch, &force_close_actions).unwrap();
        process_fiber_channel_events(&mut batch, &revocation_actions).unwrap();
        process_fiber_channel_events(&mut batch, &settlement_actions).unwrap();
        batch.commit().unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::Settled);
        assert_eq!(channel.commitment_tx_hash, Some(vec![0x44; 32]));
        assert_eq!(channel.settlement_tx_hash, Some(vec![0x46; 32]));

        let hash_v1 = blake2b_hash(&commitment_args_v1);
        let hash_v2 = blake2b_hash(&commitment_args_v2);
        assert!(store
            .get_fiber_channel_id_by_commitment(&hash_v1)
            .unwrap()
            .is_none());
        assert_eq!(
            store
                .get_fiber_channel_id_by_commitment(&hash_v2)
                .unwrap()
                .unwrap(),
            channel_id
        );
    }

    #[test]
    fn test_reused_funding_args_closes_channel_by_outpoint() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let first_funding_tx_hash = [0x10; 32];
        let second_funding_tx_hash = [0x11; 32];
        let reused_funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];

        for (funding_tx_hash, block_number) in [
            (first_funding_tx_hash, 5000),
            (second_funding_tx_hash, 5001),
        ] {
            let metadata = make_channel_open_metadata(
                &funding_tx_hash,
                0,
                500_00000000,
                &reused_funding_lock_args,
            );
            let actions = make_tx_actions_with_fiber_action(
                &funding_tx_hash,
                block_number,
                1_700_000_000 + block_number,
                &participant,
                "channel_open",
                metadata,
            );
            let mut batch = StoreBatch::new(&store);
            process_fiber_channel_events(&mut batch, &actions).unwrap();
            batch.commit().unwrap();
        }

        let close_metadata = serde_json::json!({
            "event": "channel_close",
            "channelOutpoint": channel_outpoint_hex(&first_funding_tx_hash, 0),
            "capacity": "50000000000",
            "fundingLockArgs": format!("0x{}", hex::encode(reused_funding_lock_args)),
        });
        let close_actions = make_tx_actions_with_fiber_action(
            &[0x41; 32],
            5002,
            1_700_005_002,
            &participant,
            "channel_close",
            close_metadata,
        );
        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &close_actions).unwrap();
        batch.commit().unwrap();

        let first_channel_id = keys::encode_fiber_channel_id(&first_funding_tx_hash, 0);
        let second_channel_id = keys::encode_fiber_channel_id(&second_funding_tx_hash, 0);
        assert_eq!(
            store
                .get_fiber_channel(&first_channel_id)
                .unwrap()
                .unwrap()
                .state,
            FiberChannelState::CooperativelyClosed
        );
        assert_eq!(
            store
                .get_fiber_channel(&second_channel_id)
                .unwrap()
                .unwrap()
                .state,
            FiberChannelState::Open
        );
    }

    #[test]
    fn test_force_close_updates_state_and_adds_commitment() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];

        // Open channel
        let open_metadata =
            make_channel_open_metadata(&funding_tx_hash, 0, 500_00000000, &funding_lock_args);
        let open_actions = make_tx_actions_with_fiber_action(
            &[0x40; 32],
            5000,
            1_700_000_000,
            &participant,
            "channel_open",
            open_metadata,
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &open_actions).unwrap();
        batch.commit().unwrap();

        // Force close
        let mut commitment_args = vec![0xDD; 20]; // pubkey_hash
        commitment_args.extend_from_slice(&100u64.to_le_bytes());
        commitment_args.extend_from_slice(&1u64.to_be_bytes());
        commitment_args.extend_from_slice(&[0xEE; 20]);
        commitment_args.push(0x01);

        let force_close_metadata = serde_json::json!({
            "event": "force_close",
            "channelOutpoint": channel_outpoint_hex(&funding_tx_hash, 0),
            "capacity": "50000000000",
            "fundingLockArgs": format!("0x{}", hex::encode(funding_lock_args)),
            "commitmentLockArgs": format!("0x{}", hex::encode(&commitment_args)),
            "commitmentOutputIndex": 0,
        });
        let fc_actions = make_tx_actions_with_fiber_action(
            &[0x42; 32],
            5002,
            1_700_000_020,
            &participant,
            "force_close",
            force_close_metadata,
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &fc_actions).unwrap();
        batch.commit().unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::ForceClosed);
        assert_eq!(channel.close_tx_hash, Some(vec![0x42; 32]));
        assert_eq!(channel.commitment_tx_hash, Some(vec![0x42; 32]));

        // Verify commitment index
        let commitment_hash = blake2b_hash(&commitment_args);
        let looked_up = store
            .get_fiber_channel_id_by_commitment(&commitment_hash)
            .unwrap()
            .unwrap();
        assert_eq!(looked_up, channel_id);
    }

    /// The detector emits `force_close` only with a commitment output the
    /// arbiter accepted, so metadata naming 40-byte args (no deployed layout)
    /// is a detector bug: the writer fails with context instead of tracking it.
    #[test]
    fn test_force_close_with_args_the_arbiter_rejects_is_a_detector_bug() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let funding_tx_hash = [0x10; 32];
        let participant = [0xAA; 32];
        let open_actions = make_tx_actions_with_fiber_action(
            &[0x40; 32],
            5000,
            1_700_000_000,
            &participant,
            "channel_open",
            make_channel_open_metadata(&funding_tx_hash, 0, 500_00000000, &[0xCC; 20]),
        );
        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &open_actions).unwrap();
        batch.commit().unwrap();

        let mut commitment_args = vec![0xDD; 20];
        commitment_args.extend_from_slice(&100u64.to_le_bytes());
        commitment_args.extend_from_slice(&1u64.to_be_bytes());
        commitment_args.extend_from_slice(&[0xEE; 4]);
        assert_eq!(commitment_args.len(), 40);
        let fc_actions = make_tx_actions_with_fiber_action(
            &[0x42; 32],
            5002,
            1_700_000_020,
            &participant,
            "force_close",
            serde_json::json!({
                "event": "force_close",
                "channelOutpoint": channel_outpoint_hex(&funding_tx_hash, 0),
                "capacity": "50000000000",
                "commitmentLockArgs": format!("0x{}", hex::encode(&commitment_args)),
                "commitmentOutputIndex": 0,
            }),
        );
        let mut batch = StoreBatch::new(&store);
        let error = process_fiber_channel_events(&mut batch, &fc_actions)
            .expect_err("a tracked commitment the arbiter rejects is a detector bug");
        let message = error.to_string();
        assert!(
            message.contains("fits no commitment-lock layout")
                && message.contains("args_len=40")
                && message.contains("block=5002"),
            "unexpected error: {message}"
        );
    }

    #[test]
    fn test_settlement_updates_state() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];

        // Open channel
        let open_metadata =
            make_channel_open_metadata(&funding_tx_hash, 0, 500_00000000, &funding_lock_args);
        let open_actions = make_tx_actions_with_fiber_action(
            &[0x40; 32],
            5000,
            1_700_000_000,
            &participant,
            "channel_open",
            open_metadata,
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &open_actions).unwrap();
        batch.commit().unwrap();

        // Force close (to create commitment index)
        let mut commitment_args = vec![0xDD; 20];
        commitment_args.extend_from_slice(&100u64.to_le_bytes());
        commitment_args.extend_from_slice(&1u64.to_be_bytes());
        commitment_args.extend_from_slice(&[0xEE; 20]);
        commitment_args.push(0x01);

        let force_close_metadata = serde_json::json!({
            "event": "force_close",
            "channelOutpoint": channel_outpoint_hex(&funding_tx_hash, 0),
            "capacity": "50000000000",
            "fundingLockArgs": format!("0x{}", hex::encode(funding_lock_args)),
            "commitmentLockArgs": format!("0x{}", hex::encode(&commitment_args)),
            "commitmentOutputIndex": 0,
        });
        let fc_actions = make_tx_actions_with_fiber_action(
            &[0x42; 32],
            5002,
            1_700_000_020,
            &participant,
            "force_close",
            force_close_metadata,
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &fc_actions).unwrap();
        batch.commit().unwrap();

        // Settlement
        let settlement_metadata = serde_json::json!({
            "event": "settlement",
            "capacity": "50000000000",
            "commitmentLockArgs": format!("0x{}", hex::encode(&commitment_args)),
        });
        let settle_actions = make_tx_actions_with_fiber_action(
            &[0x43; 32],
            5003,
            1_700_000_030,
            &participant,
            "settlement",
            settlement_metadata,
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &settle_actions).unwrap();
        batch.commit().unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::Settled);
        assert_eq!(channel.settlement_tx_hash, Some(vec![0x43; 32]));
        assert_eq!(channel.settlement_block, Some(5003));
    }

    // ═══════════════════════════════════════════════════════════════════
    // Real captured chain vectors (fetched from local mainnet/testnet CKB
    // nodes on 2026-08-03; hermetic constants, no network in tests).
    // ═══════════════════════════════════════════════════════════════════

    /// Bug 1 red test (audit B2): channel_open metadata carrying the funding
    /// output's UDT identity must be persisted on the channel row.
    /// Vector: testnet USDI-funded open tx 0x4d49307f… (block 20565583),
    /// funding output USDI type script hash 0x07ac97b5…, amount 1_000_000_050.
    #[test]
    fn test_channel_open_persists_udt_fields_from_metadata() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let funding_tx_hash = decode_hex_with_prefix(
            "0x4d49307f8d0572947e53bfbf35b06ce9c56a4affa43eef1a3ded311b67e28e4c",
        )
        .unwrap();
        let usdi_type_hash = "0x07ac97b5ff3df4b49f59a59f4d80d33d22c1263a57467c512c93b9c29b7a0de3";
        // Non-fiber participants of the real open tx, sorted (see detector test).
        let participant_a = "0x82d8b56da3115bcf8e7f4ebb05415e271967d14a2326d285d32bff3290f5b34f";
        let participant_b = "0xe121dad700de2ac100e79d7bdbc505e4b63760aed7718c4170f0a46a2afb13cb";

        let metadata = serde_json::json!({
            "event": "channel_open",
            "channelOutpoint": channel_outpoint_hex(&funding_tx_hash, 0),
            "capacity": "36000000000",
            "fundingLockArgs": "0x00510ea5249c2b102ab35607ee04418ae47cb83b",
            "udtTypeHash": usdi_type_hash,
            "udtAmount": "1000000050",
            "participants": [participant_a, participant_b],
        });
        let actions = make_tx_actions_with_fiber_action(
            &funding_tx_hash,
            20565583,
            1_774_580_273_479,
            &[0xAA; 32],
            "channel_open",
            metadata,
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &actions).unwrap();
        batch.commit().unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.capacity, 36_000_000_000);
        assert_eq!(
            channel.udt_type_hash,
            Some(decode_hex_with_prefix(usdi_type_hash).unwrap())
        );
        assert_eq!(channel.udt_amount, Some(1_000_000_050u128));
        // Participants come from the detector metadata (non-fiber owners),
        // matching the bulk reducer — NOT from the raw tx participant list.
        assert_eq!(
            channel.participants,
            vec![
                decode_hex_with_prefix(participant_a).unwrap(),
                decode_hex_with_prefix(participant_b).unwrap(),
            ]
        );
        // Both metadata participants must be indexed for address lookup.
        assert_eq!(
            store
                .list_addr_fiber_channels(&decode_hex_with_prefix(participant_a).unwrap(), 10)
                .unwrap()
                .len(),
            1
        );
    }

    /// A channel_open without UDT metadata stays a pure-CKB channel.
    #[test]
    fn test_channel_open_without_udt_metadata_persists_none() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let funding_tx_hash = [0x10; 32];
        let metadata = make_channel_open_metadata(&funding_tx_hash, 0, 500_00000000, &[0xCC; 20]);
        let actions = make_tx_actions_with_fiber_action(
            &[0x40; 32],
            5000,
            1_700_000_000,
            &[0xAA; 32],
            "channel_open",
            metadata,
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &actions).unwrap();
        batch.commit().unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.udt_type_hash, None);
        assert_eq!(channel.udt_amount, None);
    }

    /// Bug 3 red test (audit B3): the live force_close path must persist
    /// delay_epoch and commitment_output_index exactly as the bulk reducer
    /// does. Vector: mainnet force close 0x2bce4f4c… (block 15676315) of
    /// channel 0x18e21924…:0. The bulk-built DB row for this channel carries
    /// delayEpoch 11529216145580097542 (0xA000010000000006, from the 36-byte
    /// commitment args) and the commitment output at index 0.
    #[test]
    fn test_force_close_persists_delay_epoch_and_commitment_output_index() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let funding_tx_hash = decode_hex_with_prefix(
            "0x18e21924d3590e865473aa6e16be7a1d45c2b990d5519c03b82d371467783789",
        )
        .unwrap();
        let commitment_args_hex =
            "0xac47cad13bef8a2b025abb8726b72bc59d6ffdef06000000000100a00000000000000000";

        let open_metadata = serde_json::json!({
            "event": "channel_open",
            "channelOutpoint": channel_outpoint_hex(&funding_tx_hash, 0),
            "capacity": "106200000000",
            "fundingLockArgs": "0xac47cad13bef8a2b025abb8726b72bc59d6ffdef",
            "participants": [
                "0x5a76ef0a255f2703c47c697332bc0e8fefdc02ef58a7f874143ba7d79bd31548",
                "0x724f15b7e78b82b068f69d442a0993b549ef59d2f7a035066a6cc54847396bf6",
            ],
        });
        let open_actions = make_tx_actions_with_fiber_action(
            &funding_tx_hash,
            15676252,
            1_742_364_647_196,
            &[0xAA; 32],
            "channel_open",
            open_metadata,
        );
        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &open_actions).unwrap();
        batch.commit().unwrap();

        let force_close_metadata = serde_json::json!({
            "event": "force_close",
            "channelOutpoint": channel_outpoint_hex(&funding_tx_hash, 0),
            "capacity": "106200000000",
            "fundingLockArgs": "0xac47cad13bef8a2b025abb8726b72bc59d6ffdef",
            "commitmentLockArgs": commitment_args_hex,
            "commitmentOutputIndex": 0,
        });
        let fc_tx_hash = decode_hex_with_prefix(
            "0x2bce4f4cdd42a23386325ae204bbebfb94dba267dedbe80569e1553c2fedcc7f",
        )
        .unwrap();
        let fc_actions = make_tx_actions_with_fiber_action(
            &fc_tx_hash,
            15676315,
            1_742_365_295_267,
            &[0xAA; 32],
            "force_close",
            force_close_metadata,
        );
        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &fc_actions).unwrap();
        batch.commit().unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::ForceClosed);
        assert_eq!(channel.close_tx_hash, Some(fc_tx_hash.clone()));
        // Bulk parity: same values the bulk reducer wrote for this channel.
        assert_eq!(channel.delay_epoch, Some(11529216145580097542u64));
        assert_eq!(channel.commitment_output_index, Some(0));
        assert_eq!(channel.commitment_tx_hash, Some(fc_tx_hash));
    }

    /// Bug 3: commitment_revocation must rotate delay_epoch and
    /// commitment_output_index to the NEW commitment output, as bulk does.
    #[test]
    fn test_commitment_revocation_persists_delay_epoch_and_output_index() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];

        let open_actions = make_tx_actions_with_fiber_action(
            &[0x40; 32],
            5000,
            1_700_000_000,
            &participant,
            "channel_open",
            make_channel_open_metadata(&funding_tx_hash, 0, 500_00000000, &funding_lock_args),
        );
        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &open_actions).unwrap();
        batch.commit().unwrap();

        let mut commitment_args_v1 = vec![0xDD; 20];
        commitment_args_v1.extend_from_slice(&100u64.to_le_bytes());
        commitment_args_v1.extend_from_slice(&1u64.to_be_bytes());
        let mut commitment_args_v2 = vec![0xDD; 20];
        commitment_args_v2.extend_from_slice(&250u64.to_le_bytes());
        commitment_args_v2.extend_from_slice(&2u64.to_be_bytes());

        let fc_actions = make_tx_actions_with_fiber_action(
            &[0x42; 32],
            5002,
            1_700_000_020,
            &participant,
            "force_close",
            serde_json::json!({
                "event": "force_close",
                "channelOutpoint": channel_outpoint_hex(&funding_tx_hash, 0),
                "capacity": "50000000000",
                "fundingLockArgs": format!("0x{}", hex::encode(funding_lock_args)),
                "commitmentLockArgs": format!("0x{}", hex::encode(&commitment_args_v1)),
                "commitmentOutputIndex": 0,
            }),
        );
        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &fc_actions).unwrap();
        batch.commit().unwrap();

        let rev_actions = make_tx_actions_with_fiber_action(
            &[0x44; 32],
            5004,
            1_700_000_040,
            &participant,
            "commitment_revocation",
            serde_json::json!({
                "event": "commitment_revocation",
                "oldCommitmentLockArgs": format!("0x{}", hex::encode(&commitment_args_v1)),
                "newCommitmentLockArgs": format!("0x{}", hex::encode(&commitment_args_v2)),
                "newCommitmentOutputIndex": 0,
                "newCommitmentOutputIndex": 1,
            }),
        );
        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &rev_actions).unwrap();
        batch.commit().unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::ForceClosed);
        // Rotated to the NEW commitment output's delay epoch and index.
        assert_eq!(channel.delay_epoch, Some(250));
        assert_eq!(channel.commitment_output_index, Some(1));
    }

    /// Bug 3 (failure-policy unification): an event naming a channel with no
    /// indexed open is an invariant violation — the live path must fail fast
    /// exactly like the bulk reducer, with the outpoint and block in context.
    #[test]
    fn test_channel_close_unknown_channel_fails_fast() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let close_metadata = serde_json::json!({
            "event": "channel_close",
            "channelOutpoint": channel_outpoint_hex(&[0x10; 32], 0),
            "capacity": "50000000000",
            "fundingLockArgs": "0xcccccccccccccccccccccccccccccccccccccccc",
        });
        let actions = make_tx_actions_with_fiber_action(
            &[0x41; 32],
            5001,
            1_700_000_010,
            &[0xAA; 32],
            "channel_close",
            close_metadata,
        );

        let mut batch = StoreBatch::new(&store);
        let error = process_fiber_channel_events(&mut batch, &actions).unwrap_err();
        let message = error.to_string();
        assert!(
            message.contains("1010101010"),
            "error must name the funding outpoint: {message}"
        );
        assert!(
            message.contains("5001"),
            "error must carry the block number: {message}"
        );
    }

    #[test]
    fn test_force_close_unknown_channel_fails_fast() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let metadata = serde_json::json!({
            "event": "force_close",
            "channelOutpoint": channel_outpoint_hex(&[0x12; 32], 0),
            "capacity": "50000000000",
            "fundingLockArgs": "0xcccccccccccccccccccccccccccccccccccccccc",
            "commitmentLockArgs": format!(
                "0x{}",
                hex::encode({
                    let mut args = vec![0xDD; 20];
                    args.extend_from_slice(&100u64.to_le_bytes());
                    args.extend_from_slice(&1u64.to_be_bytes());
                    args
                })
            ),
            "commitmentOutputIndex": 0,
        });
        let actions = make_tx_actions_with_fiber_action(
            &[0x42; 32],
            5002,
            1_700_000_020,
            &[0xAA; 32],
            "force_close",
            metadata,
        );

        let mut batch = StoreBatch::new(&store);
        assert!(process_fiber_channel_events(&mut batch, &actions).is_err());
    }

    #[test]
    fn test_settlement_unknown_channel_fails_fast() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let mut commitment_args = vec![0xDD; 20];
        commitment_args.extend_from_slice(&100u64.to_le_bytes());
        commitment_args.extend_from_slice(&1u64.to_be_bytes());
        let metadata = serde_json::json!({
            "event": "settlement",
            "capacity": "50000000000",
            "commitmentLockArgs": format!("0x{}", hex::encode(&commitment_args)),
        });
        let actions = make_tx_actions_with_fiber_action(
            &[0x43; 32],
            5003,
            1_700_000_030,
            &[0xAA; 32],
            "settlement",
            metadata,
        );

        let mut batch = StoreBatch::new(&store);
        assert!(process_fiber_channel_events(&mut batch, &actions).is_err());
    }

    #[test]
    fn test_commitment_revocation_unknown_channel_fails_fast() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let mut old_args = vec![0xDD; 20];
        old_args.extend_from_slice(&100u64.to_le_bytes());
        old_args.extend_from_slice(&1u64.to_be_bytes());
        let mut new_args = vec![0xEE; 20];
        new_args.extend_from_slice(&100u64.to_le_bytes());
        new_args.extend_from_slice(&2u64.to_be_bytes());
        let metadata = serde_json::json!({
            "event": "commitment_revocation",
            "oldCommitmentLockArgs": format!("0x{}", hex::encode(&old_args)),
            "newCommitmentLockArgs": format!("0x{}", hex::encode(&new_args)),
            "newCommitmentOutputIndex": 0,
            "newCommitmentOutputIndex": 0,
        });
        let actions = make_tx_actions_with_fiber_action(
            &[0x44; 32],
            5004,
            1_700_000_040,
            &[0xAA; 32],
            "commitment_revocation",
            metadata,
        );

        let mut batch = StoreBatch::new(&store);
        assert!(process_fiber_channel_events(&mut batch, &actions).is_err());
    }

    #[test]
    fn test_no_fiber_actions_is_noop() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let actions = make_tx_actions(
            &[0x50; 32],
            6000,
            1_700_100_000,
            vec![make_participant(&[0xAA; 32])],
            vec![], // no fiber actions
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &actions).unwrap();
        batch.commit().unwrap();

        // No channels should exist
        let channels = store.list_fiber_channels(10, None, None).unwrap();
        assert!(channels.is_empty());
    }

    /// A second `channel_open` on one funding outpoint cannot happen on-chain
    /// (a live cell is consumed once), so it is a hard failure: it means replay
    /// or reorg mishandling.
    #[test]
    fn test_duplicate_channel_open_still_fails_fast() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let funding_tx_hash = [0x13; 32];
        let metadata = make_channel_open_metadata(&funding_tx_hash, 0, 500_00000000, &[0xCC; 20]);
        let actions = make_tx_actions_with_fiber_action(
            &[0x45; 32],
            5005,
            1_700_000_050,
            &[0xAA; 32],
            "channel_open",
            metadata.clone(),
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &actions).unwrap();
        batch.commit().unwrap();

        let replay = make_tx_actions_with_fiber_action(
            &[0x46; 32],
            5006,
            1_700_000_060,
            &[0xAA; 32],
            "channel_open",
            metadata,
        );
        let mut batch = StoreBatch::new(&store);
        let error = process_fiber_channel_events(&mut batch, &replay).unwrap_err();
        assert!(error.to_string().contains("duplicate fiber channel_open"));
    }

    #[test]
    fn test_channel_open_multiple_participants() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant_a = [0xAA; 32];
        let participant_b = [0xBB; 32];

        let metadata = make_channel_open_metadata_with_participants(
            &funding_tx_hash,
            0,
            500_00000000,
            &funding_lock_args,
            &[&participant_a[..], &participant_b[..]],
        );

        let actions = make_tx_actions_with_participants_fiber_action(
            &[0x40; 32],
            5000,
            1_700_000_000,
            &[&participant_a[..], &participant_b[..]],
            "channel_open",
            metadata,
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &actions).unwrap();
        batch.commit().unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.participants.len(), 2);

        // Both participants should be indexed
        let a_channels = store.list_addr_fiber_channels(&participant_a, 10).unwrap();
        assert_eq!(a_channels.len(), 1);
        let b_channels = store.list_addr_fiber_channels(&participant_b, 10).unwrap();
        assert_eq!(b_channels.len(), 1);
    }

    #[test]
    fn test_commitment_revocation_rotates_hash() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];

        // Open channel
        let open_metadata =
            make_channel_open_metadata(&funding_tx_hash, 0, 500_00000000, &funding_lock_args);
        let open_actions = make_tx_actions_with_fiber_action(
            &[0x40; 32],
            5000,
            1_700_000_000,
            &participant,
            "channel_open",
            open_metadata,
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &open_actions).unwrap();
        batch.commit().unwrap();

        // Force close
        let mut commitment_args_v1 = vec![0xDD; 20];
        commitment_args_v1.extend_from_slice(&100u64.to_le_bytes());
        commitment_args_v1.extend_from_slice(&1u64.to_be_bytes());
        commitment_args_v1.extend_from_slice(&[0xE1; 20]);
        commitment_args_v1.push(0x01);

        let force_close_metadata = serde_json::json!({
            "event": "force_close",
            "channelOutpoint": channel_outpoint_hex(&funding_tx_hash, 0),
            "capacity": "50000000000",
            "fundingLockArgs": format!("0x{}", hex::encode(funding_lock_args)),
            "commitmentLockArgs": format!("0x{}", hex::encode(&commitment_args_v1)),
            "commitmentOutputIndex": 0,
        });
        let fc_actions = make_tx_actions_with_fiber_action(
            &[0x42; 32],
            5002,
            1_700_000_020,
            &participant,
            "force_close",
            force_close_metadata,
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &fc_actions).unwrap();
        batch.commit().unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let hash_v1 = blake2b_hash(&commitment_args_v1);
        assert!(store
            .get_fiber_channel_id_by_commitment(&hash_v1)
            .unwrap()
            .is_some());

        // Commitment revocation: v1 → v2
        let mut commitment_args_v2 = vec![0xDD; 20];
        commitment_args_v2.extend_from_slice(&100u64.to_le_bytes());
        commitment_args_v2.extend_from_slice(&1u64.to_be_bytes());
        commitment_args_v2.extend_from_slice(&[0xE2; 20]); // different settlement_hash
        commitment_args_v2.push(0x01);

        let revocation_metadata = serde_json::json!({
            "event": "commitment_revocation",
            "oldCommitmentLockArgs": format!("0x{}", hex::encode(&commitment_args_v1)),
            "newCommitmentLockArgs": format!("0x{}", hex::encode(&commitment_args_v2)),
            "newCommitmentOutputIndex": 0,
        });
        let rev_actions = make_tx_actions_with_fiber_action(
            &[0x44; 32],
            5004,
            1_700_000_040,
            &participant,
            "commitment_revocation",
            revocation_metadata,
        );

        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &rev_actions).unwrap();
        batch.commit().unwrap();

        // Old hash should be gone, new hash should map to the channel
        let hash_v2 = blake2b_hash(&commitment_args_v2);
        assert!(store
            .get_fiber_channel_id_by_commitment(&hash_v1)
            .unwrap()
            .is_none());
        assert_eq!(
            store
                .get_fiber_channel_id_by_commitment(&hash_v2)
                .unwrap()
                .unwrap(),
            channel_id
        );

        // Channel state should remain ForceClosed
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::ForceClosed);
        assert_eq!(channel.commitment_tx_hash, Some(vec![0x44; 32]));
    }

    #[test]
    fn test_revocation_chain_then_settlement() {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();

        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];

        // Open
        let open_metadata =
            make_channel_open_metadata(&funding_tx_hash, 0, 500_00000000, &funding_lock_args);
        let open_actions = make_tx_actions_with_fiber_action(
            &[0x40; 32],
            5000,
            1_700_000_000,
            &participant,
            "channel_open",
            open_metadata,
        );
        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &open_actions).unwrap();
        batch.commit().unwrap();

        // Force close with v1
        let mut args_v1 = vec![0xDD; 20];
        args_v1.extend_from_slice(&100u64.to_le_bytes());
        args_v1.extend_from_slice(&1u64.to_be_bytes());
        args_v1.extend_from_slice(&[0xE1; 20]);
        args_v1.push(0x01);

        let fc_meta = serde_json::json!({
            "event": "force_close",
            "channelOutpoint": channel_outpoint_hex(&funding_tx_hash, 0),
            "capacity": "50000000000",
            "fundingLockArgs": format!("0x{}", hex::encode(funding_lock_args)),
            "commitmentLockArgs": format!("0x{}", hex::encode(&args_v1)),
            "commitmentOutputIndex": 0,
        });
        let fc_actions = make_tx_actions_with_fiber_action(
            &[0x42; 32],
            5002,
            1_700_000_020,
            &participant,
            "force_close",
            fc_meta,
        );
        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &fc_actions).unwrap();
        batch.commit().unwrap();

        // Revocation 1: v1 → v2
        let mut args_v2 = vec![0xDD; 20];
        args_v2.extend_from_slice(&100u64.to_le_bytes());
        args_v2.extend_from_slice(&1u64.to_be_bytes());
        args_v2.extend_from_slice(&[0xE2; 20]);
        args_v2.push(0x01);

        let rev1_meta = serde_json::json!({
            "event": "commitment_revocation",
            "oldCommitmentLockArgs": format!("0x{}", hex::encode(&args_v1)),
            "newCommitmentLockArgs": format!("0x{}", hex::encode(&args_v2)),
            "newCommitmentOutputIndex": 0,
        });
        let rev1_actions = make_tx_actions_with_fiber_action(
            &[0x44; 32],
            5004,
            1_700_000_040,
            &participant,
            "commitment_revocation",
            rev1_meta,
        );
        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &rev1_actions).unwrap();
        batch.commit().unwrap();

        // Revocation 2: v2 → v3
        let mut args_v3 = vec![0xDD; 20];
        args_v3.extend_from_slice(&100u64.to_le_bytes());
        args_v3.extend_from_slice(&1u64.to_be_bytes());
        args_v3.extend_from_slice(&[0xE3; 20]);
        args_v3.push(0x01);

        let rev2_meta = serde_json::json!({
            "event": "commitment_revocation",
            "oldCommitmentLockArgs": format!("0x{}", hex::encode(&args_v2)),
            "newCommitmentLockArgs": format!("0x{}", hex::encode(&args_v3)),
            "newCommitmentOutputIndex": 0,
        });
        let rev2_actions = make_tx_actions_with_fiber_action(
            &[0x45; 32],
            5005,
            1_700_000_050,
            &participant,
            "commitment_revocation",
            rev2_meta,
        );
        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &rev2_actions).unwrap();
        batch.commit().unwrap();

        // Settlement using v3
        let settle_meta = serde_json::json!({
            "event": "settlement",
            "capacity": "50000000000",
            "commitmentLockArgs": format!("0x{}", hex::encode(&args_v3)),
        });
        let settle_actions = make_tx_actions_with_fiber_action(
            &[0x46; 32],
            5006,
            1_700_000_060,
            &participant,
            "settlement",
            settle_meta,
        );
        let mut batch = StoreBatch::new(&store);
        process_fiber_channel_events(&mut batch, &settle_actions).unwrap();
        batch.commit().unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::Settled);
        assert_eq!(channel.settlement_tx_hash, Some(vec![0x46; 32]));
        assert_eq!(channel.settlement_block, Some(5006));

        // Only v3 hash should exist, v1 and v2 should be gone
        let hash_v1 = blake2b_hash(&args_v1);
        let hash_v2 = blake2b_hash(&args_v2);
        let hash_v3 = blake2b_hash(&args_v3);
        assert!(store
            .get_fiber_channel_id_by_commitment(&hash_v1)
            .unwrap()
            .is_none());
        assert!(store
            .get_fiber_channel_id_by_commitment(&hash_v2)
            .unwrap()
            .is_none());
        assert_eq!(
            store
                .get_fiber_channel_id_by_commitment(&hash_v3)
                .unwrap()
                .unwrap(),
            channel_id
        );
    }
}
