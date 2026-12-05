use std::collections::BTreeMap;

use anyhow::{anyhow, Result};
use ckbadger_store::keys;
use ckbadger_store::types::FiberChannel;
use ckbadger_store::{CF_ADDR_FIBER_CHANNELS, CF_FIBER_CHANNELS, CF_FIBER_CHANNEL_BY_COMMITMENT};

use super::{BulkReducer, ReducerContext};
use crate::db::writer::fiber_tx::{
    apply_fiber_tx, CommitmentOutput, FiberChannelStore, FiberInputCell, FiberOutPoint,
    FiberTxShape,
};
use crate::parser::fiber::{fiber_cell_role, FiberCellRole};
use crate::parser::registry::Network;
use crate::sync::bulk_build::facts::{CellFacts, OutPointKey, ResolvedInputFacts, ResolvedTxFacts};
use crate::sync::bulk_build::materialize::{MaterializedRow, Materializer};

/// The bulk reducer of Fiber channels: the same shape and the same channel
/// state machine as the live writer (`db::writer::fiber_tx`), against two
/// in-memory maps that become the Class B snapshot rows at finalize.
#[derive(Debug)]
pub(crate) struct FiberOwner {
    /// The network whose Fiber deployments decide each cell's role (no
    /// default: a silent network would be a fallback).
    network: Network,
    channels: BTreeMap<Vec<u8>, FiberChannel>,
    /// Commitment out point (36 bytes) → channel id: every commitment cell
    /// a channel ever tracked (a spend does not remove it).
    channel_by_commitment: BTreeMap<Vec<u8>, Vec<u8>>,
}

impl FiberOwner {
    pub(crate) fn new(network: Network) -> Self {
        Self {
            network,
            channels: BTreeMap::new(),
            channel_by_commitment: BTreeMap::new(),
        }
    }

    pub(crate) fn emit_snapshot_rows<F>(&self, mut emit: F) -> Result<()>
    where
        F: FnMut(MaterializedRow) -> Result<()>,
    {
        for (channel_id, channel) in &self.channels {
            emit(MaterializedRow::new(
                CF_FIBER_CHANNELS,
                channel_id.clone(),
                bincode::serialize(channel)?,
            ))?;
        }

        for (commitment_out_point, channel_id) in &self.channel_by_commitment {
            emit(MaterializedRow::new(
                CF_FIBER_CHANNEL_BY_COMMITMENT,
                commitment_out_point.clone(),
                channel_id.clone(),
            ))?;
        }

        for (channel_id, channel) in &self.channels {
            for participant in &channel.participants {
                emit(MaterializedRow::new(
                    CF_ADDR_FIBER_CHANNELS,
                    keys::encode_addr_fiber_channel_key(participant, channel_id),
                    Vec::new(),
                ))?;
            }
        }

        Ok(())
    }

    #[cfg(test)]
    fn build_snapshot_rows(&self) -> Result<Vec<MaterializedRow>> {
        let mut rows = Vec::new();
        self.emit_snapshot_rows(|row| {
            rows.push(row);
            Ok(())
        })?;
        Ok(rows)
    }

    #[cfg(test)]
    pub(crate) fn build_final_rows(&self) -> Result<super::super::materialize::OwnerFinalRows> {
        Ok(super::super::materialize::OwnerFinalRows {
            sealed_rows: Vec::new(),
            snapshot_rows: self.build_snapshot_rows()?,
        })
    }
}

impl BulkReducer for FiberOwner {
    fn apply_tx(&mut self, tx: &ResolvedTxFacts<'_>, ctx: &ReducerContext<'_>) -> Result<()> {
        let mut shape = FiberTxShape::new(tx.tx_hash);
        for input in &tx.resolved_inputs {
            shape.record_input(self.network, tx, input, ctx)?;
        }
        for cell in tx.cells.iter() {
            shape.record_output(self.network, tx, cell, ctx)?;
        }
        if !shape.has_fiber_cells() {
            return Ok(());
        }
        apply_fiber_tx(self, tx.block_number, tx.timestamp_ms, &shape)
    }

    fn materialize_final(&self, materializer: &mut Materializer<'_>) -> Result<()> {
        materializer.materialize_final_snapshot_bounded(|sink| {
            self.emit_snapshot_rows(|row| sink.push(row))
        })
    }
}

impl FiberOwner {
    /// The bytes the reducer retains: both maps, the commitment index
    /// included (BULK_SYNC rule 9).
    pub(crate) fn estimated_bytes(&self) -> u64 {
        crate::sync::bulk_build::accounting::btree_map_serialized_bytes(&self.channels)
            + crate::sync::bulk_build::accounting::btree_map_serialized_bytes(
                &self.channel_by_commitment,
            )
    }
}

/// The reducer's maps as the shared applier's channel store.
impl FiberChannelStore for FiberOwner {
    fn channel(&mut self, channel_id: &[u8]) -> Result<Option<FiberChannel>> {
        Ok(self.channels.get(channel_id).cloned())
    }

    fn put_channel(&mut self, channel_id: &[u8], channel: FiberChannel) {
        self.channels.insert(channel_id.to_vec(), channel);
    }

    fn commitment_channel(&mut self, commitment: &FiberOutPoint) -> Result<Option<Vec<u8>>> {
        Ok(self
            .channel_by_commitment
            .get(commitment.key().as_slice())
            .cloned())
    }

    fn put_commitment_channel(&mut self, commitment: &FiberOutPoint, channel_id: &[u8]) {
        self.channel_by_commitment
            .insert(commitment.key(), channel_id.to_vec());
    }

    /// The address rows are emitted from each channel's participants when the
    /// snapshot materializes.
    fn index_participants(&mut self, _channel_id: &[u8], _participants: &[Vec<u8>]) {}
}

/// The bulk builders of a transaction's shape, from the reducer's resolved
/// facts (the live builder is `FiberTxShape::from_tx_view`).
impl<'a> FiberTxShape<'a> {
    /// Record one input. Whether it is a channel cell is decided by the
    /// parser's role function alone; a cell it calls ordinary has its lock
    /// as an ordinary participant. A cell whose lock pair runs no Fiber lock
    /// on the network costs the role function's one registry lookup and the
    /// insert.
    fn record_input(
        &mut self,
        network: Network,
        tx: &ResolvedTxFacts<'_>,
        input: &ResolvedInputFacts,
        ctx: &ReducerContext<'a>,
    ) -> Result<()> {
        let lock_code_hash = ctx.resolve_identity(input.lock_code_hash_id);
        let lock_args = ctx.resolve_identity(input.lock_args_id);
        match cell_role(
            network,
            tx,
            ("input", &input.outpoint),
            lock_code_hash,
            input.lock_hash_type,
            lock_args,
            input.type_code_hash_id.is_some(),
            input.data_size,
        )? {
            FiberCellRole::Ordinary => {
                self.participants
                    .insert(ctx.resolve_identity(input.lock_script_hash_id).to_vec());
            }
            role => {
                self.record_input_role(
                    role,
                    FiberInputCell {
                        out_point: FiberOutPoint::new(input.outpoint.tx_hash, input.outpoint.index),
                        lock_args,
                        capacity: input.capacity,
                    },
                );
            }
        }
        Ok(())
    }

    /// Record one output; classified exactly as [`Self::record_input`].
    fn record_output(
        &mut self,
        network: Network,
        tx: &ResolvedTxFacts<'_>,
        cell: &CellFacts,
        ctx: &ReducerContext<'a>,
    ) -> Result<()> {
        let lock_code_hash = ctx.resolve_identity(cell.lock_code_hash_id);
        let lock_args = ctx.resolve_identity(cell.lock_args_id);
        let located = ("output", &cell.outpoint);
        match cell_role(
            network,
            tx,
            located,
            lock_code_hash,
            cell.lock_hash_type,
            lock_args,
            cell.type_code_hash_id.is_some(),
            cell.data_size,
        )? {
            FiberCellRole::Ordinary => {
                self.participants
                    .insert(ctx.resolve_identity(cell.lock_script_hash_id).to_vec());
            }
            FiberCellRole::Funding(args) => self
                .record_funding_output(
                    cell.outpoint.index,
                    cell.capacity,
                    args,
                    cell.type_code_hash_id.is_some(),
                    cell.type_script_hash_id.map(|id| ctx.resolve_identity(id)),
                    &cell.data,
                )
                .map_err(|error| in_bulk(error, tx, located))?,
            FiberCellRole::Commitment(lock) => self.commitment_outputs.push(CommitmentOutput {
                index: cell.outpoint.index,
                lock_args,
                lock,
            }),
        }
        Ok(())
    }
}

/// An error about one cell of `tx` (`(side, out point)`), with the cell named.
fn in_bulk(
    error: anyhow::Error,
    tx: &ResolvedTxFacts<'_>,
    (side, outpoint): (&str, &OutPointKey),
) -> anyhow::Error {
    anyhow!(
        "{error} in bulk reducer: block={} tx=0x{} tx_index={} {side} outpoint=0x{}:{}",
        tx.block_number,
        hex::encode(tx.tx_hash),
        tx.tx_index,
        hex::encode(outpoint.tx_hash),
        outpoint.index
    )
}

/// The parser's role function for one cell of `tx`, with the cell named in
/// its error (the role function fails only on the reducer's own facts
/// contradicting themselves: a negative stored data size on a funding-lock
/// cell).
#[allow(clippy::too_many_arguments)]
#[inline]
fn cell_role<'a>(
    network: Network,
    tx: &ResolvedTxFacts<'_>,
    located: (&str, &OutPointKey),
    lock_code_hash: &[u8],
    lock_hash_type: i16,
    lock_args: &'a [u8],
    typed: bool,
    data_size: i32,
) -> Result<FiberCellRole<'a>> {
    fiber_cell_role(
        network,
        lock_code_hash,
        lock_hash_type,
        lock_args,
        typed,
        data_size,
    )
    .map_err(|error| in_bulk(error, tx, located))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::bulk_build::facts::{CellSemanticTag, OutPointKey};
    use crate::sync::bulk_build::interner::IdentityInterner;
    use crate::sync::types::InternId;
    use ckbadger_store::types::FiberChannelState;

    // ═══════════════════════════════════════════════════════════════════
    // Real captured chain vectors (fetched from local mainnet/testnet CKB
    // nodes on 2026-08-03; hermetic constants, no network in tests).
    // ═══════════════════════════════════════════════════════════════════

    const SECP_CODE_HASH: &str =
        "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";
    const USDI_CODE_HASH: &str =
        "0xcc9dc33ef234e14bc788c43a4848556a5fb16401a04662fc55db9bb201987037";
    const USDI_ARGS: &str = "0x71fd1985b2971a9903e4d8ed0d59e6710166985217ca0681437883837b86162f";
    const USDI_TYPE_SCRIPT_HASH: &str =
        "0x07ac97b5ff3df4b49f59a59f4d80d33d22c1263a57467c512c93b9c29b7a0de3";
    const USDI_OPEN_TX_HASH: &str =
        "0x4d49307f8d0572947e53bfbf35b06ce9c56a4affa43eef1a3ded311b67e28e4c";

    fn hex32(s: &str) -> [u8; 32] {
        let bytes = crate::rpc::parse_hex_to_bytes(s);
        bytes.as_slice().try_into().expect("32-byte hex")
    }

    fn hexv(s: &str) -> Vec<u8> {
        crate::rpc::parse_hex_to_bytes(s)
    }

    struct VectorBuilder {
        interner: IdentityInterner,
    }

    impl VectorBuilder {
        fn new() -> Self {
            Self {
                interner: IdentityInterner::default(),
            }
        }

        fn id(&self, bytes: Vec<u8>) -> InternId {
            self.interner.intern_bytes(bytes)
        }

        /// Build a CellFacts from a real captured cell. Script hashes are
        /// computed exactly as the parser does.
        #[allow(clippy::too_many_arguments)]
        fn cell(
            &self,
            outpoint_tx: [u8; 32],
            outpoint_index: u32,
            capacity: i64,
            lock_code_hash: &str,
            lock_args: &str,
            type_script: Option<(&str, &str)>,
            data: &[u8],
        ) -> CellFacts {
            let lock_code_hash = hexv(lock_code_hash);
            let lock_args = hexv(lock_args);
            let lock_script_hash = crate::parser::script::ScriptParser::compute_script_hash_raw(
                &lock_code_hash,
                1,
                &lock_args,
            );
            let (type_script_hash_id, type_code_hash_id, type_hash_type, type_args_id) =
                match type_script {
                    Some((code_hash, args)) => {
                        let code_hash = hexv(code_hash);
                        let args = hexv(args);
                        let hash = crate::parser::script::ScriptParser::compute_script_hash_raw(
                            &code_hash, 1, &args,
                        );
                        (
                            Some(self.id(hash)),
                            Some(self.id(code_hash)),
                            Some(1),
                            Some(self.id(args)),
                        )
                    }
                    None => (None, None, None, None),
                };
            CellFacts {
                outpoint: OutPointKey::new(outpoint_tx, outpoint_index),
                created_at_block: 0,
                created_by_block_dao_ar: 1,
                capacity,
                lock_script_hash_id: self.id(lock_script_hash),
                lock_code_hash_id: self.id(lock_code_hash),
                lock_hash_type: 1,
                lock_args_id: self.id(lock_args),
                type_script_hash_id,
                type_code_hash_id,
                type_hash_type,
                type_args_id,
                occupied_capacity: 61_00000000,
                data_size: data.len() as i32,
                data: data.to_vec(),
                data_hash: None,
                udt_amount: None,
                semantic_tag: CellSemanticTag::Plain,
                dao_state: None,
                protocol_facts: None,
            }
        }

        /// Build a ResolvedInputFacts from a real captured cell.
        fn input(
            &self,
            outpoint_tx: [u8; 32],
            outpoint_index: u32,
            capacity: i64,
            lock_code_hash: &str,
            lock_args: &str,
        ) -> ResolvedInputFacts {
            let lock_code_hash = hexv(lock_code_hash);
            let lock_args = hexv(lock_args);
            let lock_script_hash = crate::parser::script::ScriptParser::compute_script_hash_raw(
                &lock_code_hash,
                1,
                &lock_args,
            );
            ResolvedInputFacts {
                outpoint: OutPointKey::new(outpoint_tx, outpoint_index),
                created_at_block: 0,
                created_by_block_dao_ar: 1,
                capacity,
                occupied_capacity: 61_00000000,
                udt_amount: None,
                lock_script_hash_id: self.id(lock_script_hash),
                lock_code_hash_id: self.id(lock_code_hash),
                lock_hash_type: 1,
                lock_args_id: self.id(lock_args),
                type_script_hash_id: None,
                type_code_hash_id: None,
                type_hash_type: None,
                type_args_id: None,
                data_size: 0,
                data_hash: None,
                semantic_tag: CellSemanticTag::Plain,
                dao_state: None,
                dao_compensation_ars: None,
                protocol_facts: None,
            }
        }
    }

    fn tx_facts<'a>(
        tx_hash: [u8; 32],
        block_number: i64,
        timestamp_ms: i64,
        tx_index: i32,
        resolved_inputs: Vec<ResolvedInputFacts>,
        cells: Vec<CellFacts>,
    ) -> ResolvedTxFacts<'a> {
        ResolvedTxFacts {
            unread: None,
            tx_hash,
            block_number,
            block_hash: [0x99; 32],
            timestamp_ms,
            chain_time_ms: timestamp_ms,
            block_dao_ar: 1,
            tx_index,
            dotbit_action: None,
            resolved_inputs,
            cells: cells.into(),
        }
    }

    /// The shape the bulk reducer builds for `tx` (mainnet), exactly as
    /// `apply_tx` does.
    fn bulk_shape<'a>(tx: &ResolvedTxFacts<'_>, ctx: &ReducerContext<'a>) -> FiberTxShape<'a> {
        let mut shape = FiberTxShape::new(tx.tx_hash);
        for input in &tx.resolved_inputs {
            shape
                .record_input(Network::Mainnet, tx, input, ctx)
                .unwrap();
        }
        for cell in tx.cells.iter() {
            shape
                .record_output(Network::Mainnet, tx, cell, ctx)
                .unwrap();
        }
        shape
    }

    /// Bug 1 red test (audit B2), bulk path: applying the real USDI-funded
    /// open tx must record the funding output's UDT type script hash and
    /// 16-byte LE amount on the channel row.
    #[test]
    fn bulk_channel_open_udt_funded_real_vector_sets_udt_fields() {
        let b = VectorBuilder::new();
        let usdi = Some((USDI_CODE_HASH, USDI_ARGS));
        let open_tx = hex32(USDI_OPEN_TX_HASH);

        let inputs = vec![
            b.input(
                hex32("0x7f76488c606aadf8f9cae974336c9c81a97829618b7fccb14d4097bf4ca4a3c5"),
                2,
                9_981_999_999_031,
                SECP_CODE_HASH,
                "0xd2c9b058568578c884e108e3a82ee111af6a9f4b",
            ),
            b.input(
                hex32("0x6ac8f0ad3c2408d63e2bbe756bd058c21f725f4970a6350a3d191ffb1215b6e1"),
                0,
                10_000_000_000_000,
                SECP_CODE_HASH,
                "0x2c71fb9e1c558782f6ca013fd7e8612d98990177",
            ),
        ];
        let cells = vec![
            b.cell(
                open_tx,
                0,
                36_000_000_000,
                crate::parser::fiber::FUNDING_LOCK_CODE_HASH_TESTNET,
                "0x00510ea5249c2b102ab35607ee04418ae47cb83b",
                usdi,
                &hexv("0x32ca9a3b000000000000000000000000"),
            ),
            // USDI change output — must NOT be mistaken for the funding UDT.
            b.cell(
                open_tx,
                1,
                14_200_000_000,
                SECP_CODE_HASH,
                "0xd2c9b058568578c884e108e3a82ee111af6a9f4b",
                usdi,
                &hexv("0x9cc99a3b000000000000000000000000"),
            ),
            b.cell(
                open_tx,
                2,
                9_963_999_998_062,
                SECP_CODE_HASH,
                "0xd2c9b058568578c884e108e3a82ee111af6a9f4b",
                None,
                &[],
            ),
        ];

        let frozen = b.interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);
        let mut owner = FiberOwner::new(Network::Testnet);
        owner
            .apply_tx(
                &tx_facts(open_tx, 20565583, 1_774_580_273_479, 1, inputs, cells),
                &ctx,
            )
            .unwrap();

        let channel_id = keys::encode_fiber_channel_id(&open_tx, 0);
        let channel = &owner.channels[channel_id.as_slice()];
        assert_eq!(channel.state, FiberChannelState::Open);
        assert_eq!(channel.capacity, 36_000_000_000);
        assert_eq!(channel.udt_type_hash, Some(hexv(USDI_TYPE_SCRIPT_HASH)));
        assert_eq!(channel.udt_amount, Some(1_000_000_050u128));
    }

    /// Live/bulk single-path proof for the USDI open vector: the channel row
    /// produced by the live chain (FiberDetector metadata → live writer) must
    /// equal the row produced by the bulk reducer, field for field.
    #[test]
    fn live_and_bulk_channel_open_rows_identical_for_udt_vector() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::db::writer::activities::{
            build_tx_actions_for_block, InputCellView, OutputCellView, ProtocolDetector, TxView,
        };
        use ckbadger_store::batch::StoreBatch;
        use ckbadger_store::CkbadgerStore;

        let open_tx = hex32(USDI_OPEN_TX_HASH);
        let block_number = 20565583i64;
        let timestamp_ms = 1_774_580_273_479i64;

        // ── Bulk side ──────────────────────────────────────────────────
        let b = VectorBuilder::new();
        let usdi = Some((USDI_CODE_HASH, USDI_ARGS));
        let inputs = vec![
            b.input(
                hex32("0x7f76488c606aadf8f9cae974336c9c81a97829618b7fccb14d4097bf4ca4a3c5"),
                2,
                9_981_999_999_031,
                SECP_CODE_HASH,
                "0xd2c9b058568578c884e108e3a82ee111af6a9f4b",
            ),
            b.input(
                hex32("0x6ac8f0ad3c2408d63e2bbe756bd058c21f725f4970a6350a3d191ffb1215b6e1"),
                0,
                10_000_000_000_000,
                SECP_CODE_HASH,
                "0x2c71fb9e1c558782f6ca013fd7e8612d98990177",
            ),
        ];
        let cells = vec![
            b.cell(
                open_tx,
                0,
                36_000_000_000,
                crate::parser::fiber::FUNDING_LOCK_CODE_HASH_TESTNET,
                "0x00510ea5249c2b102ab35607ee04418ae47cb83b",
                usdi,
                &hexv("0x32ca9a3b000000000000000000000000"),
            ),
            b.cell(
                open_tx,
                2,
                9_963_999_998_062,
                SECP_CODE_HASH,
                "0xd2c9b058568578c884e108e3a82ee111af6a9f4b",
                None,
                &[],
            ),
            b.cell(
                open_tx,
                3,
                9_996_199_999_787,
                SECP_CODE_HASH,
                "0x2c71fb9e1c558782f6ca013fd7e8612d98990177",
                None,
                &[],
            ),
        ];
        let frozen = b.interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);
        let mut owner = FiberOwner::new(Network::Testnet);
        owner
            .apply_tx(
                &tx_facts(open_tx, block_number, timestamp_ms, 1, inputs, cells),
                &ctx,
            )
            .unwrap();
        let channel_id = keys::encode_fiber_channel_id(&open_tx, 0);
        let bulk_channel = owner.channels[channel_id.as_slice()].clone();

        // ── Live side: detector → TxActions → live writer ──────────────
        let secp_code_hash = hexv(SECP_CODE_HASH);
        let funding_code_hash = hexv(crate::parser::fiber::FUNDING_LOCK_CODE_HASH_TESTNET);
        let usdi_code_hash = hexv(USDI_CODE_HASH);
        let usdi_args = hexv(USDI_ARGS);
        let usdi_type_hash = hexv(USDI_TYPE_SCRIPT_HASH);
        let funding_lock_args = hexv("0x00510ea5249c2b102ab35607ee04418ae47cb83b");
        let funding_lock_hash = crate::parser::script::ScriptParser::compute_script_hash_raw(
            &funding_code_hash,
            1,
            &funding_lock_args,
        );
        let secp_args_a = hexv("0xd2c9b058568578c884e108e3a82ee111af6a9f4b");
        let secp_args_b = hexv("0x2c71fb9e1c558782f6ca013fd7e8612d98990177");
        let secp_hash_a = crate::parser::script::ScriptParser::compute_script_hash_raw(
            &secp_code_hash,
            1,
            &secp_args_a,
        );
        let secp_hash_b = crate::parser::script::ScriptParser::compute_script_hash_raw(
            &secp_code_hash,
            1,
            &secp_args_b,
        );
        let prev_a = hexv("0x7f76488c606aadf8f9cae974336c9c81a97829618b7fccb14d4097bf4ca4a3c5");
        let prev_b = hexv("0x6ac8f0ad3c2408d63e2bbe756bd058c21f725f4970a6350a3d191ffb1215b6e1");
        let funding_data = hexv("0x32ca9a3b000000000000000000000000");

        let live_inputs = vec![
            InputCellView {
                previous_tx_hash: &prev_a,
                previous_output_index: 2,
                lock_script_hash: &secp_hash_a,
                lock_code_hash: &secp_code_hash,
                lock_hash_type: 1,
                lock_args: &secp_args_a,
                capacity: 9_981_999_999_031,
                occupied_capacity: 61_00000000,
                type_code_hash: None,
                type_hash_type: None,
                type_script_hash: None,
                type_args: None,
                udt_amount: None,
                item_id: None,
                dotcell: None,
                data_size: 0,
                data: &[],
                is_dao_withdraw_request: false,
                dao_compensation: None,
            },
            InputCellView {
                previous_tx_hash: &prev_b,
                previous_output_index: 0,
                lock_script_hash: &secp_hash_b,
                lock_code_hash: &secp_code_hash,
                lock_hash_type: 1,
                lock_args: &secp_args_b,
                capacity: 10_000_000_000_000,
                occupied_capacity: 61_00000000,
                type_code_hash: None,
                type_hash_type: None,
                type_script_hash: None,
                type_args: None,
                udt_amount: None,
                item_id: None,
                dotcell: None,
                data_size: 0,
                data: &[],
                is_dao_withdraw_request: false,
                dao_compensation: None,
            },
        ];
        let live_outputs = vec![
            OutputCellView {
                capacity: 36_000_000_000,
                lock_code_hash: &funding_code_hash,
                lock_hash_type: 1,
                lock_args: &funding_lock_args,
                lock_script_hash: &funding_lock_hash,
                type_code_hash: Some(&usdi_code_hash),
                type_hash_type: Some(1),
                type_args: Some(&usdi_args),
                type_script_hash: Some(&usdi_type_hash),
                data_hash: &[],
                data_size: 16,
                data: &funding_data,
                item: None,
            },
            OutputCellView {
                capacity: 9_963_999_998_062,
                lock_code_hash: &secp_code_hash,
                lock_hash_type: 1,
                lock_args: &secp_args_a,
                lock_script_hash: &secp_hash_a,
                type_code_hash: None,
                type_hash_type: None,
                type_args: None,
                type_script_hash: None,
                data_hash: &[],
                data_size: 0,
                data: &[],
                item: None,
            },
            OutputCellView {
                capacity: 9_996_199_999_787,
                lock_code_hash: &secp_code_hash,
                lock_hash_type: 1,
                lock_args: &secp_args_b,
                lock_script_hash: &secp_hash_b,
                type_code_hash: None,
                type_hash_type: None,
                type_args: None,
                type_script_hash: None,
                data_hash: &[],
                data_size: 0,
                data: &[],
                item: None,
            },
        ];
        let tx_view = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &open_tx,
            block_hash: &[0x99; 32],
            tx_index: 1,
            block_number,
            timestamp: timestamp_ms,
            is_cellbase: false,
            dotbit_action: None,
            inputs: live_inputs,
            outputs: live_outputs,
        };
        let detectors: Vec<Box<dyn ProtocolDetector>> = vec![Box::new(
            crate::db::writer::fiber_detector::FiberDetector::new(Network::Testnet),
        )];
        build_tx_actions_for_block(network, std::slice::from_ref(&tx_view), &detectors).unwrap();

        let dir = tempfile::TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let mut batch = StoreBatch::new(&store);
        crate::db::writer::fiber::apply_fiber_tx_view(&mut batch, Network::Testnet, &tx_view)
            .unwrap();
        batch.commit().unwrap();
        let live_channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();

        assert_eq!(
            live_channel, bulk_channel,
            "live-path channel row must equal the bulk-path row"
        );
    }

    /// Bug 3 red test (audit B3): live/bulk force-close parity on the real
    /// mainnet vector. The chain: open 0x18e21924… (block 15676252) →
    /// force close 0x2bce4f4c… (block 15676315, all owners fiber locks).
    /// The live rows must equal the bulk rows after each step; the bulk-built
    /// DB row for this channel carries delayEpoch 11529216145580097542 and
    /// commitment output index 0.
    #[test]
    fn live_and_bulk_force_close_rows_identical_for_mainnet_vector() {
        use crate::db::writer::activities::{
            build_tx_actions_for_block, InputCellView, OutputCellView, ProtocolDetector, TxView,
        };
        use ckbadger_store::batch::StoreBatch;
        use ckbadger_store::CkbadgerStore;

        const FUNDING_ARGS: &str = "0xac47cad13bef8a2b025abb8726b72bc59d6ffdef";
        const COMMITMENT_ARGS: &str =
            "0xac47cad13bef8a2b025abb8726b72bc59d6ffdef06000000000100a00000000000000000";
        let open_tx = hex32("0x18e21924d3590e865473aa6e16be7a1d45c2b990d5519c03b82d371467783789");
        let fc_tx = hex32("0x2bce4f4cdd42a23386325ae204bbebfb94dba267dedbe80569e1553c2fedcc7f");

        // ── Bulk side: open then force close ───────────────────────────
        let b = VectorBuilder::new();
        let open_inputs = vec![
            b.input(
                hex32("0x9345967025b585df70efda45f325564988d1ddbb3b20d30d60aef08efa2f187c"),
                2,
                49_999_998_619,
                SECP_CODE_HASH,
                "0xa9631ecab784e46aba801e4871c57a092929a6fa",
            ),
            b.input(
                hex32("0x9345967025b585df70efda45f325564988d1ddbb3b20d30d60aef08efa2f187c"),
                1,
                89_999_999_545,
                SECP_CODE_HASH,
                "0xa9631ecab784e46aba801e4871c57a092929a6fa",
            ),
            b.input(
                hex32("0xbcba65190b578218b5f8d738b0f7b6a8aff9ea780b9b3d4a923da485161e4fc6"),
                2,
                143_799_999_649,
                SECP_CODE_HASH,
                "0x9c636e7c3f711fc3b6784b073eac7777742c3d8f",
            ),
        ];
        let open_cells = vec![
            b.cell(
                open_tx,
                0,
                106_200_000_000,
                crate::parser::fiber::FUNDING_LOCK_CODE_HASH_MAINNET,
                FUNDING_ARGS,
                None,
                &[],
            ),
            b.cell(
                open_tx,
                1,
                39_999_997_543,
                SECP_CODE_HASH,
                "0xa9631ecab784e46aba801e4871c57a092929a6fa",
                None,
                &[],
            ),
            b.cell(
                open_tx,
                2,
                137_599_999_298,
                SECP_CODE_HASH,
                "0x9c636e7c3f711fc3b6784b073eac7777742c3d8f",
                None,
                &[],
            ),
        ];
        let fc_inputs = vec![b.input(
            open_tx,
            0,
            106_200_000_000,
            crate::parser::fiber::FUNDING_LOCK_CODE_HASH_MAINNET,
            FUNDING_ARGS,
        )];
        let fc_cells = vec![b.cell(
            fc_tx,
            0,
            106_199_999_545,
            crate::parser::fiber::COMMITMENT_LOCK_CODE_HASH_MAINNET,
            COMMITMENT_ARGS,
            None,
            &[],
        )];
        let frozen = b.interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);
        let mut owner = FiberOwner::new(Network::Mainnet);
        owner
            .apply_tx(
                &tx_facts(
                    open_tx,
                    15676252,
                    1_742_364_647_196,
                    5,
                    open_inputs,
                    open_cells,
                ),
                &ctx,
            )
            .unwrap();
        owner
            .apply_tx(
                &tx_facts(fc_tx, 15676315, 1_742_365_295_267, 14, fc_inputs, fc_cells),
                &ctx,
            )
            .unwrap();
        let channel_id = keys::encode_fiber_channel_id(&open_tx, 0);
        let bulk_channel = owner.channels[channel_id.as_slice()].clone();
        // Bulk parity with the audited DB row for this channel:
        assert_eq!(bulk_channel.delay_epoch, Some(11529216145580097542u64));
        assert_eq!(bulk_channel.commitment_output_index, Some(0));
        // Real DB participants (audit evidence, channel 0x3cce5863…):
        assert_eq!(
            bulk_channel.participants,
            vec![
                hexv("0x5a76ef0a255f2703c47c697332bc0e8fefdc02ef58a7f874143ba7d79bd31548"),
                hexv("0x724f15b7e78b82b068f69d442a0993b549ef59d2f7a035066a6cc54847396bf6"),
            ]
        );

        // ── Live side: detector → TxActions → live writer, both txs ────
        let secp_code_hash = hexv(SECP_CODE_HASH);
        let funding_code_hash = hexv(crate::parser::fiber::FUNDING_LOCK_CODE_HASH_MAINNET);
        let commitment_code_hash = hexv(crate::parser::fiber::COMMITMENT_LOCK_CODE_HASH_MAINNET);
        let funding_args = hexv(FUNDING_ARGS);
        let commitment_args = hexv(COMMITMENT_ARGS);
        let funding_lock_hash = crate::parser::script::ScriptParser::compute_script_hash_raw(
            &funding_code_hash,
            1,
            &funding_args,
        );
        let commitment_lock_hash = crate::parser::script::ScriptParser::compute_script_hash_raw(
            &commitment_code_hash,
            1,
            &commitment_args,
        );
        let secp_args_a = hexv("0xa9631ecab784e46aba801e4871c57a092929a6fa");
        let secp_args_b = hexv("0x9c636e7c3f711fc3b6784b073eac7777742c3d8f");
        let secp_hash_a = crate::parser::script::ScriptParser::compute_script_hash_raw(
            &secp_code_hash,
            1,
            &secp_args_a,
        );
        let secp_hash_b = crate::parser::script::ScriptParser::compute_script_hash_raw(
            &secp_code_hash,
            1,
            &secp_args_b,
        );
        let prev_a = hexv("0x9345967025b585df70efda45f325564988d1ddbb3b20d30d60aef08efa2f187c");
        let prev_b = hexv("0xbcba65190b578218b5f8d738b0f7b6a8aff9ea780b9b3d4a923da485161e4fc6");

        fn secp_input_view<'a>(
            code_hash: &'a [u8],
            prev: &'a [u8],
            idx: u32,
            capacity: i64,
            hash: &'a [u8],
            args: &'a [u8],
        ) -> InputCellView<'a> {
            InputCellView {
                previous_tx_hash: prev,
                previous_output_index: idx,
                lock_script_hash: hash,
                lock_code_hash: code_hash,
                lock_hash_type: 1,
                lock_args: args,
                capacity,
                occupied_capacity: 61_00000000,
                type_code_hash: None,
                type_hash_type: None,
                type_script_hash: None,
                type_args: None,
                udt_amount: None,
                item_id: None,
                dotcell: None,
                data_size: 0,
                data: &[],
                is_dao_withdraw_request: false,
                dao_compensation: None,
            }
        }
        fn secp_output_view<'a>(
            code_hash: &'a [u8],
            capacity: i64,
            hash: &'a [u8],
            args: &'a [u8],
        ) -> OutputCellView<'a> {
            OutputCellView {
                capacity,
                lock_code_hash: code_hash,
                lock_hash_type: 1,
                lock_args: args,
                lock_script_hash: hash,
                type_code_hash: None,
                type_hash_type: None,
                type_args: None,
                type_script_hash: None,
                data_hash: &[],
                data_size: 0,
                data: &[],
                item: None,
            }
        }

        let open_view = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &open_tx,
            block_hash: &[0x98; 32],
            tx_index: 5,
            block_number: 15676252,
            timestamp: 1_742_364_647_196,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![
                secp_input_view(
                    &secp_code_hash,
                    &prev_a,
                    2,
                    49_999_998_619,
                    &secp_hash_a,
                    &secp_args_a,
                ),
                secp_input_view(
                    &secp_code_hash,
                    &prev_a,
                    1,
                    89_999_999_545,
                    &secp_hash_a,
                    &secp_args_a,
                ),
                secp_input_view(
                    &secp_code_hash,
                    &prev_b,
                    2,
                    143_799_999_649,
                    &secp_hash_b,
                    &secp_args_b,
                ),
            ],
            outputs: vec![
                OutputCellView {
                    capacity: 106_200_000_000,
                    lock_code_hash: &funding_code_hash,
                    lock_hash_type: 1,
                    lock_args: &funding_args,
                    lock_script_hash: &funding_lock_hash,
                    type_code_hash: None,
                    type_hash_type: None,
                    type_args: None,
                    type_script_hash: None,
                    data_hash: &[],
                    data_size: 0,
                    data: &[],
                    item: None,
                },
                secp_output_view(&secp_code_hash, 39_999_997_543, &secp_hash_a, &secp_args_a),
                secp_output_view(&secp_code_hash, 137_599_999_298, &secp_hash_b, &secp_args_b),
            ],
        };
        let fc_view = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &fc_tx,
            block_hash: &[0x97; 32],
            tx_index: 14,
            block_number: 15676315,
            timestamp: 1_742_365_295_267,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![InputCellView {
                previous_tx_hash: &open_tx,
                previous_output_index: 0,
                lock_script_hash: &funding_lock_hash,
                lock_code_hash: &funding_code_hash,
                lock_hash_type: 1,
                lock_args: &funding_args,
                capacity: 106_200_000_000,
                occupied_capacity: 61_00000000,
                type_code_hash: None,
                type_hash_type: None,
                type_script_hash: None,
                type_args: None,
                udt_amount: None,
                item_id: None,
                dotcell: None,
                data_size: 0,
                data: &[],
                is_dao_withdraw_request: false,
                dao_compensation: None,
            }],
            outputs: vec![OutputCellView {
                capacity: 106_199_999_545,
                lock_code_hash: &commitment_code_hash,
                lock_hash_type: 1,
                lock_args: &commitment_args,
                lock_script_hash: &commitment_lock_hash,
                type_code_hash: None,
                type_hash_type: None,
                type_args: None,
                type_script_hash: None,
                data_hash: &[],
                data_size: 0,
                data: &[],
                item: None,
            }],
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> = vec![Box::new(
            crate::db::writer::fiber_detector::FiberDetector::new(Network::Mainnet),
        )];
        let dir = tempfile::TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        for view in [open_view, fc_view] {
            build_tx_actions_for_block(Network::Mainnet, std::slice::from_ref(&view), &detectors)
                .unwrap();
            let mut batch = StoreBatch::new(&store);
            crate::db::writer::fiber::apply_fiber_tx_view(&mut batch, Network::Mainnet, &view)
                .unwrap();
            batch.commit().unwrap();
        }
        let live_channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();

        assert_eq!(
            live_channel, bulk_channel,
            "live-path force-closed channel row must equal the bulk-path row"
        );
        // The commitment index must resolve identically too: keyed by the
        // commitment cell's out point (plan D1; was `blake2b(args)`).
        let _ = &commitment_args;
        assert_eq!(
            store
                .get_fiber_channel_id_by_commitment(&fc_tx, 0)
                .unwrap()
                .unwrap(),
            channel_id
        );
    }

    // ═══════════════════════════════════════════════════════════════════
    // Scenario harness: the same transactions through the bulk reducer and
    // through the live detector → writer, with every Fiber row both write.
    // ═══════════════════════════════════════════════════════════════════

    /// One cell of a scenario, as both sync paths see it.
    #[derive(Clone)]
    struct ScenarioCell {
        tx_hash: [u8; 32],
        index: u32,
        capacity: i64,
        lock_code_hash: Vec<u8>,
        /// The lock's `hash_type` byte (`type` = 1 unless a scenario says so).
        lock_hash_type: u8,
        lock_args: Vec<u8>,
        /// `(code_hash, args)`, hash type `type`.
        type_script: Option<(Vec<u8>, Vec<u8>)>,
        data: Vec<u8>,
    }

    impl ScenarioCell {
        fn new(tx_hash: [u8; 32], index: u32, capacity: i64, code: &str, args: Vec<u8>) -> Self {
            Self {
                tx_hash,
                index,
                capacity,
                lock_code_hash: hexv(code),
                lock_hash_type: 1,
                lock_args: args,
                type_script: None,
                data: Vec::new(),
            }
        }

        fn typed(mut self, code: &str, args: &str, data: Vec<u8>) -> Self {
            self.type_script = Some((hexv(code), hexv(args)));
            self.data = data;
            self
        }

        /// The same lock referenced by another `hash_type` byte.
        fn lock_hash_type(mut self, hash_type: u8) -> Self {
            self.lock_hash_type = hash_type;
            self
        }

        fn lock_script_hash(&self) -> Vec<u8> {
            crate::parser::script::ScriptParser::compute_script_hash_raw(
                &self.lock_code_hash,
                self.lock_hash_type,
                &self.lock_args,
            )
        }

        fn type_script_hash(&self) -> Option<Vec<u8>> {
            self.type_script.as_ref().map(|(code, args)| {
                crate::parser::script::ScriptParser::compute_script_hash_raw(code, 1, args)
            })
        }
    }

    struct ScenarioTx {
        hash: [u8; 32],
        block_number: i64,
        timestamp_ms: i64,
        tx_index: i32,
        inputs: Vec<ScenarioCell>,
        outputs: Vec<ScenarioCell>,
    }

    impl ScenarioTx {
        /// `outputs` given as (capacity, lock code hash, lock args); their
        /// out points are this transaction's.
        fn new(
            hash: [u8; 32],
            block_number: i64,
            inputs: Vec<ScenarioCell>,
            outputs: Vec<ScenarioCell>,
        ) -> Self {
            let outputs = outputs
                .into_iter()
                .enumerate()
                .map(|(index, mut cell)| {
                    cell.tx_hash = hash;
                    cell.index = index as u32;
                    cell
                })
                .collect();
            Self {
                hash,
                block_number,
                timestamp_ms: 1_700_000_000_000 + block_number * 1_000,
                tx_index: 1,
                inputs,
                outputs,
            }
        }

        fn output(&self, index: usize) -> ScenarioCell {
            self.outputs[index].clone()
        }
    }

    /// An output-to-be: its out point is set by `ScenarioTx::new`.
    fn out(capacity: i64, code: &str, args: Vec<u8>) -> ScenarioCell {
        ScenarioCell::new([0; 32], 0, capacity, code, args)
    }

    /// Every Fiber row of one sync path, decoded where the value is a struct.
    #[derive(Debug, PartialEq)]
    struct FiberRows {
        channels: Vec<(Vec<u8>, FiberChannel)>,
        by_commitment: Vec<(Vec<u8>, Vec<u8>)>,
        addr_channel_keys: Vec<Vec<u8>>,
    }

    impl VectorBuilder {
        fn scenario_cell_facts(&self, cell: &ScenarioCell) -> CellFacts {
            let (type_script_hash_id, type_code_hash_id, type_hash_type, type_args_id) =
                match &cell.type_script {
                    Some((code, args)) => (
                        Some(self.id(cell.type_script_hash().unwrap())),
                        Some(self.id(code.clone())),
                        Some(1),
                        Some(self.id(args.clone())),
                    ),
                    None => (None, None, None, None),
                };
            CellFacts {
                outpoint: OutPointKey::new(cell.tx_hash, cell.index),
                created_at_block: 0,
                created_by_block_dao_ar: 1,
                capacity: cell.capacity,
                lock_script_hash_id: self.id(cell.lock_script_hash()),
                lock_code_hash_id: self.id(cell.lock_code_hash.clone()),
                lock_hash_type: i16::from(cell.lock_hash_type),
                lock_args_id: self.id(cell.lock_args.clone()),
                type_script_hash_id,
                type_code_hash_id,
                type_hash_type,
                type_args_id,
                occupied_capacity: 61_00000000,
                data_size: cell.data.len() as i32,
                data: cell.data.clone(),
                data_hash: None,
                udt_amount: None,
                semantic_tag: CellSemanticTag::Plain,
                dao_state: None,
                protocol_facts: None,
            }
        }

        fn scenario_input_facts(&self, cell: &ScenarioCell) -> ResolvedInputFacts {
            let facts = self.scenario_cell_facts(cell);
            ResolvedInputFacts {
                outpoint: facts.outpoint,
                created_at_block: 0,
                created_by_block_dao_ar: 1,
                capacity: facts.capacity,
                occupied_capacity: facts.occupied_capacity,
                udt_amount: None,
                lock_script_hash_id: facts.lock_script_hash_id,
                lock_code_hash_id: facts.lock_code_hash_id,
                lock_hash_type: facts.lock_hash_type,
                lock_args_id: facts.lock_args_id,
                type_script_hash_id: facts.type_script_hash_id,
                type_code_hash_id: facts.type_code_hash_id,
                type_hash_type: facts.type_hash_type,
                type_args_id: facts.type_args_id,
                data_size: facts.data_size,
                data_hash: None,
                semantic_tag: CellSemanticTag::Plain,
                dao_state: None,
                dao_compensation_ars: None,
                protocol_facts: None,
            }
        }
    }

    /// The scenario through the bulk reducer, one `apply_tx` per transaction.
    fn bulk_rows(network: Network, txs: &[ScenarioTx]) -> Result<FiberRows> {
        let b = VectorBuilder::new();
        let facts: Vec<_> = txs
            .iter()
            .map(|tx| {
                (
                    tx,
                    tx.inputs
                        .iter()
                        .map(|c| b.scenario_input_facts(c))
                        .collect::<Vec<_>>(),
                    tx.outputs
                        .iter()
                        .map(|c| b.scenario_cell_facts(c))
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        let frozen = b.interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);
        let mut owner = FiberOwner::new(network);
        for (tx, inputs, cells) in facts {
            owner.apply_tx(
                &tx_facts(
                    tx.hash,
                    tx.block_number,
                    tx.timestamp_ms,
                    tx.tx_index,
                    inputs,
                    cells,
                ),
                &ctx,
            )?;
        }
        let mut addr_channel_keys: Vec<Vec<u8>> = owner
            .channels
            .iter()
            .flat_map(|(id, channel)| {
                channel
                    .participants
                    .iter()
                    .map(|participant| keys::encode_addr_fiber_channel_key(participant, id))
            })
            .collect();
        addr_channel_keys.sort();
        Ok(FiberRows {
            channels: owner.channels.into_iter().collect(),
            by_commitment: owner.channel_by_commitment.into_iter().collect(),
            addr_channel_keys,
        })
    }

    /// The scenario through the live detector and writer, one committed batch
    /// per transaction.
    fn live_rows(network: Network, txs: &[ScenarioTx]) -> Result<FiberRows> {
        use crate::db::writer::activities::{
            build_tx_actions_for_block, InputCellView, OutputCellView, ProtocolDetector, TxView,
        };
        use ckbadger_store::batch::StoreBatch;
        use ckbadger_store::CkbadgerStore;

        struct Owned {
            lock_hash: Vec<u8>,
            type_hash: Option<Vec<u8>>,
        }
        let owned = |cells: &[ScenarioCell]| -> Vec<Owned> {
            cells
                .iter()
                .map(|c| Owned {
                    lock_hash: c.lock_script_hash(),
                    type_hash: c.type_script_hash(),
                })
                .collect()
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> = vec![Box::new(
            crate::db::writer::fiber_detector::FiberDetector::new(network),
        )];
        let dir = tempfile::TempDir::new()?;
        let store = CkbadgerStore::open_domain(dir.path())?;
        for tx in txs {
            let input_owned = owned(&tx.inputs);
            let output_owned = owned(&tx.outputs);
            let view = TxView {
                unread_item_type_scripts: Vec::new(),
                rereads: Vec::new(),
                tx_hash: &tx.hash,
                block_hash: &[0x99; 32],
                tx_index: tx.tx_index,
                block_number: tx.block_number,
                timestamp: tx.timestamp_ms,
                is_cellbase: false,
                dotbit_action: None,
                inputs: tx
                    .inputs
                    .iter()
                    .zip(&input_owned)
                    .map(|(c, o)| InputCellView {
                        previous_tx_hash: &c.tx_hash,
                        previous_output_index: c.index,
                        lock_script_hash: &o.lock_hash,
                        lock_code_hash: &c.lock_code_hash,
                        lock_hash_type: i16::from(c.lock_hash_type),
                        lock_args: &c.lock_args,
                        capacity: c.capacity,
                        occupied_capacity: 61_00000000,
                        type_code_hash: c.type_script.as_ref().map(|(code, _)| code.as_slice()),
                        type_hash_type: c.type_script.as_ref().map(|_| 1),
                        type_script_hash: o.type_hash.as_deref(),
                        type_args: c.type_script.as_ref().map(|(_, args)| args.as_slice()),
                        udt_amount: None,
                        item_id: None,
                        dotcell: None,
                        data_size: c.data.len() as i32,
                        data: &c.data,
                        is_dao_withdraw_request: false,
                        dao_compensation: None,
                    })
                    .collect(),
                outputs: tx
                    .outputs
                    .iter()
                    .zip(&output_owned)
                    .map(|(c, o)| OutputCellView {
                        capacity: c.capacity,
                        lock_code_hash: &c.lock_code_hash,
                        lock_hash_type: i16::from(c.lock_hash_type),
                        lock_args: &c.lock_args,
                        lock_script_hash: &o.lock_hash,
                        type_code_hash: c.type_script.as_ref().map(|(code, _)| code.as_slice()),
                        type_hash_type: c.type_script.as_ref().map(|_| 1),
                        type_args: c.type_script.as_ref().map(|(_, args)| args.as_slice()),
                        type_script_hash: o.type_hash.as_deref(),
                        data_hash: &[],
                        data_size: c.data.len() as i32,
                        data: &c.data,
                        item: None,
                    })
                    .collect(),
            };
            build_tx_actions_for_block(network, std::slice::from_ref(&view), &detectors)?;
            let mut batch = StoreBatch::new(&store);
            crate::db::writer::fiber::apply_fiber_tx_view(&mut batch, network, &view)?;
            batch.commit()?;
        }
        let rows = |cf: &str| -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
            store
                .iterator_cf(store.cf(cf), rocksdb::IteratorMode::Start)
                .map(|row| {
                    let (key, value) = row?;
                    Ok((key.to_vec(), value.to_vec()))
                })
                .collect()
        };
        Ok(FiberRows {
            channels: store.list_fiber_channels(10_000, None, None)?,
            by_commitment: rows(CF_FIBER_CHANNEL_BY_COMMITMENT)?,
            addr_channel_keys: rows(CF_ADDR_FIBER_CHANNELS)?
                .into_iter()
                .map(|(key, _)| key)
                .collect(),
        })
    }

    /// Both paths must succeed and write identical Fiber rows (mainnet).
    fn identical_rows(txs: &[ScenarioTx]) -> FiberRows {
        identical_rows_on(Network::Mainnet, txs)
    }

    /// Both paths, on the given network, must succeed and write identical
    /// Fiber rows.
    fn identical_rows_on(network: Network, txs: &[ScenarioTx]) -> FiberRows {
        let bulk = bulk_rows(network, txs).expect("bulk reducer must index the scenario");
        let live =
            live_rows(network, txs).expect("live detector and writer must index the scenario");
        assert_eq!(bulk, live, "bulk and live Fiber rows must be identical");
        bulk
    }

    const ALICE_ARGS: &str = "0xd2c9b058568578c884e108e3a82ee111af6a9f4b";

    fn alice_cell(tx_hash: [u8; 32], index: u32, capacity: i64) -> ScenarioCell {
        ScenarioCell::new(tx_hash, index, capacity, SECP_CODE_HASH, hexv(ALICE_ARGS))
    }

    fn commitment_args(len: usize, features: Option<u8>) -> Vec<u8> {
        let mut args = vec![0x55; 20];
        args.extend_from_slice(&0xa000_0100_0000_0001u64.to_le_bytes());
        args.extend_from_slice(&1u64.to_be_bytes());
        args.resize(len.max(36), 0x66);
        args.truncate(len);
        if let Some(features) = features {
            args.push(features);
        }
        args
    }

    fn valid_open(hash: [u8; 32], block_number: i64) -> ScenarioTx {
        ScenarioTx::new(
            hash,
            block_number,
            vec![alice_cell([0x50; 32], 0, 1000_00000000)],
            vec![
                out(
                    500_00000000,
                    crate::parser::fiber::FUNDING_LOCK_CODE_HASH_MAINNET,
                    vec![0x44; 20],
                ),
                out(499_00000000, SECP_CODE_HASH, hexv(ALICE_ARGS)),
            ],
        )
    }

    /// Review 45fd N1 (plan D9): a cell carrying the commitment-lock code hash
    /// with 10-byte args is an ordinary cell: no channel rows, the build goes
    /// on, and its lock is an ordinary participant of the transaction.
    #[test]
    fn commitment_output_with_10_byte_args_is_an_ordinary_cell() {
        let tx = ScenarioTx::new(
            [0x61; 32],
            100,
            vec![alice_cell([0x60; 32], 0, 100_00000000)],
            vec![
                out(
                    61_00000000,
                    crate::parser::fiber::COMMITMENT_LOCK_CODE_HASH_MAINNET,
                    vec![0x0a; 10],
                ),
                out(38_00000000, SECP_CODE_HASH, hexv(ALICE_ARGS)),
            ],
        );
        let not_a_commitment = tx.output(0).lock_script_hash();
        let rows = identical_rows(std::slice::from_ref(&tx));
        assert!(rows.channels.is_empty() && rows.by_commitment.is_empty());

        let b = VectorBuilder::new();
        let inputs = tx
            .inputs
            .iter()
            .map(|c| b.scenario_input_facts(c))
            .collect();
        let cells = tx
            .outputs
            .iter()
            .map(|c| b.scenario_cell_facts(c))
            .collect();
        let frozen = b.interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);
        let facts = tx_facts(tx.hash, tx.block_number, tx.timestamp_ms, 1, inputs, cells);
        let shape = bulk_shape(&facts, &ctx);
        assert!(shape.commitment_outputs.is_empty());
        assert!(shape.participants.contains(&not_a_commitment));
        assert!(!shape.has_fiber_cells());
    }

    /// Review 45fd N1 (plan D9): a funding-lock cell with 5-byte args opens no
    /// channel; its lock is an ordinary participant.
    #[test]
    fn funding_output_with_5_byte_args_is_an_ordinary_cell() {
        let tx = ScenarioTx::new(
            [0x63; 32],
            100,
            vec![alice_cell([0x62; 32], 0, 100_00000000)],
            vec![
                out(
                    61_00000000,
                    crate::parser::fiber::FUNDING_LOCK_CODE_HASH_MAINNET,
                    vec![0x05; 5],
                ),
                out(38_00000000, SECP_CODE_HASH, hexv(ALICE_ARGS)),
            ],
        );
        let not_a_funding = tx.output(0).lock_script_hash();
        let rows = identical_rows(std::slice::from_ref(&tx));
        assert!(rows.channels.is_empty());

        let b = VectorBuilder::new();
        let inputs = tx
            .inputs
            .iter()
            .map(|c| b.scenario_input_facts(c))
            .collect();
        let cells = tx
            .outputs
            .iter()
            .map(|c| b.scenario_cell_facts(c))
            .collect();
        let frozen = b.interner.snapshot_for_reads();
        let ctx = ReducerContext::new(&frozen);
        let facts = tx_facts(tx.hash, tx.block_number, tx.timestamp_ms, 1, inputs, cells);
        let shape = bulk_shape(&facts, &ctx);
        assert!(shape.funding_outputs.is_empty());
        assert!(shape.participants.contains(&not_a_funding));
        assert!(!shape.has_fiber_cells());
    }

    /// Review 45fd N1 (plan D9; replaces `bulk_channel_open_udt_funding_short_data_bails`):
    /// a typed funding-lock cell whose data cannot hold the 16-byte amount is
    /// an ordinary cell, when created and when spent.
    #[test]
    fn typed_funding_output_with_8_byte_data_is_an_ordinary_cell() {
        let create = ScenarioTx::new(
            [0x65; 32],
            100,
            vec![alice_cell([0x64; 32], 0, 1000_00000000)],
            vec![
                out(
                    360_00000000,
                    crate::parser::fiber::FUNDING_LOCK_CODE_HASH_TESTNET,
                    hexv("0x00510ea5249c2b102ab35607ee04418ae47cb83b"),
                )
                .typed(USDI_CODE_HASH, USDI_ARGS, vec![0x08; 8]),
                out(639_00000000, SECP_CODE_HASH, hexv(ALICE_ARGS)),
            ],
        );
        let spend = ScenarioTx::new(
            [0x66; 32],
            101,
            vec![create.output(0)],
            vec![out(359_00000000, SECP_CODE_HASH, hexv(ALICE_ARGS)).typed(
                USDI_CODE_HASH,
                USDI_ARGS,
                vec![0x08; 8],
            )],
        );
        let rows = identical_rows_on(Network::Testnet, &[create, spend]);
        assert!(rows.channels.is_empty());
    }

    /// Review 45fd finding 8 + N1 (plan D9): a tracked channel's funding spent
    /// into a commitment-code-hash output whose args fit no deployed layout has
    /// no commitment output: it is a plain (cooperative) close, never a force
    /// close tracking that cell.
    #[test]
    fn funding_spent_into_malformed_commitment_output_is_a_cooperative_close() {
        let open_hash = [0x67; 32];
        for args in [
            commitment_args(10, None),
            commitment_args(40, None),
            commitment_args(57, Some(0x00)),
            commitment_args(57, Some(0x01))
                .into_iter()
                .chain([0x00])
                .collect(),
        ] {
            let open = valid_open(open_hash, 100);
            let close = ScenarioTx::new(
                [0x68; 32],
                101,
                vec![open.output(0)],
                vec![out(
                    499_99999000,
                    crate::parser::fiber::COMMITMENT_LOCK_CODE_HASH_MAINNET,
                    args.clone(),
                )],
            );
            let rows = identical_rows(&[open, close]);
            assert_eq!(rows.channels.len(), 1, "args_len={}", args.len());
            let (id, channel) = &rows.channels[0];
            assert_eq!(id, &keys::encode_fiber_channel_id(&open_hash, 0));
            assert_eq!(
                channel.state,
                FiberChannelState::CooperativelyClosed,
                "args_len={}",
                args.len()
            );
            assert_eq!(channel.close_tx_hash, Some(vec![0x68; 32]));
            assert_eq!(channel.commitment_tx_hash, None);
            assert_eq!(channel.delay_epoch, None);
            assert!(rows.by_commitment.is_empty());
        }
    }

    /// The daric 56-byte layout (36-byte head + pending-HTLC hash) is a
    /// deployed commitment layout: a force close into it is tracked.
    #[test]
    fn force_close_into_56_byte_commitment_is_tracked() {
        let open_hash = [0x69; 32];
        let open = valid_open(open_hash, 100);
        let args = commitment_args(56, None);
        let close = ScenarioTx::new(
            [0x6a; 32],
            101,
            vec![open.output(0)],
            vec![out(
                499_99999000,
                crate::parser::fiber::COMMITMENT_LOCK_CODE_HASH_MAINNET,
                args.clone(),
            )],
        );
        let rows = identical_rows(&[open, close]);
        let (id, channel) = &rows.channels[0];
        assert_eq!(channel.state, FiberChannelState::ForceClosed);
        assert_eq!(channel.commitment_tx_hash, Some(vec![0x6a; 32]));
        assert_eq!(channel.delay_epoch, Some(0xa000_0100_0000_0001));
        assert_eq!(
            rows.by_commitment,
            vec![(keys::encode_fiber_outpoint(&[0x6a; 32], 0), id.clone())]
        );
    }

    /// A tracked commitment spent into payouts plus a commitment-code-hash
    /// output whose args fit no layout: that output is an ordinary cell, so
    /// the spend is the channel's settlement (the old reducer halted on it).
    #[test]
    fn settlement_with_an_extra_malformed_commitment_output_is_a_settlement() {
        let open_hash = [0x6b; 32];
        let open = valid_open(open_hash, 100);
        // 36-byte head + settlement hash + first-settlement flag 0x00.
        let mut tracked = commitment_args(56, None);
        tracked.push(0x00);
        let close = ScenarioTx::new(
            [0x6c; 32],
            101,
            vec![open.output(0)],
            vec![out(
                499_99999000,
                crate::parser::fiber::COMMITMENT_LOCK_CODE_HASH_MAINNET,
                tracked.clone(),
            )],
        );
        assert_eq!(tracked.len(), 57);
        let settle = ScenarioTx::new(
            [0x6d; 32],
            102,
            vec![close.output(0)],
            vec![
                out(438_99998000, SECP_CODE_HASH, hexv(ALICE_ARGS)),
                out(
                    61_00000000,
                    crate::parser::fiber::COMMITMENT_LOCK_CODE_HASH_MAINNET,
                    vec![0x0a; 10],
                ),
            ],
        );
        let rows = identical_rows(&[open, close, settle]);
        let (_, channel) = &rows.channels[0];
        assert_eq!(channel.state, FiberChannelState::Settled);
        assert_eq!(channel.settlement_tx_hash, Some(vec![0x6d; 32]));
        assert_eq!(channel.commitment_tx_hash, Some(vec![0x6c; 32]));
    }

    /// A valid open on testnet: Alice funds a testnet funding cell.
    fn valid_testnet_open(hash: [u8; 32], block_number: i64) -> ScenarioTx {
        ScenarioTx::new(
            hash,
            block_number,
            vec![alice_cell([0x50; 32], 0, 1000_00000000)],
            vec![
                out(
                    500_00000000,
                    crate::parser::fiber::FUNDING_LOCK_CODE_HASH_TESTNET,
                    vec![0x44; 20],
                ),
                out(499_00000000, SECP_CODE_HASH, hexv(ALICE_ARGS)),
            ],
        )
    }

    /// Lane "re-sync round B", rule 1 (C1): the 2024 testnet commitment lock
    /// (P2WSH, fiber-scripts ed176dfe49 / 73709c6b68 / 400a3d5c89) accepts
    /// exactly 20 bytes of args, the blake2b-160 of the witness script. On
    /// testnet a funding cell spent into such an output is a force close
    /// tracking it; the args carry no delay, so the channel's delay is `None`.
    /// Both paths stored it as a cooperative close.
    #[test]
    fn testnet_force_close_into_20_byte_p2wsh_commitment_is_tracked() {
        let open_hash = [0x70; 32];
        let open = valid_testnet_open(open_hash, 100);
        let close = ScenarioTx::new(
            [0x71; 32],
            101,
            vec![open.output(0)],
            vec![out(
                499_99999000,
                crate::parser::fiber::COMMITMENT_LOCK_CODE_HASH_TESTNET,
                vec![0x2a; 20],
            )],
        );
        let rows = identical_rows_on(Network::Testnet, &[open, close]);
        assert_eq!(rows.channels.len(), 1);
        let (id, channel) = &rows.channels[0];
        assert_eq!(id, &keys::encode_fiber_channel_id(&open_hash, 0));
        assert_eq!(channel.state, FiberChannelState::ForceClosed);
        assert_eq!(channel.close_tx_hash, Some(vec![0x71; 32]));
        assert_eq!(channel.commitment_tx_hash, Some(vec![0x71; 32]));
        assert_eq!(channel.commitment_output_index, Some(0));
        assert_eq!(channel.delay_epoch, None);
        assert_eq!(rows.by_commitment.len(), 1);
        assert_eq!(rows.by_commitment[0].1, id.clone());
    }

    /// Rule 1: mainnet never deployed the P2WSH layout, so the same 20-byte
    /// args under the mainnet commitment lock are an ordinary cell and the
    /// funding spend is a cooperative close.
    #[test]
    fn mainnet_funding_spent_into_20_byte_commitment_args_is_a_cooperative_close() {
        let open_hash = [0x72; 32];
        let open = valid_open(open_hash, 100);
        let close = ScenarioTx::new(
            [0x73; 32],
            101,
            vec![open.output(0)],
            vec![out(
                499_99999000,
                crate::parser::fiber::COMMITMENT_LOCK_CODE_HASH_MAINNET,
                vec![0x2a; 20],
            )],
        );
        let rows = identical_rows(&[open, close]);
        assert_eq!(rows.channels.len(), 1);
        let (_, channel) = &rows.channels[0];
        assert_eq!(channel.state, FiberChannelState::CooperativelyClosed);
        assert_eq!(channel.commitment_tx_hash, None);
        assert!(rows.by_commitment.is_empty());
    }

    /// The registry's pair rule: a funding-lock Type ID referenced with
    /// `hash_type = data1` names no binary, so the cell is an ordinary cell
    /// and opens no channel.
    #[test]
    fn funding_output_with_a_data1_hash_type_is_an_ordinary_cell() {
        let tx = ScenarioTx::new(
            [0x75; 32],
            100,
            vec![alice_cell([0x74; 32], 0, 1000_00000000)],
            vec![
                out(
                    500_00000000,
                    crate::parser::fiber::FUNDING_LOCK_CODE_HASH_MAINNET,
                    vec![0x44; 20],
                )
                .lock_hash_type(2),
                out(499_00000000, SECP_CODE_HASH, hexv(ALICE_ARGS)),
            ],
        );
        let rows = identical_rows(std::slice::from_ref(&tx));
        assert!(rows.channels.is_empty(), "{:?}", rows.channels);
    }

    /// The registry's pair rule: the registered funding binary by data1 runs
    /// the funding lock on either network, so it opens a channel on both.
    #[test]
    fn the_registered_funding_binary_by_data1_opens_a_channel_on_either_network() {
        for network in [Network::Mainnet, Network::Testnet] {
            let tx = ScenarioTx::new(
                [0x7b; 32],
                100,
                vec![alice_cell([0x7a; 32], 0, 1000_00000000)],
                vec![
                    out(500_00000000, FUNDING_BINARY, vec![0x44; 20]).lock_hash_type(2),
                    out(499_00000000, SECP_CODE_HASH, hexv(ALICE_ARGS)),
                ],
            );
            let rows = identical_rows_on(network, std::slice::from_ref(&tx));
            assert_eq!(rows.channels.len(), 1, "{network:?}");
            assert_eq!(rows.channels[0].1.state, FiberChannelState::Open);
        }
    }

    /// The registry's pair rule: a commitment-lock Type ID referenced with
    /// `hash_type = data` is an ordinary cell, so a funding spent into it
    /// (with valid 57-byte args) is a cooperative close tracking nothing.
    #[test]
    fn funding_spent_into_a_data_hash_type_commitment_output_is_a_cooperative_close() {
        let open_hash = [0x76; 32];
        let open = valid_open(open_hash, 100);
        let mut args = commitment_args(56, None);
        args.push(0x00);
        let close = ScenarioTx::new(
            [0x77; 32],
            101,
            vec![open.output(0)],
            vec![out(
                499_99999000,
                crate::parser::fiber::COMMITMENT_LOCK_CODE_HASH_MAINNET,
                args,
            )
            .lock_hash_type(0)],
        );
        let rows = identical_rows(&[open, close]);
        let (_, channel) = &rows.channels[0];
        assert_eq!(channel.state, FiberChannelState::CooperativelyClosed);
        assert!(rows.by_commitment.is_empty());
    }

    /// Lane "re-sync round B", rule 4 (P1b): a network's own Type IDs only.
    /// On mainnet the testnet funding lock's Type ID is held by no cell, so
    /// a lock naming it runs no code and the cell is ordinary; on testnet the
    /// same for the mainnet Type ID. Both paths opened a channel that could
    /// never close (no one can spend such a cell).
    #[test]
    fn the_other_networks_funding_type_id_is_an_ordinary_cell() {
        for (network, other) in [
            (
                Network::Mainnet,
                crate::parser::fiber::FUNDING_LOCK_CODE_HASH_TESTNET,
            ),
            (
                Network::Testnet,
                crate::parser::fiber::FUNDING_LOCK_CODE_HASH_MAINNET,
            ),
        ] {
            let tx = ScenarioTx::new(
                [0x79; 32],
                100,
                vec![alice_cell([0x78; 32], 0, 1000_00000000)],
                vec![
                    out(500_00000000, other, vec![0x44; 20]),
                    out(499_00000000, SECP_CODE_HASH, hexv(ALICE_ARGS)),
                ],
            );
            let rows = identical_rows_on(network, std::slice::from_ref(&tx));
            assert!(rows.channels.is_empty(), "{network:?}: {:?}", rows.channels);
        }
    }

    /// Rule 4: a funding cell spent into the OTHER network's commitment Type
    /// ID (57-byte args every deployment accepts) has no commitment output on
    /// this network: a cooperative close tracking nothing. Both paths force
    /// closed the channel and tracked a cell no one can spend.
    #[test]
    fn a_funding_spent_into_the_other_networks_commitment_type_id_is_a_cooperative_close() {
        let open_hash = [0x7c; 32];
        let open = valid_open(open_hash, 100);
        let mut args = commitment_args(56, None);
        args.push(0x00);
        let close = ScenarioTx::new(
            [0x7d; 32],
            101,
            vec![open.output(0)],
            vec![out(
                499_99999000,
                crate::parser::fiber::COMMITMENT_LOCK_CODE_HASH_TESTNET,
                args,
            )],
        );
        let rows = identical_rows(&[open, close]);
        let (_, channel) = &rows.channels[0];
        assert_eq!(channel.state, FiberChannelState::CooperativelyClosed);
        assert_eq!(channel.commitment_tx_hash, None);
        assert!(rows.by_commitment.is_empty());
    }

    /// The live Fiber funding binary (`fiber-funding-lock.toml`
    /// `version_hash`, one of its three registered binaries), one binary on
    /// both networks.
    const FUNDING_BINARY: &str =
        "0x17b1910fbcfdfc146ee2ed05587f0e862b799d33ca3c8e1c52d18f2f67716e47";

    // ── Plan D1: tracking by cell. Every scenario through both paths. ──

    /// 57-byte commitment args (first-settlement flag 0x00); `seed` sets the
    /// settlement hash, so two cells carry equal or different args.
    fn args57(seed: u8) -> Vec<u8> {
        let mut args = commitment_args(36, None);
        args.extend_from_slice(&[seed; 20]);
        args.push(0x00);
        args
    }

    fn commitment_out(capacity: i64, args: Vec<u8>) -> ScenarioCell {
        out(
            capacity,
            crate::parser::fiber::COMMITMENT_LOCK_CODE_HASH_MAINNET,
            args,
        )
    }

    fn funding_out(capacity: i64, args: Vec<u8>) -> ScenarioCell {
        out(
            capacity,
            crate::parser::fiber::FUNDING_LOCK_CODE_HASH_MAINNET,
            args,
        )
    }

    fn alice_out(capacity: i64) -> ScenarioCell {
        out(capacity, SECP_CODE_HASH, hexv(ALICE_ARGS))
    }

    /// Alice opens a channel from her cell at `alice_from`.
    fn open_from(hash: [u8; 32], block_number: i64, alice_from: [u8; 32]) -> ScenarioTx {
        ScenarioTx::new(
            hash,
            block_number,
            vec![alice_cell(alice_from, 0, 1000_00000000)],
            vec![
                funding_out(500_00000000, vec![0x44; 20]),
                alice_out(499_00000000),
            ],
        )
    }

    fn channel(rows: &FiberRows, funding_tx: [u8; 32], index: u32) -> &FiberChannel {
        let id = keys::encode_fiber_channel_id(&funding_tx, index);
        &rows
            .channels
            .iter()
            .find(|(key, _)| key == &id)
            .unwrap_or_else(|| panic!("no channel 0x{}:{index}", hex::encode(funding_tx)))
            .1
    }

    fn commitment_key(tx_hash: [u8; 32], index: u32) -> Vec<u8> {
        keys::encode_fiber_outpoint(&tx_hash, index)
    }

    /// D1: a splice (funding in + funding out) closes the old channel and
    /// opens the new one; the new funding cell's later spend closes the new
    /// channel. Replaces `test_splice_classifies_as_close_and_new_funding_spend_fails_fast`
    /// (old: the new funding cell was untracked and its spend halted both paths).
    #[test]
    fn splice_closes_the_old_channel_and_opens_the_new_one() {
        let open = open_from([0x81; 32], 100, [0x50; 32]);
        let splice = ScenarioTx::new(
            [0x82; 32],
            101,
            vec![open.output(0), open.output(1)],
            vec![
                funding_out(600_00000000, vec![0x45; 20]),
                alice_out(398_00000000),
            ],
        );
        let spend = ScenarioTx::new(
            [0x83; 32],
            102,
            vec![splice.output(0)],
            vec![alice_out(599_00000000)],
        );
        let rows = identical_rows(&[open, splice, spend]);
        assert_eq!(rows.channels.len(), 2);
        let old = channel(&rows, [0x81; 32], 0);
        assert_eq!(old.state, FiberChannelState::CooperativelyClosed);
        assert_eq!(old.close_tx_hash, Some(vec![0x82; 32]));
        let new = channel(&rows, [0x82; 32], 0);
        assert_eq!(new.state, FiberChannelState::CooperativelyClosed);
        assert_eq!(new.open_block, 101);
        assert_eq!(new.capacity, 600_00000000);
        assert_eq!(new.funding_lock_args, vec![0x45; 20]);
        assert_eq!(new.close_tx_hash, Some(vec![0x83; 32]));
        assert_eq!(
            new.participants,
            vec![alice_cell([0; 32], 0, 0).lock_script_hash()]
        );
    }

    /// D1: every funding output opens a channel (the second was dropped).
    #[test]
    fn two_funding_outputs_open_two_channels() {
        let tx = ScenarioTx::new(
            [0x84; 32],
            100,
            vec![alice_cell([0x50; 32], 0, 1000_00000000)],
            vec![
                funding_out(300_00000000, vec![0x44; 20]),
                funding_out(200_00000000, vec![0x46; 20]),
                alice_out(499_00000000),
            ],
        );
        let rows = identical_rows(std::slice::from_ref(&tx));
        assert_eq!(rows.channels.len(), 2);
        assert_eq!(channel(&rows, [0x84; 32], 0).capacity, 300_00000000);
        let second = channel(&rows, [0x84; 32], 1);
        assert_eq!(second.state, FiberChannelState::Open);
        assert_eq!(second.capacity, 200_00000000);
        assert_eq!(second.funding_lock_args, vec![0x46; 20]);
    }

    /// e2: every funding input closes its channel (the second stayed open).
    #[test]
    fn two_funding_inputs_close_two_channels() {
        let open_a = open_from([0x85; 32], 100, [0x50; 32]);
        let open_b = open_from([0x86; 32], 101, [0x51; 32]);
        let close = ScenarioTx::new(
            [0x87; 32],
            102,
            vec![open_a.output(0), open_b.output(0)],
            vec![alice_out(999_00000000)],
        );
        let rows = identical_rows(&[open_a, open_b, close]);
        for funding in [[0x85; 32], [0x86; 32]] {
            let channel = channel(&rows, funding, 0);
            assert_eq!(channel.state, FiberChannelState::CooperativelyClosed);
            assert_eq!(channel.close_tx_hash, Some(vec![0x87; 32]));
        }
    }

    /// D1: a commitment cell created with no tracked Fiber input is an
    /// ordinary cell, and so is its spend (which used to halt both paths:
    /// "missing channel by commitment" / "no indexed open"). Replaces
    /// `test_settlement_unknown_channel_fails_fast` /
    /// `test_commitment_revocation_unknown_channel_fails_fast` (N2 a).
    #[test]
    fn a_commitment_cell_out_of_nowhere_and_its_spend_are_ordinary() {
        let create = ScenarioTx::new(
            [0x88; 32],
            100,
            vec![alice_cell([0x50; 32], 0, 1000_00000000)],
            vec![
                commitment_out(500_00000000, args57(1)),
                alice_out(499_00000000),
            ],
        );
        let revoke = ScenarioTx::new(
            [0x89; 32],
            101,
            vec![create.output(0)],
            vec![commitment_out(499_00000000, args57(2))],
        );
        let settle = ScenarioTx::new(
            [0x8f; 32],
            102,
            vec![revoke.output(0)],
            vec![alice_out(498_00000000)],
        );
        let rows = identical_rows(&[create, revoke, settle]);
        assert!(rows.channels.is_empty(), "{:?}", rows.channels);
        assert!(rows.by_commitment.is_empty());
    }

    /// D1 (N2 c): an untracked commitment input plus a funding output is an
    /// open (it used to halt bulk with "has no non-fiber participants"). A
    /// commitment-role cell is never a participant, tracked or not, so the
    /// channel has none.
    #[test]
    fn untracked_commitment_in_and_funding_out_opens_a_channel() {
        let create = ScenarioTx::new(
            [0x8a; 32],
            100,
            vec![alice_cell([0x50; 32], 0, 1000_00000000)],
            vec![
                commitment_out(500_00000000, args57(2)),
                alice_out(499_00000000),
            ],
        );
        let open = ScenarioTx::new(
            [0x8b; 32],
            101,
            vec![create.output(0)],
            vec![funding_out(499_00000000, vec![0x44; 20])],
        );
        let rows = identical_rows(&[create, open]);
        assert_eq!(rows.channels.len(), 1);
        let channel = channel(&rows, [0x8b; 32], 0);
        assert_eq!(channel.state, FiberChannelState::Open);
        assert!(
            channel.participants.is_empty(),
            "{:?}",
            channel.participants
        );
        assert!(rows.by_commitment.is_empty());
    }

    /// D1: a tracked commitment spent into a funding output settles its
    /// channel and opens a new one (the old model saw only the open).
    #[test]
    fn tracked_commitment_in_and_funding_out_settles_and_opens() {
        let open = open_from([0x8c; 32], 100, [0x50; 32]);
        let force = ScenarioTx::new(
            [0x8d; 32],
            101,
            vec![open.output(0)],
            vec![commitment_out(499_99999000, args57(3))],
        );
        let reopen = ScenarioTx::new(
            [0x8e; 32],
            102,
            vec![force.output(0), open.output(1)],
            vec![
                funding_out(700_00000000, vec![0x47; 20]),
                alice_out(298_00000000),
            ],
        );
        let rows = identical_rows(&[open, force, reopen]);
        let old = channel(&rows, [0x8c; 32], 0);
        assert_eq!(old.state, FiberChannelState::Settled);
        assert_eq!(old.settlement_tx_hash, Some(vec![0x8e; 32]));
        assert_eq!(old.commitment_tx_hash, Some(vec![0x8d; 32]));
        let new = channel(&rows, [0x8e; 32], 0);
        assert_eq!(new.state, FiberChannelState::Open);
        assert_eq!(
            new.participants,
            vec![alice_cell([0; 32], 0, 0).lock_script_hash()]
        );
        assert_eq!(
            rows.by_commitment,
            vec![(
                commitment_key([0x8d; 32], 0),
                keys::encode_fiber_channel_id(&[0x8c; 32], 0)
            )]
        );
    }

    /// e1: two channels force closed into commitment cells with equal args
    /// are two tracked cells (the args-hash key collided: "duplicate
    /// commitment mapping" halted both paths).
    #[test]
    fn two_channels_force_closed_into_equal_commitment_args() {
        let open_a = open_from([0x90; 32], 100, [0x50; 32]);
        let open_b = open_from([0x91; 32], 101, [0x51; 32]);
        let force_a = ScenarioTx::new(
            [0x92; 32],
            102,
            vec![open_a.output(0)],
            vec![commitment_out(499_99999000, args57(4))],
        );
        let force_b = ScenarioTx::new(
            [0x93; 32],
            103,
            vec![open_b.output(0)],
            vec![commitment_out(499_99999000, args57(4))],
        );
        let rows = identical_rows(&[open_a, open_b, force_a, force_b]);
        for funding in [[0x90; 32], [0x91; 32]] {
            assert_eq!(
                channel(&rows, funding, 0).state,
                FiberChannelState::ForceClosed
            );
        }
        let mut expected = vec![
            (
                commitment_key([0x92; 32], 0),
                keys::encode_fiber_channel_id(&[0x90; 32], 0),
            ),
            (
                commitment_key([0x93; 32], 0),
                keys::encode_fiber_channel_id(&[0x91; 32], 0),
            ),
        ];
        expected.sort();
        assert_eq!(rows.by_commitment, expected);
    }

    /// e3: after a channel settled, a second commitment cell with the args of
    /// its last commitment is an untracked, ordinary cell; its spend changes
    /// nothing (the args-hash index still mapped those args to the settled
    /// channel: "expected force-closed channel" halted both paths).
    #[test]
    fn a_second_commitment_cell_with_settled_args_is_ordinary() {
        let open = open_from([0x94; 32], 100, [0x50; 32]);
        let force = ScenarioTx::new(
            [0x95; 32],
            101,
            vec![open.output(0)],
            vec![commitment_out(499_99999000, args57(5))],
        );
        let settle = ScenarioTx::new(
            [0x96; 32],
            102,
            vec![force.output(0)],
            vec![alice_out(499_99998000)],
        );
        let copy = ScenarioTx::new(
            [0x97; 32],
            103,
            vec![alice_cell([0x51; 32], 0, 1000_00000000)],
            vec![
                commitment_out(500_00000000, args57(5)),
                alice_out(499_00000000),
            ],
        );
        let spend_copy = ScenarioTx::new(
            [0x98; 32],
            104,
            vec![copy.output(0)],
            vec![alice_out(499_99999000)],
        );
        let rows = identical_rows(&[open, force, settle, copy, spend_copy]);
        let channel = channel(&rows, [0x94; 32], 0);
        assert_eq!(channel.state, FiberChannelState::Settled);
        assert_eq!(channel.settlement_tx_hash, Some(vec![0x96; 32]));
        assert_eq!(
            rows.by_commitment,
            vec![(
                commitment_key([0x95; 32], 0),
                keys::encode_fiber_channel_id(&[0x94; 32], 0)
            )]
        );
    }

    /// The force close of channel 0x99…:0 into TWO commitment-lock outputs: the
    /// lock checks a successor at output 0 only, so the channel has one
    /// commitment cell at a time; output 1 is an ordinary cell.
    fn force_close_into_two_commitment_outputs() -> (ScenarioTx, ScenarioTx) {
        let open = open_from([0x99; 32], 100, [0x50; 32]);
        let force = ScenarioTx::new(
            [0x9a; 32],
            101,
            vec![open.output(0)],
            vec![
                commitment_out(300_00000000, args57(6)),
                commitment_out(199_99999000, args57(7)),
            ],
        );
        (open, force)
    }

    fn spend_into_alice(hash: [u8; 32], block_number: i64, cell: ScenarioCell) -> ScenarioTx {
        let capacity = cell.capacity - 1000;
        ScenarioTx::new(hash, block_number, vec![cell], vec![alice_out(capacity)])
    }

    /// Plan rvom R1 (replaces `a_channel_settles_when_its_last_commitment_cell_is_spent`):
    /// a force close into two commitment outputs tracks the first only.
    /// Spending the second (ordinary) changes nothing; spending the first
    /// settles the channel.
    #[test]
    fn a_force_close_tracks_only_its_first_commitment_output() {
        let (open, force) = force_close_into_two_commitment_outputs();
        let spend_ordinary = spend_into_alice([0x9b; 32], 102, force.output(1));
        let rows = identical_rows(&[open, force, spend_ordinary]);
        let waiting = channel(&rows, [0x99; 32], 0);
        assert_eq!(waiting.state, FiberChannelState::ForceClosed);
        assert_eq!(waiting.commitment_tx_hash, Some(vec![0x9a; 32]));
        assert_eq!(waiting.commitment_output_index, Some(0));
        let channel_id = keys::encode_fiber_channel_id(&[0x99; 32], 0);
        assert_eq!(
            rows.by_commitment,
            vec![(commitment_key([0x9a; 32], 0), channel_id.clone())]
        );

        let (open, force) = force_close_into_two_commitment_outputs();
        let spend_ordinary = spend_into_alice([0x9b; 32], 102, force.output(1));
        let settle = spend_into_alice([0x9c; 32], 103, force.output(0));
        let rows = identical_rows(&[open, force, spend_ordinary, settle]);
        let settled = channel(&rows, [0x99; 32], 0);
        assert_eq!(settled.state, FiberChannelState::Settled);
        assert_eq!(settled.settlement_tx_hash, Some(vec![0x9c; 32]));
        assert_eq!(
            rows.by_commitment,
            vec![(commitment_key([0x9a; 32], 0), channel_id)]
        );
    }

    /// Plan rvom R1: spending the tracked commitment first settles the
    /// channel at once; the ordinary second output's later spend changes
    /// nothing.
    #[test]
    fn spending_the_tracked_commitment_first_settles_at_once() {
        let (open, force) = force_close_into_two_commitment_outputs();
        let settle = spend_into_alice([0x9c; 32], 102, force.output(0));
        let spend_ordinary = spend_into_alice([0x9d; 32], 103, force.output(1));
        let rows = identical_rows(&[open, force, settle, spend_ordinary]);
        let settled = channel(&rows, [0x99; 32], 0);
        assert_eq!(settled.state, FiberChannelState::Settled);
        assert_eq!(settled.settlement_tx_hash, Some(vec![0x9c; 32]));
        assert_eq!(settled.settlement_block, Some(102));
        assert_eq!(settled.commitment_tx_hash, Some(vec![0x9a; 32]));
        assert_eq!(rows.by_commitment.len(), 1);
    }

    /// Plan rvom R1: two funding cells spent into ONE commitment output: the
    /// first funding input is the transaction's first tracked Fiber input, so
    /// its channel is force closed and owns the output; the second channel
    /// closes cooperatively.
    #[test]
    fn two_funding_inputs_into_one_commitment_output_force_close_only_the_first() {
        let open_a = open_from([0x85; 32], 100, [0x50; 32]);
        let open_b = open_from([0x86; 32], 101, [0x51; 32]);
        let close = ScenarioTx::new(
            [0x87; 32],
            102,
            vec![open_a.output(0), open_b.output(0)],
            vec![commitment_out(999_00000000, args57(8))],
        );
        let rows = identical_rows(&[open_a, open_b, close]);
        let first = channel(&rows, [0x85; 32], 0);
        assert_eq!(first.state, FiberChannelState::ForceClosed);
        assert_eq!(first.commitment_tx_hash, Some(vec![0x87; 32]));
        assert_eq!(first.commitment_output_index, Some(0));
        let second = channel(&rows, [0x86; 32], 0);
        assert_eq!(second.state, FiberChannelState::CooperativelyClosed);
        assert_eq!(second.close_tx_hash, Some(vec![0x87; 32]));
        assert_eq!(second.commitment_tx_hash, None);
        assert_eq!(
            rows.by_commitment,
            vec![(
                commitment_key([0x87; 32], 0),
                keys::encode_fiber_channel_id(&[0x85; 32], 0)
            )]
        );
    }

    /// Real mainnet channel 0xe1a939e4… on the 0.7.0 commitment lock (58-byte
    /// v1 args, features byte 0x01), from node `get_transaction` responses
    /// captured 2026-11-10: open 0xc4693771… (block 20967540) → force close
    /// 0x263875f6… (20967551) → partial settlements deriving new commitment
    /// cells 0xed1fbf13… (20967931) and 0x255f83e7… (20967938) → final
    /// settlement 0x37bcfbd7… (20967943). Both paths must write the row the
    /// mainnet API serves for this channel.
    #[test]
    fn live_and_bulk_rows_identical_for_58_byte_v1_mainnet_vector() {
        const FUNDING_ARGS: &str = "0x5c494edc86cce3a4d5692364453193e6ed9c6954";
        const SECP_A: &str = "0x7f0a30a2da9ee266d6f901daa52605d855c04449";
        const SECP_B: &str = "0xe2d5f53fcb8fde1a17cc8f81bde5ef9a92bcf7fc";
        const COMMITMENT_FORCE_CLOSE: &str = "0x5c494edc86cce3a4d5692364453193e6ed9c695401000000000100a000000000000000023a019230a18033cd86431f5a8bd0188974a094710001";
        const COMMITMENT_ED1F: &str = "0x5c494edc86cce3a4d5692364453193e6ed9c695401000000000100a000000000000000023430dc58c3d22031b35419c4ec79e5996f2e24db0101";
        const COMMITMENT_255F: &str = "0x5c494edc86cce3a4d5692364453193e6ed9c695401000000000100a00000000000000002f4bb16e4d4b49bb983db6d5ec191cd860c06712b0101";
        let commitment = crate::parser::fiber::COMMITMENT_LOCK_CODE_HASH_MAINNET;
        let open_hash = hex32("0xc46937718fdb92ad66feb99c64b676aa220ea896477d1a3a5dc14ddf17b6bfb9");
        let close_hash =
            hex32("0x263875f6184c3de6a09bd1457f4a40c123fb768c576a5fcd1d82dc0c8488a4b6");
        let ed1f_hash = hex32("0xed1fbf13dc59cf255e9b6728e45a96dce3aaeacab98d893c7b9ba2437d527abd");
        let c255f_hash =
            hex32("0x255f83e718cd6ab33be6a7a2581a82632853fc2fe89b75283815042d85f37fe9");
        let settle_hash =
            hex32("0x37bcfbd70d84f39b5c8f0bfe0744cb91477f5a75317119b9d00e590459def47f");
        for args in [COMMITMENT_FORCE_CLOSE, COMMITMENT_ED1F, COMMITMENT_255F] {
            assert_eq!(hexv(args).len(), 58);
        }

        let mut open = ScenarioTx::new(
            open_hash,
            20967540,
            vec![
                ScenarioCell::new(
                    hex32("0xee1d07e6a6e1e7aa4b1c5e2d2e1a6a12c030f3e2f35e26c9921d03b1741c17b3"),
                    0,
                    49_999_999_456,
                    SECP_CODE_HASH,
                    hexv(SECP_A),
                ),
                ScenarioCell::new(
                    hex32("0xfd1ff084b679a6dcf71b115c5744d62c2419c5ae9d4cb8a4c54855fad81d362d"),
                    1,
                    30_300_001_849,
                    SECP_CODE_HASH,
                    hexv(SECP_B),
                ),
            ],
            vec![
                out(
                    35_000_000_000,
                    crate::parser::fiber::FUNDING_LOCK_CODE_HASH_MAINNET,
                    hexv(FUNDING_ARGS),
                ),
                out(24_999_998_992, SECP_CODE_HASH, hexv(SECP_A)),
                out(20_300_001_603, SECP_CODE_HASH, hexv(SECP_B)),
            ],
        );
        open.timestamp_ms = 1_794_219_736_030;
        let mut close = ScenarioTx::new(
            close_hash,
            20967551,
            vec![open.output(0)],
            vec![out(
                34_999_999_543,
                commitment,
                hexv(COMMITMENT_FORCE_CLOSE),
            )],
        );
        close.timestamp_ms = 1_794_219_855_039;
        let ed1f = ScenarioTx::new(
            ed1f_hash,
            20967931,
            vec![
                close.output(0),
                ScenarioCell::new(
                    hex32("0x84a6a8dd2e7cb5d76c7f9061951fadfb336a5de07e1d9f2fa56c34f2dbb39d5f"),
                    2,
                    49_999_967_954,
                    SECP_CODE_HASH,
                    hexv(SECP_B),
                ),
            ],
            vec![
                out(33_999_999_543, commitment, hexv(COMMITMENT_ED1F)),
                out(50_999_967_040, SECP_CODE_HASH, hexv(SECP_B)),
            ],
        );
        let c255f = ScenarioTx::new(
            c255f_hash,
            20967938,
            vec![
                ed1f.output(0),
                ScenarioCell::new(
                    hex32("0x00e9735c26998020df1e0a8272f2801c8b446880e329f744f550c10c874e6f6d"),
                    0,
                    49_999_999_456,
                    SECP_CODE_HASH,
                    hexv(SECP_A),
                ),
            ],
            vec![
                out(9_999_999_543, commitment, hexv(COMMITMENT_255F)),
                out(73_999_998_671, SECP_CODE_HASH, hexv(SECP_A)),
            ],
        );
        let mut settle = ScenarioTx::new(
            settle_hash,
            20967943,
            vec![c255f.output(0), open.output(2)],
            vec![out(30_300_000_508, SECP_CODE_HASH, hexv(SECP_B))],
        );
        settle.timestamp_ms = 1_794_225_002_832;

        let rows = identical_rows(&[open, close, ed1f, c255f, settle]);
        let channel_id = keys::encode_fiber_channel_id(&open_hash, 0);
        // The mainnet API's record of this channel (captured 2026-11-10).
        let expected = FiberChannel {
            funding_tx_hash: open_hash.to_vec(),
            funding_output_index: 0,
            state: FiberChannelState::Settled,
            capacity: 35_000_000_000,
            udt_type_hash: None,
            udt_amount: None,
            open_block: 20967540,
            open_timestamp: 1_794_219_736_030,
            close_tx_hash: Some(close_hash.to_vec()),
            close_block: Some(20967551),
            close_timestamp: Some(1_794_219_855_039),
            commitment_tx_hash: Some(c255f_hash.to_vec()),
            commitment_output_index: Some(0),
            delay_epoch: Some(11_529_216_145_580_097_537),
            settlement_tx_hash: Some(settle_hash.to_vec()),
            settlement_block: Some(20967943),
            settlement_timestamp: Some(1_794_225_002_832),
            participants: vec![
                hexv("0x9a040b1fa0257fb0abe427dcec79441e4dc277a6eed602a290b75acaa2d059e2"),
                hexv("0xc281bed43192de71ffdc38397919cfc4623463bb3e75e3a6a10aa96e90d1502a"),
            ],
            funding_lock_args: hexv(FUNDING_ARGS),
        };
        assert_eq!(rows.channels, vec![(channel_id.clone(), expected)]);
        // Plan D1: every commitment cell the channel tracked keeps its row,
        // keyed by its out point (was: only the last one, by `blake2b(args)`).
        let mut tracked = vec![
            (
                keys::encode_fiber_outpoint(&close_hash, 0),
                channel_id.clone(),
            ),
            (
                keys::encode_fiber_outpoint(&ed1f_hash, 0),
                channel_id.clone(),
            ),
            (keys::encode_fiber_outpoint(&c255f_hash, 0), channel_id),
        ];
        tracked.sort();
        assert_eq!(rows.by_commitment, tracked);
    }

    // ── The one-event classifier's cases, now as `resolve` outcomes ──

    const PUBKEY: [u8; 20] = [0x44; 20];

    fn args57_static() -> &'static [u8] {
        static ARGS: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        ARGS.get_or_init(|| args57(9))
    }

    /// A shape with one cell of each role flagged: funding in (0xA0:0),
    /// funding out (index 0), commitment in (0xC0:0), commitment out (1).
    fn flag_shape(
        funding_in: bool,
        funding_out: bool,
        commitment_in: bool,
        commitment_out: bool,
    ) -> FiberTxShape<'static> {
        use crate::db::writer::fiber_tx::{FiberInput, FundingOutput};
        use crate::parser::fiber::{parse_commitment_lock_args, CommitmentLock, FundingLockArgs};
        let lock = CommitmentLock::Args(parse_commitment_lock_args(args57_static()).unwrap());
        let mut shape = FiberTxShape::new([0x01; 32]);
        if funding_in {
            shape.inputs.push(FiberInput::Funding {
                cell: FiberInputCell {
                    out_point: FiberOutPoint::new([0xA0; 32], 0),
                    lock_args: &PUBKEY,
                    capacity: 100,
                },
                args: FundingLockArgs {
                    pubkey_hash: &PUBKEY,
                },
            });
        }
        if commitment_in {
            shape.inputs.push(FiberInput::Commitment {
                cell: FiberInputCell {
                    out_point: FiberOutPoint::new([0xC0; 32], 0),
                    lock_args: args57_static(),
                    capacity: 100,
                },
                lock,
            });
        }
        if funding_out {
            shape.funding_outputs.push(FundingOutput {
                index: 0,
                capacity: 100,
                args: FundingLockArgs {
                    pubkey_hash: &PUBKEY,
                },
                udt: None,
            });
        }
        if commitment_out {
            shape.commitment_outputs.push(CommitmentOutput {
                index: 1,
                lock_args: args57_static(),
                lock,
            });
        }
        shape
    }

    /// The commitment cell 0xC0:0 is tracked by the channel of 0xB0:0.
    fn resolve_flags<'s>(
        shape: &'s FiberTxShape<'static>,
    ) -> crate::db::writer::fiber_tx::FiberTransitions<'s, 'static> {
        crate::db::writer::fiber_tx::resolve(shape, |commitment| {
            Ok((commitment == &FiberOutPoint::new([0xC0; 32], 0))
                .then(|| FiberOutPoint::new([0xB0; 32], 0).channel_id()))
        })
        .unwrap()
    }

    #[test]
    fn classify_event_channel_open() {
        let shape = flag_shape(false, true, false, false);
        let transitions = resolve_flags(&shape);
        assert_eq!(transitions.opens.len(), 1);
        assert!(transitions.closes.is_empty() && transitions.commitment_spends.is_empty());
    }

    #[test]
    fn classify_event_channel_close() {
        let shape = flag_shape(true, false, false, false);
        let transitions = resolve_flags(&shape);
        assert_eq!(transitions.closes.len(), 1);
        assert_eq!(
            transitions.closes[0].kind,
            crate::db::writer::fiber_tx::CloseKind::Cooperative
        );
        assert!(transitions.opens.is_empty());
    }

    #[test]
    fn classify_event_force_close() {
        let shape = flag_shape(true, false, false, true);
        let transitions = resolve_flags(&shape);
        assert_eq!(transitions.closes.len(), 1);
        assert_eq!(
            transitions.closes[0].kind,
            crate::db::writer::fiber_tx::CloseKind::Force
        );
        let tracked = transitions.tracked_commitment.as_ref().unwrap();
        assert_eq!(
            tracked.channel_id,
            FiberOutPoint::new([0xA0; 32], 0).channel_id()
        );
    }

    #[test]
    fn classify_event_settlement() {
        let shape = flag_shape(false, false, true, false);
        let transitions = resolve_flags(&shape);
        assert_eq!(transitions.commitment_spends.len(), 1);
        assert_eq!(
            transitions.commitment_spends[0].outcome,
            crate::db::writer::fiber_tx::SpendOutcome::Settles
        );
        assert!(transitions.tracked_commitment.is_none());
        assert!(transitions.closes.is_empty() && transitions.opens.is_empty());
    }

    #[test]
    fn classify_event_commitment_revocation() {
        let shape = flag_shape(false, false, true, true);
        let transitions = resolve_flags(&shape);
        let channel = FiberOutPoint::new([0xB0; 32], 0).channel_id();
        assert_eq!(transitions.commitment_spends.len(), 1);
        assert_eq!(transitions.commitment_spends[0].channel_id, channel);
        assert_eq!(
            transitions.commitment_spends[0].outcome,
            crate::db::writer::fiber_tx::SpendOutcome::Rotates
        );
        assert_eq!(
            transitions.tracked_commitment.as_ref().unwrap().channel_id,
            channel
        );
    }

    /// Funding input + tracked commitment input + commitment output: the
    /// funding input is the first tracked Fiber input, so its channel is force
    /// closed and owns the output, as before; plan D1 now also handles the
    /// tracked commitment input (the old classifier dropped it): it is not
    /// the first, so its channel settles (plan rvom R1).
    #[test]
    fn classify_event_force_close_takes_priority_over_revocation() {
        let shape = flag_shape(true, false, true, true);
        let transitions = resolve_flags(&shape);
        assert_eq!(transitions.closes.len(), 1);
        assert_eq!(
            transitions.closes[0].kind,
            crate::db::writer::fiber_tx::CloseKind::Force
        );
        assert_eq!(
            transitions.tracked_commitment.as_ref().unwrap().channel_id,
            FiberOutPoint::new([0xA0; 32], 0).channel_id()
        );
        assert_eq!(transitions.commitment_spends.len(), 1);
        assert_eq!(
            transitions.commitment_spends[0].channel_id,
            FiberOutPoint::new([0xB0; 32], 0).channel_id()
        );
        assert_eq!(
            transitions.commitment_spends[0].outcome,
            crate::db::writer::fiber_tx::SpendOutcome::Settles
        );
    }

    #[test]
    fn classify_event_none_when_no_fiber_cells() {
        let shape = flag_shape(false, false, false, false);
        assert!(!shape.has_fiber_cells());
        assert!(resolve_flags(&shape).is_empty());
    }

    fn open_channel_row(tx_hash: [u8; 32]) -> FiberChannel {
        FiberChannel {
            funding_tx_hash: tx_hash.to_vec(),
            funding_output_index: 0,
            state: FiberChannelState::Open,
            capacity: 100_00000000,
            udt_type_hash: None,
            udt_amount: None,
            open_block: 100,
            open_timestamp: 1000,
            close_tx_hash: None,
            close_block: None,
            close_timestamp: None,
            commitment_tx_hash: None,
            commitment_output_index: None,
            delay_epoch: None,
            settlement_tx_hash: None,
            settlement_block: None,
            settlement_timestamp: None,
            participants: vec![vec![0x11; 32]],
            funding_lock_args: vec![0xbb; 20],
        }
    }

    #[test]
    fn channel_open_stores_state() {
        let mut owner = FiberOwner::new(Network::Mainnet);
        let tx_hash = [0xaa; 32];
        let channel_id = keys::encode_fiber_channel_id(&tx_hash, 0);

        owner
            .channels
            .insert(channel_id.clone(), open_channel_row(tx_hash));

        assert_eq!(owner.channels.len(), 1);
        assert_eq!(
            owner.channels[channel_id.as_slice()].state,
            FiberChannelState::Open
        );
    }

    /// Two channels opened with the same funding args; spending the first
    /// funding cell closes the first channel only (identity is the out point).
    #[test]
    fn reused_funding_args_close_by_consumed_outpoint() {
        let first = open_from([0x10; 32], 100, [0x50; 32]);
        let second = open_from([0x11; 32], 101, [0x51; 32]);
        let close = ScenarioTx::new(
            [0x20; 32],
            102,
            vec![first.output(0)],
            vec![alice_out(499_99999000)],
        );
        let rows = identical_rows(&[first, second, close]);
        assert_eq!(
            channel(&rows, [0x10; 32], 0).state,
            FiberChannelState::CooperativelyClosed
        );
        assert_eq!(channel(&rows, [0x11; 32], 0).state, FiberChannelState::Open);
    }

    #[test]
    fn estimated_bytes_increases_with_channels() {
        let mut owner = FiberOwner::new(Network::Mainnet);
        let empty_bytes = owner.estimated_bytes();

        owner
            .channels
            .insert(vec![0xaa; 36], open_channel_row([0xaa; 32]));

        assert!(owner.estimated_bytes() > empty_bytes);
    }

    /// BULK_SYNC rule 9: the commitment index is part of the reducer's
    /// retained bytes.
    #[test]
    fn estimated_bytes_counts_the_commitment_index() {
        let mut owner = FiberOwner::new(Network::Mainnet);
        let empty_bytes = owner.estimated_bytes();
        owner.put_commitment_channel(&FiberOutPoint::new([0xc1; 32], 0), &[0xaa; 32]);
        assert!(owner.estimated_bytes() > empty_bytes);
    }

    /// A rotation tracks the new commitment cell. Plan D1: the spent cell
    /// keeps its row (old: its args-hash row was removed).
    #[test]
    fn commitment_revocation_rotates_hash() {
        let open = open_from([0xaa; 32], 100, [0x50; 32]);
        let force = ScenarioTx::new(
            [0xdd; 32],
            101,
            vec![open.output(0)],
            vec![commitment_out(499_99999000, args57(0xc1))],
        );
        let rotate = ScenarioTx::new(
            [0xde; 32],
            102,
            vec![force.output(0), open.output(1)],
            vec![
                commitment_out(499_99999000, args57(0xee)),
                alice_out(498_00000000),
            ],
        );
        let rows = identical_rows(&[open, force, rotate]);
        let channel_id = keys::encode_fiber_channel_id(&[0xaa; 32], 0);

        // Channel state stays ForceClosed, with one commitment in flight.
        let channel = channel(&rows, [0xaa; 32], 0);
        assert_eq!(channel.state, FiberChannelState::ForceClosed);
        assert_eq!(channel.commitment_tx_hash, Some(vec![0xde; 32]));

        // Both commitment cells map to the channel.
        assert_eq!(
            rows.by_commitment,
            vec![
                (commitment_key([0xdd; 32], 0), channel_id.clone()),
                (commitment_key([0xde; 32], 0), channel_id),
            ]
        );
    }

    /// Several rotations, then a settlement: the channel settles when its last
    /// commitment cell is spent. Plan D1: every rotated-out cell keeps its row
    /// (old: only v3's args-hash row remained).
    #[test]
    fn commitment_revocation_chain_then_settlement() {
        let open = open_from([0xaa; 32], 100, [0x50; 32]);
        let force = ScenarioTx::new(
            [0xd1; 32],
            101,
            vec![open.output(0)],
            vec![commitment_out(499_99999000, args57(0xc1))],
        );
        let rotate_v2 = ScenarioTx::new(
            [0xd2; 32],
            102,
            vec![force.output(0)],
            vec![commitment_out(499_99998000, args57(0xc2))],
        );
        let rotate_v3 = ScenarioTx::new(
            [0xd3; 32],
            103,
            vec![rotate_v2.output(0)],
            vec![commitment_out(499_99997000, args57(0xc3))],
        );
        let settle = ScenarioTx::new(
            [0xd4; 32],
            104,
            vec![rotate_v3.output(0)],
            vec![alice_out(499_99996000)],
        );
        let before_settle = identical_rows(&[
            open_from([0xaa; 32], 100, [0x50; 32]),
            ScenarioTx::new(
                [0xd1; 32],
                101,
                vec![force.inputs[0].clone()],
                force.outputs.clone(),
            ),
            ScenarioTx::new(
                [0xd2; 32],
                102,
                vec![force.output(0)],
                rotate_v2.outputs.clone(),
            ),
            ScenarioTx::new(
                [0xd3; 32],
                103,
                vec![rotate_v2.output(0)],
                rotate_v3.outputs.clone(),
            ),
        ]);
        // Channel should still be ForceClosed
        assert_eq!(
            channel(&before_settle, [0xaa; 32], 0).state,
            FiberChannelState::ForceClosed
        );

        let rows = identical_rows(&[open, force, rotate_v2, rotate_v3, settle]);
        let channel_id = keys::encode_fiber_channel_id(&[0xaa; 32], 0);
        let settled = channel(&rows, [0xaa; 32], 0);
        assert_eq!(settled.state, FiberChannelState::Settled);
        assert_eq!(settled.settlement_tx_hash, Some(vec![0xd4; 32]));
        assert_eq!(
            rows.by_commitment,
            [[0xd1; 32], [0xd2; 32], [0xd3; 32]]
                .into_iter()
                .map(|tx| (commitment_key(tx, 0), channel_id.clone()))
                .collect::<Vec<_>>()
        );
    }
}
