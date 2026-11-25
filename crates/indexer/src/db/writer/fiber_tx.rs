//! A transaction's Fiber shape, and the channel transitions it resolves to.
//!
//! Plan 2026-11-12 ruling D1: Fiber channels are tracked per cell (out
//! point), not per transaction event. Two pure functions carry the rule
//! table:
//!
//! - **Shape** ([`FiberTxShape`], stateless): which inputs and outputs of a
//!   transaction have which Fiber role (the parser's role function), with
//!   their out points, plus the locks of the cells with no Fiber role — a
//!   channel's participants. The activity detector uses only this.
//! - **Resolve** ([`resolve`], stateful through one lookup): the shape plus
//!   "which commitment out points are tracked, by which channel" gives the
//!   channel transitions. Only the bulk reducer (against its own maps) and the
//!   live writer (against the store) call it.
//!
//! A channel has ONE commitment cell at a time: every deployed commitment
//! lock checks a settlement's successor at output 0 only (fiber-scripts
//! e7e1c9ba51 `load_cell_lock(0, Source::Output)`, same code hash, hash type
//! and `args[0..36]`); several at once exist only in cooperatively signed,
//! crafted transactions. Per transaction, let T be the first tracked Fiber
//! input in input order ("tracked" = a funding input, always; a commitment
//! input whose out point is in the commitment index), and C the first
//! commitment-role output in output order:
//!
//! | Cell                              | Result                                                           |
//! | --------------------------------- | ---------------------------------------------------------------- |
//! | funding **output** (each)         | opens a channel, `channel_id` = blake2b of its out point         |
//! | funding **input** (each)          | closes its channel: force (C becomes its commitment) if it is T and C exists, else cooperative |
//! | commitment input K, tracked by Y  | K is Y's commitment; Y rotates to C if K is T and C exists, else Y settles |
//! | commitment input, not tracked     | an ordinary cell                                                 |
//! | C, when T exists                  | tracked (indexed) by T's channel                                 |
//! | any other commitment output       | an ordinary cell, never tracked                                  |
//!
//! A funding input is always tracked: every funding output opened a channel.
//! A commitment-role cell is never a participant, tracked or not.
//!
//! The activity's actions (`fiber_detector::fiber_shape_actions`, stateless)
//! give C to the FIRST Fiber input, tracked or not; this table gives it to T,
//! the first TRACKED one. Both rules are kept (re-sync round B, round 2, R1),
//! and the channel row is this table's reading. They differ only when an
//! untracked commitment-lock cell is spent ahead of T in a transaction with a
//! commitment output: ahead of a funding cell, the row reads a revocation of
//! the untracked cell and a close of the funding cell while T's channel is
//! force closed into C; ahead of a tracked commitment cell, the row reads a
//! revocation and a settlement of the tracked cell while its channel rotates
//! to C. Neither is the chain's own reading of that shape (which input's lock
//! validated C is in the witnesses' unlock paths), and only someone who can
//! unlock both cells can write it.
//!
//! [`apply_fiber_tx`] applies a transaction's transitions to a
//! [`FiberChannelStore`] — the live writer's store batch or the bulk reducer's
//! maps — so both sync paths run one calculation and write identical rows.

use std::collections::BTreeSet;

use anyhow::{anyhow, bail, ensure, Result};
use ckbadger_store::keys;
use ckbadger_store::types::{FiberChannel, FiberChannelState};

use super::activities::TxView;
use crate::parser::fiber::{
    fiber_cell_role, is_fiber_lock_on, parse_funding_udt_amount, CommitmentLock, FiberCellRole,
    FundingLockArgs, FUNDING_UDT_AMOUNT_LEN,
};
use crate::parser::registry::Network;

/// A cell's out point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct FiberOutPoint {
    pub(crate) tx_hash: [u8; 32],
    pub(crate) index: u32,
}

impl FiberOutPoint {
    pub(crate) const fn new(tx_hash: [u8; 32], index: u32) -> Self {
        Self { tx_hash, index }
    }

    /// The id of the channel a funding cell at this out point opens.
    pub(crate) fn channel_id(&self) -> Vec<u8> {
        keys::encode_fiber_channel_id(&self.tx_hash, self.index)
    }

    /// The 36-byte out-point key (`tx_hash ‖ index LE`): the commitment
    /// index's key and the out points of activity metadata.
    pub(crate) fn key(&self) -> Vec<u8> {
        keys::encode_fiber_outpoint(&self.tx_hash, self.index)
    }
}

impl std::fmt::Display for FiberOutPoint {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "0x{}:{}", hex::encode(self.tx_hash), self.index)
    }
}

/// A Fiber-role input cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FiberInputCell<'a> {
    pub(crate) out_point: FiberOutPoint,
    pub(crate) lock_args: &'a [u8],
    pub(crate) capacity: i64,
}

/// A Fiber-role input, in input order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FiberInput<'a> {
    Funding {
        cell: FiberInputCell<'a>,
        args: FundingLockArgs<'a>,
    },
    Commitment {
        cell: FiberInputCell<'a>,
        lock: CommitmentLock<'a>,
    },
}

/// The UDT a funding cell holds: its type script hash and the amount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FundingUdt {
    pub(crate) type_script_hash: Vec<u8>,
    pub(crate) amount: u128,
}

/// A funding output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FundingOutput<'a> {
    pub(crate) index: u32,
    pub(crate) capacity: u64,
    pub(crate) args: FundingLockArgs<'a>,
    /// `None` for a channel funded with plain CKB.
    pub(crate) udt: Option<FundingUdt>,
}

/// A commitment-role output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CommitmentOutput<'a> {
    pub(crate) index: u32,
    pub(crate) lock_args: &'a [u8],
    pub(crate) lock: CommitmentLock<'a>,
}

/// The Fiber shape of one transaction: its Fiber-role cells by the parser's
/// role function, and the locks of every other cell. Stateless: the same
/// transaction has the same shape whatever the indexer tracks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FiberTxShape<'a> {
    pub(crate) tx_hash: [u8; 32],
    /// Funding and commitment inputs, in input order.
    pub(crate) inputs: Vec<FiberInput<'a>>,
    /// Funding outputs, in output order.
    pub(crate) funding_outputs: Vec<FundingOutput<'a>>,
    /// Commitment outputs, in output order.
    pub(crate) commitment_outputs: Vec<CommitmentOutput<'a>>,
    /// Lock script hashes of every cell with NO Fiber role, inputs and
    /// outputs, sorted: the participants of a channel the transaction opens.
    /// A commitment-role cell is never one, tracked or not.
    pub(crate) participants: BTreeSet<Vec<u8>>,
}

impl<'a> FiberTxShape<'a> {
    pub(crate) fn new(tx_hash: [u8; 32]) -> Self {
        Self {
            tx_hash,
            inputs: Vec::new(),
            funding_outputs: Vec::new(),
            commitment_outputs: Vec::new(),
            participants: BTreeSet::new(),
        }
    }

    /// Whether the transaction has any Fiber-role cell.
    pub(crate) fn has_fiber_cells(&self) -> bool {
        !(self.inputs.is_empty()
            && self.funding_outputs.is_empty()
            && self.commitment_outputs.is_empty())
    }

    /// Record one input cell by its role. `false` for an ordinary cell, whose
    /// lock the caller records as a participant.
    pub(crate) fn record_input_role(
        &mut self,
        role: FiberCellRole<'a>,
        cell: FiberInputCell<'a>,
    ) -> bool {
        match role {
            FiberCellRole::Funding(args) => self.inputs.push(FiberInput::Funding { cell, args }),
            FiberCellRole::Commitment(lock) => {
                self.inputs.push(FiberInput::Commitment { cell, lock })
            }
            FiberCellRole::Ordinary => return false,
        }
        true
    }

    /// Record a funding output: its capacity, and when it carries a type
    /// script (`type_script_hash`) the UDT it holds. Both builders' one path;
    /// an `Err` is the caller's own cell facts contradicting the role function
    /// (which accepted the cell), so the caller adds the cell to the message.
    pub(crate) fn record_funding_output(
        &mut self,
        index: u32,
        capacity: i64,
        args: FundingLockArgs<'a>,
        typed: bool,
        type_script_hash: Option<&[u8]>,
        data: &[u8],
    ) -> Result<()> {
        let capacity = u64::try_from(capacity)
            .map_err(|_| anyhow!("fiber funding output capacity is negative: {capacity}"))?;
        let udt = if typed {
            let type_script_hash = type_script_hash.ok_or_else(|| {
                anyhow!("fiber funding output carries a type script with no type_script_hash")
            })?;
            let amount = parse_funding_udt_amount(data).ok_or_else(|| {
                anyhow!(
                    "fiber funding output accepted by the role function but its data cannot hold a \
                     {FUNDING_UDT_AMOUNT_LEN}-byte little-endian UDT amount: data_len={}",
                    data.len()
                )
            })?;
            Some(FundingUdt {
                type_script_hash: type_script_hash.to_vec(),
                amount,
            })
        } else {
            None
        };
        self.funding_outputs.push(FundingOutput {
            index,
            capacity,
            args,
            udt,
        });
        Ok(())
    }

    /// The shape of a transaction the activity builder sees (live sync, bulk
    /// history, the tx-pool mirror), by the parser's role function on
    /// `network`. `None` when no cell's lock pair runs a Fiber lock on the
    /// network — the shape would be empty — before any allocation.
    pub(crate) fn from_tx_view(network: Network, tx: &TxView<'a>) -> Result<Option<Self>> {
        if !(tx
            .inputs
            .iter()
            .any(|input| is_fiber_lock_on(network, input.lock_code_hash, input.lock_hash_type))
            || tx.outputs.iter().any(|output| {
                is_fiber_lock_on(network, output.lock_code_hash, output.lock_hash_type)
            }))
        {
            return Ok(None);
        }
        let tx_hash: [u8; 32] = tx.tx_hash.try_into().map_err(|_| {
            anyhow!(
                "fiber transaction hash is {} bytes, not 32",
                tx.tx_hash.len()
            )
        })?;
        let context = |side: &str, index: usize, error: anyhow::Error| {
            anyhow!(
                "{error}: block={} tx=0x{} {side}={index}",
                tx.block_number,
                hex::encode(tx.tx_hash)
            )
        };
        let mut shape = Self::new(tx_hash);
        for (index, input) in tx.inputs.iter().enumerate() {
            let role = fiber_cell_role(
                network,
                input.lock_code_hash,
                input.lock_hash_type,
                input.lock_args,
                input.type_code_hash.is_some(),
                input.data_size,
            )
            .map_err(|error| context("input", index, error))?;
            let previous_tx_hash: [u8; 32] = input.previous_tx_hash.try_into().map_err(|_| {
                context("input", index, anyhow!("previous tx hash is not 32 bytes"))
            })?;
            let cell = FiberInputCell {
                out_point: FiberOutPoint::new(previous_tx_hash, input.previous_output_index),
                lock_args: input.lock_args,
                capacity: input.capacity,
            };
            if !shape.record_input_role(role, cell) {
                shape.participants.insert(input.lock_script_hash.to_vec());
            }
        }
        for (position, output) in tx.outputs.iter().enumerate() {
            let index = u32::try_from(position)
                .map_err(|_| context("output", position, anyhow!("index exceeds u32")))?;
            match fiber_cell_role(
                network,
                output.lock_code_hash,
                output.lock_hash_type,
                output.lock_args,
                output.type_code_hash.is_some(),
                output.data_size,
            )
            .map_err(|error| context("output", position, error))?
            {
                FiberCellRole::Funding(args) => shape
                    .record_funding_output(
                        index,
                        output.capacity,
                        args,
                        output.type_code_hash.is_some(),
                        output.type_script_hash,
                        output.data,
                    )
                    .map_err(|error| context("output", position, error))?,
                FiberCellRole::Commitment(lock) => {
                    shape.commitment_outputs.push(CommitmentOutput {
                        index,
                        lock_args: output.lock_args,
                        lock,
                    })
                }
                FiberCellRole::Ordinary => {
                    shape.participants.insert(output.lock_script_hash.to_vec());
                }
            }
        }
        Ok(Some(shape))
    }
}

/// How a funding input's channel closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseKind {
    Cooperative,
    Force,
}

/// What spending a channel's tracked commitment cell does to the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpendOutcome {
    /// The spent cell is the transaction's first tracked Fiber input and the
    /// transaction has a commitment output: that output is the channel's
    /// commitment now.
    Rotates,
    /// The channel has no commitment cell left: it is settled.
    Settles,
}

/// A channel the transaction opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChannelOpen<'s, 'a> {
    pub(crate) channel_id: Vec<u8>,
    pub(crate) funding: &'s FundingOutput<'a>,
    /// The channel's participants: the shape's (the transaction's cells with
    /// no Fiber role), sorted.
    pub(crate) participants: Vec<Vec<u8>>,
}

/// A channel the transaction closes by spending its funding cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChannelClose {
    pub(crate) channel_id: Vec<u8>,
    pub(crate) funding: FiberOutPoint,
    pub(crate) kind: CloseKind,
}

/// A tracked commitment cell the transaction spends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CommitmentSpend {
    pub(crate) channel_id: Vec<u8>,
    pub(crate) commitment: FiberOutPoint,
    pub(crate) outcome: SpendOutcome,
}

/// The commitment output that becomes a channel's commitment cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackedCommitment<'s, 'a> {
    /// The channel of the transaction's first tracked Fiber input.
    pub(crate) channel_id: Vec<u8>,
    /// The transaction's first commitment-role output.
    pub(crate) output: &'s CommitmentOutput<'a>,
}

/// What one transaction does to the indexer's Fiber channels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FiberTransitions<'s, 'a> {
    /// One per funding output, in output order.
    pub(crate) opens: Vec<ChannelOpen<'s, 'a>>,
    /// One per funding input, in input order.
    pub(crate) closes: Vec<ChannelClose>,
    /// One per tracked commitment input, in input order.
    pub(crate) commitment_spends: Vec<CommitmentSpend>,
    /// The commitment output that becomes tracked; `None` when the
    /// transaction has no tracked Fiber input or no commitment output.
    pub(crate) tracked_commitment: Option<TrackedCommitment<'s, 'a>>,
}

impl FiberTransitions<'_, '_> {
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.opens.is_empty()
            && self.closes.is_empty()
            && self.commitment_spends.is_empty()
            && self.tracked_commitment.is_none()
    }
}

/// Resolve a transaction's shape against the commitment index (the rule
/// table in the module docs): `tracked` answers which channel tracks a
/// commitment out point (`None`: not tracked, an ordinary cell). `Err` only
/// from `tracked`.
pub(crate) fn resolve<'s, 'a>(
    shape: &'s FiberTxShape<'a>,
    mut tracked: impl FnMut(&FiberOutPoint) -> Result<Option<Vec<u8>>>,
) -> Result<FiberTransitions<'s, 'a>> {
    let first_commitment_output = shape.commitment_outputs.first();
    let mut closes = Vec::new();
    let mut commitment_spends = Vec::new();
    // The channel of the first tracked Fiber input (T), once seen.
    let mut first_tracked: Option<Vec<u8>> = None;
    for input in &shape.inputs {
        let (channel_id, is_first) = match input {
            FiberInput::Funding { cell, .. } => {
                let channel_id = cell.out_point.channel_id();
                let is_first = first_tracked.is_none();
                closes.push(ChannelClose {
                    channel_id: channel_id.clone(),
                    funding: cell.out_point,
                    kind: if is_first && first_commitment_output.is_some() {
                        CloseKind::Force
                    } else {
                        CloseKind::Cooperative
                    },
                });
                (channel_id, is_first)
            }
            FiberInput::Commitment { cell, .. } => {
                let Some(channel_id) = tracked(&cell.out_point)? else {
                    continue;
                };
                let is_first = first_tracked.is_none();
                commitment_spends.push(CommitmentSpend {
                    channel_id: channel_id.clone(),
                    commitment: cell.out_point,
                    outcome: if is_first && first_commitment_output.is_some() {
                        SpendOutcome::Rotates
                    } else {
                        SpendOutcome::Settles
                    },
                });
                (channel_id, is_first)
            }
        };
        if is_first {
            first_tracked = Some(channel_id);
        }
    }
    let tracked_commitment = first_tracked
        .zip(first_commitment_output)
        .map(|(channel_id, output)| TrackedCommitment { channel_id, output });
    let opens = shape
        .funding_outputs
        .iter()
        .map(|funding| ChannelOpen {
            channel_id: FiberOutPoint::new(shape.tx_hash, funding.index).channel_id(),
            funding,
            participants: shape.participants.iter().cloned().collect(),
        })
        .collect();
    Ok(FiberTransitions {
        opens,
        closes,
        commitment_spends,
        tracked_commitment,
    })
}

/// The Fiber channel state a writer resolves against and writes: the live
/// writer's store batch (reads see the batch's own writes), or the bulk
/// reducer's in-memory maps.
pub(crate) trait FiberChannelStore {
    fn channel(&mut self, channel_id: &[u8]) -> Result<Option<FiberChannel>>;
    fn put_channel(&mut self, channel_id: &[u8], channel: FiberChannel);
    /// The channel that tracked the commitment cell at `commitment`.
    fn commitment_channel(&mut self, commitment: &FiberOutPoint) -> Result<Option<Vec<u8>>>;
    fn put_commitment_channel(&mut self, commitment: &FiberOutPoint, channel_id: &[u8]);
    /// A channel opened with these participants: the live writer indexes
    /// them by address now; the bulk reducer emits those rows from the
    /// channel row when it materializes.
    fn index_participants(&mut self, channel_id: &[u8], participants: &[Vec<u8>]);
}

/// Make `commitment` (the transaction's first commitment output) the
/// channel's commitment cell, with its delay (`None` for the testnet P2WSH
/// layout, whose delay is in the witness script).
fn name_commitment(
    channel: &mut FiberChannel,
    commitment_tx_hash: &[u8],
    commitment: &CommitmentOutput<'_>,
) {
    channel.commitment_tx_hash = Some(commitment_tx_hash.to_vec());
    channel.commitment_output_index = Some(commitment.index);
    channel.delay_epoch = commitment.lock.delay_epoch();
}

/// Apply one transaction's Fiber shape to `store`: [`resolve`] it against the
/// store's commitment index, then write the transitions. The ONE calculation
/// of channel rows; both sync paths call it.
///
/// It keeps the invariant the API reads: a `ForceClosed` row names exactly
/// one tracked commitment cell, and it is live (a `Settled` row names the one
/// its settlement spent). Every error is the indexer's own state
/// contradicting itself, never a chain shape: a funding input whose channel
/// row is missing or not open (every funding output opened one), a tracked
/// commitment whose channel is missing, not force closed, or names another
/// cell, a commitment out point tracked twice, a duplicate open.
pub(crate) fn apply_fiber_tx(
    store: &mut impl FiberChannelStore,
    block_number: i64,
    timestamp: i64,
    shape: &FiberTxShape<'_>,
) -> Result<()> {
    let tx_hash = shape.tx_hash;
    let at = || format!("block={block_number} tx=0x{}", hex::encode(tx_hash));
    let transitions = resolve(shape, |commitment| store.commitment_channel(commitment))?;

    for close in &transitions.closes {
        let Some(mut channel) = store.channel(&close.channel_id)? else {
            bail!(
                "fiber funding input {} references a channel with no indexed open: {} channel_id=0x{}",
                close.funding,
                at(),
                hex::encode(&close.channel_id)
            );
        };
        ensure!(
            channel.state == FiberChannelState::Open,
            "fiber funding input {} closes a channel that is not open: {} channel_id=0x{} state={:?}",
            close.funding,
            at(),
            hex::encode(&close.channel_id),
            channel.state
        );
        channel.state = match close.kind {
            CloseKind::Cooperative => FiberChannelState::CooperativelyClosed,
            CloseKind::Force => FiberChannelState::ForceClosed,
        };
        channel.close_tx_hash = Some(tx_hash.to_vec());
        channel.close_block = Some(block_number);
        channel.close_timestamp = Some(timestamp);
        store.put_channel(&close.channel_id, channel);
    }

    for spend in &transitions.commitment_spends {
        let Some(mut channel) = store.channel(&spend.channel_id)? else {
            bail!(
                "fiber commitment index maps {} to a channel with no row: {} channel_id=0x{}",
                spend.commitment,
                at(),
                hex::encode(&spend.channel_id)
            );
        };
        let named = channel
            .commitment_tx_hash
            .as_deref()
            .zip(channel.commitment_output_index);
        ensure!(
            channel.state == FiberChannelState::ForceClosed
                && named == Some((spend.commitment.tx_hash.as_slice(), spend.commitment.index)),
            "fiber tracked commitment {} is not the commitment its channel names: {} channel_id=0x{} state={:?} named={}",
            spend.commitment,
            at(),
            hex::encode(&spend.channel_id),
            channel.state,
            named.map_or_else(
                || "none".to_string(),
                |(hash, index)| format!("0x{}:{index}", hex::encode(hash))
            )
        );
        if spend.outcome == SpendOutcome::Settles {
            channel.state = FiberChannelState::Settled;
            channel.settlement_tx_hash = Some(tx_hash.to_vec());
            channel.settlement_block = Some(block_number);
            channel.settlement_timestamp = Some(timestamp);
            store.put_channel(&spend.channel_id, channel);
        }
    }

    if let Some(TrackedCommitment { channel_id, output }) = &transitions.tracked_commitment {
        let commitment = FiberOutPoint::new(tx_hash, output.index);
        if let Some(existing) = store.commitment_channel(&commitment)? {
            bail!(
                "fiber commitment {commitment} is already tracked: {} existing_channel_id=0x{} channel_id=0x{}",
                at(),
                hex::encode(existing),
                hex::encode(channel_id)
            );
        }
        let Some(mut channel) = store.channel(channel_id)? else {
            bail!(
                "fiber commitment {commitment} belongs to a channel with no row: {} channel_id=0x{}",
                at(),
                hex::encode(channel_id)
            );
        };
        ensure!(
            channel.state == FiberChannelState::ForceClosed,
            "fiber commitment {commitment} belongs to a channel that is not force closed: {} channel_id=0x{} state={:?}",
            at(),
            hex::encode(channel_id),
            channel.state
        );
        store.put_commitment_channel(&commitment, channel_id);
        name_commitment(&mut channel, &tx_hash, output);
        store.put_channel(channel_id, channel);
    }

    for open in &transitions.opens {
        if let Some(existing) = store.channel(&open.channel_id)? {
            bail!(
                "duplicate fiber channel_open: {} channel_id=0x{} existing_open_block={} existing_state={:?}",
                at(),
                hex::encode(&open.channel_id),
                existing.open_block,
                existing.state
            );
        }
        let (udt_type_hash, udt_amount) = match &open.funding.udt {
            Some(udt) => (Some(udt.type_script_hash.clone()), Some(udt.amount)),
            None => (None, None),
        };
        store.put_channel(
            &open.channel_id,
            FiberChannel {
                funding_tx_hash: tx_hash.to_vec(),
                funding_output_index: open.funding.index,
                state: FiberChannelState::Open,
                capacity: open.funding.capacity,
                udt_type_hash,
                udt_amount,
                open_block: block_number,
                open_timestamp: timestamp,
                close_tx_hash: None,
                close_block: None,
                close_timestamp: None,
                commitment_tx_hash: None,
                commitment_output_index: None,
                delay_epoch: None,
                settlement_tx_hash: None,
                settlement_block: None,
                settlement_timestamp: None,
                participants: open.participants.clone(),
                funding_lock_args: open.funding.args.pubkey_hash.to_vec(),
            },
        );
        store.index_participants(&open.channel_id, &open.participants);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::fiber::parse_commitment_lock_args;
    use anyhow::bail;
    use std::collections::BTreeMap;

    // ── Table builders ─────────────────────────────────────────────────

    /// Lock script hashes used by the table: ordinary parties' locks.
    const ALICE: [u8; 32] = [0xA1; 32];
    const BOB: [u8; 32] = [0xB0; 32];
    const PUBKEY: [u8; 20] = [0x44; 20];

    /// 57-byte commitment args; `seed` varies the settlement hash so two
    /// cells can carry equal or different args.
    fn commitment_args(seed: u8) -> Vec<u8> {
        let mut args = vec![0x55; 20];
        args.extend_from_slice(&0xa000_0100_0000_0001u64.to_le_bytes());
        args.extend_from_slice(&1u64.to_be_bytes());
        args.extend_from_slice(&[seed; 20]);
        args.push(0x00);
        args
    }

    fn op(tx: u8, index: u32) -> FiberOutPoint {
        FiberOutPoint::new([tx; 32], index)
    }

    /// One row's transaction, built from owned bytes so the shape can borrow.
    struct Row {
        tx: u8,
        /// `(kind, out point, commitment args seed)`; kind `F` funding, `C`
        /// commitment.
        inputs: Vec<(char, FiberOutPoint, u8)>,
        /// Output kinds in output order: `F` funding, `C(seed)` commitment,
        /// `A` Alice's change.
        outputs: Vec<(char, u8)>,
        /// Ordinary input locks.
        ordinary_inputs: Vec<[u8; 32]>,
        args: BTreeMap<u8, Vec<u8>>,
    }

    impl Row {
        fn new(tx: u8) -> Self {
            Self {
                tx,
                inputs: Vec::new(),
                outputs: Vec::new(),
                ordinary_inputs: Vec::new(),
                args: BTreeMap::new(),
            }
        }
        fn funding_in(mut self, out_point: FiberOutPoint) -> Self {
            self.inputs.push(('F', out_point, 0));
            self
        }
        fn commitment_in(mut self, out_point: FiberOutPoint, seed: u8) -> Self {
            self.args.insert(seed, commitment_args(seed));
            self.inputs.push(('C', out_point, seed));
            self
        }
        fn ordinary_in(mut self, lock: [u8; 32]) -> Self {
            self.ordinary_inputs.push(lock);
            self
        }
        fn funding_out(mut self) -> Self {
            self.outputs.push(('F', 0));
            self
        }
        fn commitment_out(mut self, seed: u8) -> Self {
            self.args.insert(seed, commitment_args(seed));
            self.outputs.push(('C', seed));
            self
        }
        fn change_out(mut self) -> Self {
            self.outputs.push(('A', 0));
            self
        }

        fn shape(&self) -> FiberTxShape<'_> {
            let mut shape = FiberTxShape::new([self.tx; 32]);
            for (kind, out_point, seed) in &self.inputs {
                let (lock_args, role): (&[u8], FiberCellRole<'_>) = match kind {
                    'F' => (
                        &PUBKEY,
                        FiberCellRole::Funding(FundingLockArgs {
                            pubkey_hash: &PUBKEY,
                        }),
                    ),
                    _ => {
                        let args = &self.args[seed];
                        (
                            args,
                            FiberCellRole::Commitment(CommitmentLock::Args(
                                parse_commitment_lock_args(args).unwrap(),
                            )),
                        )
                    }
                };
                assert!(shape.record_input_role(
                    role,
                    FiberInputCell {
                        out_point: *out_point,
                        lock_args,
                        capacity: 100,
                    },
                ));
            }
            for lock in &self.ordinary_inputs {
                shape.participants.insert(lock.to_vec());
            }
            for (index, (kind, seed)) in self.outputs.iter().enumerate() {
                let index = index as u32;
                match kind {
                    'F' => shape.funding_outputs.push(FundingOutput {
                        index,
                        capacity: 100,
                        args: FundingLockArgs {
                            pubkey_hash: &PUBKEY,
                        },
                        udt: None,
                    }),
                    'C' => {
                        let args = &self.args[seed];
                        shape.commitment_outputs.push(CommitmentOutput {
                            index,
                            lock_args: args,
                            lock: CommitmentLock::Args(parse_commitment_lock_args(args).unwrap()),
                        });
                    }
                    _ => {
                        shape.participants.insert(ALICE.to_vec());
                    }
                }
            }
            shape
        }
    }

    /// Transitions as text, one line each, so a table row reads as the rule.
    fn describe(transitions: &FiberTransitions<'_, '_>) -> Vec<String> {
        let short = |id: &[u8]| hex::encode(&id[..2]);
        let mut lines = Vec::new();
        for open in &transitions.opens {
            lines.push(format!(
                "open {} out={} parties={}",
                short(&open.channel_id),
                open.funding.index,
                open.participants
                    .iter()
                    .map(|p| hex::encode(&p[..1]))
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        for close in &transitions.closes {
            lines.push(format!(
                "close {} {:?}",
                short(&close.channel_id),
                close.kind
            ));
        }
        for spend in &transitions.commitment_spends {
            lines.push(format!(
                "spend {} by {} {}",
                hex::encode(&spend.commitment.tx_hash[..1]),
                short(&spend.channel_id),
                match spend.outcome {
                    SpendOutcome::Rotates => "rotates",
                    SpendOutcome::Settles => "settles",
                }
            ));
        }
        if let Some(tracked) = &transitions.tracked_commitment {
            lines.push(format!(
                "track out={} by {}",
                tracked.output.index,
                short(&tracked.channel_id)
            ));
        }
        lines
    }

    fn id(out_point: FiberOutPoint) -> String {
        hex::encode(&out_point.channel_id()[..2])
    }

    struct Case {
        name: &'static str,
        row: Row,
        /// Commitment out points the index tracks, and their channel.
        tracked: Vec<(FiberOutPoint, FiberOutPoint)>,
        expected: Vec<String>,
    }

    fn run(case: &Case) -> Result<Vec<String>> {
        let shape = case.row.shape();
        let index: BTreeMap<FiberOutPoint, Vec<u8>> = case
            .tracked
            .iter()
            .map(|(commitment, funding)| (*commitment, funding.channel_id()))
            .collect();
        let transitions = resolve(&shape, |out_point| Ok(index.get(out_point).cloned()))?;
        Ok(describe(&transitions))
    }

    /// The D1 rule table, one row per scenario plan step C2 lists.
    #[test]
    fn resolve_follows_the_d1_rule_table() {
        let funding_a = op(0x0a, 0); // channel A's funding cell
        let funding_b = op(0x0b, 1); // channel B's funding cell
        let cases = vec![
            Case {
                name: "single open",
                row: Row::new(0x10).ordinary_in(ALICE).funding_out().change_out(),
                tracked: vec![],
                expected: vec![format!("open {} out=0 parties=a1", id(op(0x10, 0)))],
            },
            Case {
                name: "single cooperative close",
                row: Row::new(0x11).funding_in(funding_a).change_out(),
                tracked: vec![],
                expected: vec![format!("close {} Cooperative", id(funding_a))],
            },
            Case {
                name: "force close",
                row: Row::new(0x12).funding_in(funding_a).commitment_out(1),
                tracked: vec![],
                expected: vec![
                    format!("close {} Force", id(funding_a)),
                    format!("track out=0 by {}", id(funding_a)),
                ],
            },
            Case {
                name: "rotation (tracked commitment in, commitment out)",
                row: Row::new(0x13)
                    .commitment_in(op(0xc1, 0), 1)
                    .ordinary_in(BOB)
                    .commitment_out(2)
                    .change_out(),
                tracked: vec![(op(0xc1, 0), funding_a)],
                expected: vec![
                    format!("spend c1 by {} rotates", id(funding_a)),
                    format!("track out=0 by {}", id(funding_a)),
                ],
            },
            Case {
                name: "settlement",
                row: Row::new(0x14).commitment_in(op(0xc1, 0), 1).change_out(),
                tracked: vec![(op(0xc1, 0), funding_a)],
                expected: vec![format!("spend c1 by {} settles", id(funding_a))],
            },
            Case {
                name: "splice: close the old channel, open the new one",
                row: Row::new(0x15)
                    .funding_in(funding_a)
                    .ordinary_in(ALICE)
                    .funding_out()
                    .change_out(),
                tracked: vec![],
                expected: vec![
                    format!("open {} out=0 parties=a1", id(op(0x15, 0))),
                    format!("close {} Cooperative", id(funding_a)),
                ],
            },
            Case {
                name: "two funding outputs open two channels",
                row: Row::new(0x16)
                    .ordinary_in(ALICE)
                    .funding_out()
                    .funding_out()
                    .change_out(),
                tracked: vec![],
                expected: vec![
                    format!("open {} out=0 parties=a1", id(op(0x16, 0))),
                    format!("open {} out=1 parties=a1", id(op(0x16, 1))),
                ],
            },
            Case {
                name: "two funding inputs close two channels",
                row: Row::new(0x17)
                    .funding_in(funding_a)
                    .funding_in(funding_b)
                    .change_out(),
                tracked: vec![],
                expected: vec![
                    format!("close {} Cooperative", id(funding_a)),
                    format!("close {} Cooperative", id(funding_b)),
                ],
            },
            Case {
                name: "two funding inputs into one commitment output: the first is force closed \
                       and owns it, the second closes cooperatively",
                row: Row::new(0x18)
                    .funding_in(funding_a)
                    .funding_in(funding_b)
                    .commitment_out(1),
                tracked: vec![],
                expected: vec![
                    format!("close {} Force", id(funding_a)),
                    format!("close {} Cooperative", id(funding_b)),
                    format!("track out=0 by {}", id(funding_a)),
                ],
            },
            Case {
                name: "one funding input into two commitment outputs: only the first is tracked",
                row: Row::new(0x23)
                    .funding_in(funding_a)
                    .commitment_out(1)
                    .commitment_out(2),
                tracked: vec![],
                expected: vec![
                    format!("close {} Force", id(funding_a)),
                    format!("track out=0 by {}", id(funding_a)),
                ],
            },
            Case {
                name: "a commitment out of nowhere is an ordinary cell",
                row: Row::new(0x19).ordinary_in(ALICE).commitment_out(1),
                tracked: vec![],
                expected: vec![],
            },
            Case {
                name: "an open beside a commitment output: a commitment cell is never a party",
                row: Row::new(0x22)
                    .ordinary_in(ALICE)
                    .funding_out()
                    .commitment_out(1),
                tracked: vec![],
                expected: vec![format!("open {} out=0 parties=a1", id(op(0x22, 0)))],
            },
            Case {
                name: "spending an untracked commitment is an ordinary spend",
                row: Row::new(0x1a).commitment_in(op(0x19, 0), 1).change_out(),
                tracked: vec![],
                expected: vec![],
            },
            Case {
                name: "untracked commitment spent into a commitment: both ordinary",
                row: Row::new(0x1b)
                    .commitment_in(op(0x19, 0), 1)
                    .commitment_out(2),
                tracked: vec![],
                expected: vec![],
            },
            Case {
                name: "untracked commitment in + funding out: an open with no party",
                row: Row::new(0x1c).commitment_in(op(0x19, 0), 1).funding_out(),
                tracked: vec![],
                expected: vec![format!("open {} out=0 parties=", id(op(0x1c, 0)))],
            },
            Case {
                name: "tracked commitment in + funding out: a settlement and an open",
                row: Row::new(0x1d).commitment_in(op(0xc1, 0), 1).funding_out(),
                tracked: vec![(op(0xc1, 0), funding_a)],
                expected: vec![
                    format!("open {} out=0 parties=", id(op(0x1d, 0))),
                    format!("spend c1 by {} settles", id(funding_a)),
                ],
            },
            Case {
                name: "e1: two channels force close into equal commitment args",
                row: Row::new(0x1e).funding_in(funding_b).commitment_out(1),
                tracked: vec![(op(0x12, 0), funding_a)],
                expected: vec![
                    format!("close {} Force", id(funding_b)),
                    format!("track out=0 by {}", id(funding_b)),
                ],
            },
            Case {
                name: "e3: a cell carrying a tracked cell's args is not tracked: ordinary",
                row: Row::new(0x1f).commitment_in(op(0xc9, 0), 1).change_out(),
                tracked: vec![(op(0xc1, 0), funding_a)],
                expected: vec![],
            },
            Case {
                name: "two tracked commitments of two channels into one output: \
                       the first rotates and owns it, the second settles",
                row: Row::new(0x24)
                    .commitment_in(op(0xc1, 0), 1)
                    .commitment_in(op(0xc2, 0), 2)
                    .commitment_out(3),
                tracked: vec![(op(0xc1, 0), funding_a), (op(0xc2, 0), funding_b)],
                expected: vec![
                    format!("spend c1 by {} rotates", id(funding_a)),
                    format!("spend c2 by {} settles", id(funding_b)),
                    format!("track out=0 by {}", id(funding_a)),
                ],
            },
            Case {
                name: "tracked commitment of A first, funding of B second: A rotates, B closes \
                       cooperatively",
                row: Row::new(0x20)
                    .commitment_in(op(0xc1, 0), 1)
                    .funding_in(funding_b)
                    .commitment_out(2),
                tracked: vec![(op(0xc1, 0), funding_a)],
                expected: vec![
                    format!("close {} Cooperative", id(funding_b)),
                    format!("spend c1 by {} rotates", id(funding_a)),
                    format!("track out=0 by {}", id(funding_a)),
                ],
            },
            Case {
                name: "untracked commitment first, funding second: the funding is the first \
                       tracked input and owns the first commitment output only",
                row: Row::new(0x21)
                    .commitment_in(op(0x19, 0), 1)
                    .funding_in(funding_b)
                    .commitment_out(2)
                    .commitment_out(3),
                tracked: vec![],
                expected: vec![
                    format!("close {} Force", id(funding_b)),
                    format!("track out=0 by {}", id(funding_b)),
                ],
            },
        ];
        let mut failures = Vec::new();
        for case in &cases {
            match run(case) {
                Ok(lines) if lines == case.expected => {}
                Ok(lines) => failures.push(format!(
                    "{}:\n    expected {:?}\n    got      {:?}",
                    case.name, case.expected, lines
                )),
                Err(error) => failures.push(format!(
                    "{}:\n    expected {:?}\n    got Err  {error}",
                    case.name, case.expected
                )),
            }
        }
        assert!(
            failures.is_empty(),
            "{} of {} rows differ:\n{}",
            failures.len(),
            cases.len(),
            failures.join("\n")
        );
    }

    /// The shape of a transaction with no Fiber cell has none, and resolves
    /// to nothing.
    #[test]
    fn a_transaction_without_fiber_cells_resolves_to_nothing() {
        let row = Row::new(0x30).ordinary_in(ALICE).change_out();
        let shape = row.shape();
        assert!(!shape.has_fiber_cells());
        let transitions = resolve(&shape, |_| panic!("no lookup for a non-Fiber tx")).unwrap();
        assert!(transitions.is_empty());
    }

    /// A lookup failure (the store) is the caller's error, never a skipped
    /// cell.
    #[test]
    fn a_failing_lookup_fails_the_resolve() {
        let row = Row::new(0x31).commitment_in(op(0xc1, 0), 1).change_out();
        let shape = row.shape();
        let error = resolve(&shape, |_| bail!("store read failed")).unwrap_err();
        assert!(error.to_string().contains("store read failed"), "{error}");
    }

    /// The applier's channel store, in memory.
    #[derive(Default)]
    struct MemoryChannels {
        channels: BTreeMap<Vec<u8>, FiberChannel>,
        index: BTreeMap<Vec<u8>, Vec<u8>>,
    }

    impl FiberChannelStore for MemoryChannels {
        fn channel(&mut self, channel_id: &[u8]) -> Result<Option<FiberChannel>> {
            Ok(self.channels.get(channel_id).cloned())
        }
        fn put_channel(&mut self, channel_id: &[u8], channel: FiberChannel) {
            self.channels.insert(channel_id.to_vec(), channel);
        }
        fn commitment_channel(&mut self, commitment: &FiberOutPoint) -> Result<Option<Vec<u8>>> {
            Ok(self.index.get(&commitment.key()).cloned())
        }
        fn put_commitment_channel(&mut self, commitment: &FiberOutPoint, channel_id: &[u8]) {
            self.index.insert(commitment.key(), channel_id.to_vec());
        }
        fn index_participants(&mut self, _channel_id: &[u8], _participants: &[Vec<u8>]) {}
    }

    /// Plan rvom R1: a channel has one commitment cell, the one its row names.
    /// A tracked commitment input that is not that cell can only come from
    /// the indexer's own state contradicting itself: the applier fails with
    /// the cell, the channel and what the row names.
    #[test]
    fn a_tracked_commitment_that_is_not_the_channels_named_cell_is_an_error() {
        let mut store = MemoryChannels::default();
        // Channel 0x40..:0 opened, then force closed into 0x41..:0.
        apply_fiber_tx(
            &mut store,
            1,
            1,
            &Row::new(0x40).ordinary_in(ALICE).funding_out().shape(),
        )
        .unwrap();
        apply_fiber_tx(
            &mut store,
            2,
            2,
            &Row::new(0x41)
                .funding_in(op(0x40, 0))
                .commitment_out(1)
                .shape(),
        )
        .unwrap();
        let channel_id = op(0x40, 0).channel_id();
        let row = store.channels[&channel_id].clone();
        assert_eq!(row.state, FiberChannelState::ForceClosed);
        assert_eq!(row.commitment_tx_hash, Some(vec![0x41; 32]));
        // A contradiction: another out point indexed to the same channel.
        store.index.insert(op(0x42, 0).key(), channel_id.clone());
        let error = apply_fiber_tx(
            &mut store,
            3,
            3,
            &Row::new(0x43)
                .commitment_in(op(0x42, 0), 1)
                .change_out()
                .shape(),
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("is not the commitment its channel names")
                && error.contains("block=3")
                && error.contains(&format!("named=0x{}:0", hex::encode([0x41; 32]))),
            "{error}"
        );
    }

    /// Plan rvom R1: every force-closed row names exactly one tracked, live
    /// commitment cell, through a force close into two commitment outputs, a
    /// rotation and a settlement; the second output is never tracked.
    #[test]
    fn a_force_closed_channel_names_exactly_one_tracked_commitment() {
        let mut store = MemoryChannels::default();
        let channel_id = op(0x50, 0).channel_id();
        apply_fiber_tx(
            &mut store,
            1,
            1,
            &Row::new(0x50).ordinary_in(ALICE).funding_out().shape(),
        )
        .unwrap();
        apply_fiber_tx(
            &mut store,
            2,
            2,
            &Row::new(0x51)
                .funding_in(op(0x50, 0))
                .commitment_out(1)
                .commitment_out(2)
                .shape(),
        )
        .unwrap();
        assert_eq!(store.index.len(), 1);
        assert_eq!(store.index[&op(0x51, 0).key()], channel_id);
        // The ordinary second output is spent: nothing changes.
        apply_fiber_tx(
            &mut store,
            3,
            3,
            &Row::new(0x52)
                .commitment_in(op(0x51, 1), 2)
                .change_out()
                .shape(),
        )
        .unwrap();
        let row = store.channels[&channel_id].clone();
        assert_eq!(row.state, FiberChannelState::ForceClosed);
        assert_eq!(
            (
                row.commitment_tx_hash.as_deref(),
                row.commitment_output_index
            ),
            (Some([0x51; 32].as_slice()), Some(0))
        );
        // Rotation, then settlement.
        apply_fiber_tx(
            &mut store,
            4,
            4,
            &Row::new(0x53)
                .commitment_in(op(0x51, 0), 1)
                .commitment_out(3)
                .shape(),
        )
        .unwrap();
        let row = store.channels[&channel_id].clone();
        assert_eq!(row.state, FiberChannelState::ForceClosed);
        assert_eq!(row.commitment_tx_hash, Some(vec![0x53; 32]));
        apply_fiber_tx(
            &mut store,
            5,
            5,
            &Row::new(0x54)
                .commitment_in(op(0x53, 0), 3)
                .change_out()
                .shape(),
        )
        .unwrap();
        let row = store.channels[&channel_id].clone();
        assert_eq!(row.state, FiberChannelState::Settled);
        assert_eq!(row.settlement_tx_hash, Some(vec![0x54; 32]));
        assert_eq!(row.commitment_tx_hash, Some(vec![0x53; 32]));
        // Spent cells keep their index rows.
        assert_eq!(store.index.len(), 2);
    }
}
