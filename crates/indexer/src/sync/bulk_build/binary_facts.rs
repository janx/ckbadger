//! Binary-native CKB block facts extractor: the one facts builder of the bulk
//! sync.
//!
//! Reads `ckb_types::core::BlockView` directly into `FactsArena` structs, with
//! no hex string roundtrip. The bulk test seams run it too: there is no second
//! builder.
//!
//! A test's JSON-RPC fixture block reaches it through one converter,
//! [`raw_block_from_rpc`], which reads the block as the node's molecule block.
//! The converter has two callers: the runtime's `apply_seam_blocks`, for the
//! seams that run the whole production batch, and
//! [`build_bulk_facts_arena_from_rpc_blocks`], for the seams and unit tests
//! that want the facts alone. Neither calls the other. A rule about what a
//! fixture block may be therefore belongs in the converter, the one point
//! every such block passes.

use crate::parser::registry::Network;
use anyhow::{anyhow, Result};
use ckb_types::prelude::*;

use crate::parser::cell::ParsedCell;
use crate::parser::dao::{DaoParser, DaoPhase};
use crate::parser::did_ckb::DidCkbParser;
use crate::parser::dotbit::DotbitWitnessBundle;
use crate::parser::registry::{ProtocolScript, PROTOCOL_REGISTRY};
use crate::parser::script::ScriptParser;
use crate::parser::udt::{UdtParser, UdtStandard};
use crate::sync::dao_helpers::occupied_capacity_shannons_i64;

use super::facts::{
    BlockFacts, CellFacts, CellSemanticTag, DaoCellState, OutPointKey, ProtocolFactsSource, TxFacts,
};
use super::interner::IdentityInterner;

use crate::sync::helpers::checked_usize_to_i16;

// ---------------------------------------------------------------------------
// Timing breakdown
// ---------------------------------------------------------------------------

/// Per-batch timing breakdown for the Facts phase.
/// Returned alongside `FactsArena` to decompose `facts_ms` into parallel vs serial components.
#[derive(Debug, Default, Clone)]
pub(crate) struct FactsTimingBreakdown {
    /// Wall-clock time of the rayon par_iter phase (ms).
    pub par_iter_ms: f64,
    /// Wall-clock time of the serial arena merge phase (ms).
    pub merge_ms: f64,
    /// Sum of per-block parse times across all rayon threads (ms).
    /// `serial_equivalent_ms / par_iter_ms` = actual speedup ratio.
    pub serial_equivalent_ms: f64,
    /// Number of `intern_bytes` calls that took the Mutex slow path.
    pub intern_slow_path_count: u64,
    /// Total number of `intern_bytes` calls.
    pub intern_total_count: u64,
    /// Total cells parsed in this batch.
    pub cell_count: u64,
}

// ---------------------------------------------------------------------------
// Public container
// ---------------------------------------------------------------------------

/// A CKB block read directly from the node's RocksDB (molecule types),
/// paired with optional per-tx cycle counts.
pub(crate) struct RawCkbBlock {
    pub block: ckb_types::core::BlockView,
    pub cycles: Vec<Option<u64>>,
}

// ---------------------------------------------------------------------------
// Main entry point
// ---------------------------------------------------------------------------

/// Parse a binary `RawCkbBlock` into its `(BlockFacts, Vec<TxFacts>, Vec<CellFacts>)`
/// triple.
///
/// Output ranges start at 0 and are remapped by the caller.
///
/// `network` is the network the indexer serves (`Config::network`): the
/// one read of a protocol cell names the network's `.cell` namespace by it.
pub(crate) fn parse_block_to_facts(
    raw: &RawCkbBlock,
    interner: &IdentityInterner,
    network: Network,
) -> Result<(BlockFacts, Vec<TxFacts>, Vec<CellFacts>)> {
    let header = raw.block.header();

    // -- Block-level fields --------------------------------------------------

    // core::HeaderView provides unpacked accessors directly (no .raw() needed).
    let block_number_u64: u64 = header.number();
    let block_number = i64::try_from(block_number_u64).map_err(|_| {
        anyhow!(
            "binary facts block number exceeds i64 range: {}",
            block_number_u64
        )
    })?;

    let block_hash: [u8; 32] = header.hash().unpack();

    let timestamp_ms_u64: u64 = header.timestamp();
    let timestamp_ms = i64::try_from(timestamp_ms_u64).map_err(|_| {
        anyhow!(
            "binary facts timestamp exceeds i64 range: block={} ts={}",
            block_number,
            timestamp_ms_u64
        )
    })?;

    let epoch = header.epoch();
    let epoch_number = i64::try_from(epoch.number()).map_err(|_| {
        anyhow!(
            "binary facts epoch number exceeds i64 range: block={} epoch={}",
            block_number,
            epoch.number()
        )
    })?;
    let epoch_index = i32::try_from(epoch.index()).map_err(|_| {
        anyhow!(
            "binary facts epoch index exceeds i32 range: block={} index={}",
            block_number,
            epoch.index()
        )
    })?;
    let epoch_length = i32::try_from(epoch.length()).map_err(|_| {
        anyhow!(
            "binary facts epoch length exceeds i32 range: block={} length={}",
            block_number,
            epoch.length()
        )
    })?;

    let dao: [u8; 32] = header.dao().unpack();
    let compact_target: u32 = header.compact_target();
    let uncles_count = i32::try_from(raw.block.uncle_hashes().len()).map_err(|_| {
        anyhow!(
            "binary facts uncles count exceeds i32 range: block={} uncles={}",
            block_number,
            raw.block.uncle_hashes().len()
        )
    })?;
    let proposals_len = raw.block.data().proposals().len();
    let proposals_count = i32::try_from(proposals_len).map_err(|_| {
        anyhow!(
            "binary facts proposals count exceeds i32 range: block={} proposals={}",
            block_number,
            proposals_len
        )
    })?;

    // Miner attribution: the cellbase witness lock is the block's own miner
    // (RFC-0022). Genesis is not mined; every other block must carry a valid
    // CellbaseWitness in its cellbase first witness.
    let miner_lock_hash: Option<[u8; 32]> = if block_number == 0 {
        None
    } else {
        let cellbase = raw.block.transactions().first().cloned().ok_or_else(|| {
            anyhow!(
                "binary facts block {} has no cellbase transaction",
                block_number
            )
        })?;
        let witness = cellbase.witnesses().get(0).ok_or_else(|| {
            anyhow!(
                "binary facts block {} cellbase has no witness",
                block_number
            )
        })?;
        let witness_bytes = witness.raw_data();
        let reader = ckb_types::packed::CellbaseWitnessReader::from_slice(&witness_bytes)
            .map_err(|e| {
                anyhow!(
                    "binary facts block {} cellbase witness is not a valid CellbaseWitness molecule: {}",
                    block_number,
                    e
                )
            })?;
        let hash: [u8; 32] = reader
            .to_entity()
            .lock()
            .calc_script_hash()
            .raw_data()
            .as_ref()
            .try_into()
            .expect("script hash is 32 bytes");
        Some(hash)
    };

    let block_dao_ar = DaoParser::extract_ar_from_dao_field(&dao).ok_or_else(|| {
        anyhow!(
            "failed to extract block DAO AR in binary facts: block={}, dao_len={}",
            block_number,
            dao.len()
        )
    })?;

    let transactions = raw.block.transactions();
    let transactions_count = i32::try_from(transactions.len()).map_err(|_| {
        anyhow!(
            "binary facts transactions count exceeds i32 range: block={} count={}",
            block_number,
            transactions.len()
        )
    })?;

    // -- Per-tx iteration ----------------------------------------------------

    let mut local_txs = Vec::with_capacity(transactions.len());
    let mut local_cells = Vec::new();

    for (tx_position, tx) in transactions.iter().enumerate() {
        let tx_hash: [u8; 32] = tx.hash().unpack();
        let tx_data = tx.data();
        let raw_tx = tx_data.raw();
        let inputs = raw_tx.inputs();
        let outputs = raw_tx.outputs();
        let outputs_data = raw_tx.outputs_data();

        // Validate outputs == outputs_data
        if outputs.len() != outputs_data.len() {
            return Err(anyhow!(
                "binary facts outputs/outputs_data length mismatch: block={} tx=0x{} outputs={} outputs_data={}",
                block_number,
                hex::encode(tx_hash),
                outputs.len(),
                outputs_data.len()
            ));
        }

        let tx_index = i32::try_from(tx_position).map_err(|_| {
            anyhow!(
                "binary facts tx index exceeds i32 range: block={} tx_position={}",
                block_number,
                tx_position
            )
        })?;

        let is_cellbase = tx_position == 0;

        let inputs_count_usize = inputs.len();
        let inputs_count = i16::try_from(inputs_count_usize).map_err(|_| {
            anyhow!(
                "binary facts inputs_count exceeds i16 range: block={} tx=0x{} tx_index={} inputs_count={}",
                block_number,
                hex::encode(tx_hash),
                tx_index,
                inputs_count_usize
            )
        })?;

        let outputs_count_usize = outputs.len();
        let outputs_count = i16::try_from(outputs_count_usize).map_err(|_| {
            anyhow!(
                "binary facts outputs_count exceeds i16 range: block={} tx=0x{} tx_index={} outputs_count={}",
                block_number,
                hex::encode(tx_hash),
                tx_index,
                outputs_count_usize
            )
        })?;

        let tx_size = i32::try_from(tx_data.as_slice().len()).map_err(|_| {
            anyhow!(
                "binary facts tx_size exceeds i32 range: block={} tx=0x{} size={}",
                block_number,
                hex::encode(tx_hash),
                tx_data.as_slice().len()
            )
        })?;

        let cycles = parse_binary_tx_cycles(raw, tx_position, block_number, &tx_hash)?;

        // -- Witness handling (for DotBit) -----------------------------------
        // The bulk sync reads a cellbase's witnesses too; the live path does
        // not (`sync/batch.rs`, `!tx_data.is_cellbase`). A cellbase holds no
        // AccountCell, so since N1 nothing is written from its DAS action on
        // either path (re-sync round E, round 7, S2).

        let witnesses = tx_data.witnesses();
        let witness_bundle = parse_binary_dotbit_witnesses(&witnesses);

        // -- Input outpoints -------------------------------------------------

        let input_outpoints = if is_cellbase {
            Vec::new()
        } else {
            inputs
                .into_iter()
                .map(|input| {
                    let prev_out = input.previous_output();
                    let prev_tx_hash: [u8; 32] = prev_out.tx_hash().unpack();
                    let prev_index: u32 = prev_out.index().unpack();
                    Ok(OutPointKey::new(prev_tx_hash, prev_index))
                })
                .collect::<Result<Vec<_>>>()?
        };

        // -- Outputs → CellFacts --------------------------------------------

        let output_start = local_cells.len();
        // The outputs the read refuses (allocated for a transaction that has
        // one).
        let mut unread: Option<Box<super::facts::TxUnread>> = None;

        for output_index in 0..outputs.len() {
            let output = outputs.get(output_index).unwrap();
            let data_bytes = outputs_data.get(output_index).unwrap().raw_data();
            let data: Vec<u8> = data_bytes.to_vec();

            let output_index_i16 =
                checked_usize_to_i16(output_index, "binary facts arena output index")?;
            // Non-negative (it came from a `usize`), so the cast is exact.
            let output_index_u32 = u32::from(output_index_i16.unsigned_abs());

            // -- Lock script -------------------------------------------------

            let lock = output.lock();
            let lock_code_hash_bytes: [u8; 32] = lock.code_hash().unpack();
            let lock_hash_type_byte: u8 = lock.hash_type().into();
            let lock_hash_type = lock_hash_type_byte as i16;
            let lock_args_bytes: Vec<u8> = lock.args().raw_data().to_vec();
            ensure_canonical_script(&lock, lock_args_bytes.len()).map_err(|e| {
                anyhow!(
                    "binary facts lock script of block={} tx_index={} output_index={}: {e}",
                    block_number,
                    tx_index,
                    output_index
                )
            })?;
            let lock_script_hash: [u8; 32] = lock.calc_script_hash().unpack();

            // -- Type script (optional) --------------------------------------

            let type_opt = output.type_().to_opt();
            let (type_code_hash_bytes, type_hash_type, type_args_bytes, type_script_hash) =
                if let Some(ref type_script) = type_opt {
                    let code_hash: [u8; 32] = type_script.code_hash().unpack();
                    let ht_byte: u8 = type_script.hash_type().into();
                    let args: Vec<u8> = type_script.args().raw_data().to_vec();
                    ensure_canonical_script(type_script, args.len()).map_err(|e| {
                        anyhow!(
                            "binary facts type script of block={} tx_index={} output_index={}: {e}",
                            block_number,
                            tx_index,
                            output_index
                        )
                    })?;
                    let script_hash: [u8; 32] = type_script.calc_script_hash().unpack();
                    (
                        Some(code_hash),
                        Some(ht_byte as i16),
                        Some(args),
                        Some(script_hash),
                    )
                } else {
                    (None, None, None, None)
                };

            // -- Capacity ----------------------------------------------------

            let capacity_u64: u64 = output.capacity().unpack();
            let capacity = i64::try_from(capacity_u64).map_err(|_| {
                anyhow!(
                    "binary facts capacity exceeds i64 range: block={} tx=0x{} output_index={} capacity={}",
                    block_number,
                    hex::encode(tx_hash),
                    output_index,
                    capacity_u64
                )
            })?;

            // -- Data hash ---------------------------------------------------

            let data_hash = ScriptParser::compute_data_hash(&data);

            // -- Data size ---------------------------------------------------

            let data_size = i32::try_from(data.len()).map_err(|_| {
                anyhow!(
                    "binary facts data size exceeds i32 range: block={} tx=0x{} output_index={} data_len={}",
                    block_number,
                    hex::encode(tx_hash),
                    output_index,
                    data.len()
                )
            })?;

            // -- Semantic tag (registry lookup from raw code_hash bytes) -------

            // The code hash and the hash type come from the one packed type
            // script above, both or neither (resync fix round, logic NOTE N1:
            // no default hash type stands in for a missing one).
            let semantic_tag = match (
                type_code_hash_bytes.as_ref(),
                type_hash_type,
                type_args_bytes.as_deref(),
            ) {
                (Some(code_hash), Some(hash_type), Some(type_args)) => cell_semantic_tag(
                    network,
                    code_hash,
                    hash_type,
                    type_args,
                    (&tx_hash, output_index),
                ),
                _ => CellSemanticTag::Plain,
            };

            // -- Occupied capacity -------------------------------------------

            let occupied_capacity = occupied_capacity_shannons_i64(
                lock_args_bytes.len(),
                type_args_bytes.as_ref().map(|a| a.len()),
                data_size,
            );

            // -- UDT amount (directly from raw data bytes) -------------------

            let udt_amount =
                parse_binary_udt_amount(semantic_tag, &data, &tx_hash, output_index_i16)?;

            // -- DAO state: the one rule (`DaoParser::phase`), where a bulk
            // build first reads the cell: a deposit, a withdrawing cell, or a
            // cell in no DAO lifecycle (data of another length).

            let dao_state = if matches!(semantic_tag, CellSemanticTag::Dao) {
                Some(match DaoParser::phase(&data) {
                    DaoPhase::Deposit => DaoCellState::Deposit,
                    DaoPhase::Unspendable { data_len } => DaoCellState::Unspendable { data_len },
                    DaoPhase::Withdrawing {
                        deposit_block: deposit_block_number,
                    } => {
                        DaoCellState::WithdrawRequest {
                            deposit_block_number: i64::try_from(deposit_block_number).map_err(|_| {
                                anyhow!(
                                    "DAO deposit block number exceeds i64 range in binary facts: tx=0x{}, output_index={}, deposit_block_number={}",
                                    hex::encode(tx_hash),
                                    output_index_i16,
                                    deposit_block_number
                                )
                            })?,
                        }
                    }
                })
            } else {
                None
            };

            // -- Protocol facts (ParsedCell only for protocol cells) ---------

            // Where they come from is one rule
            // (`CellSemanticTag::protocol_facts_source`, exhaustive on the tag).
            let protocol_facts = match semantic_tag.protocol_facts_source() {
                ProtocolFactsSource::Protocol => {
                    let parsed_cell = ParsedCell {
                        capacity,
                        lock_code_hash: lock_code_hash_bytes.to_vec(),
                        lock_hash_type,
                        lock_args: lock_args_bytes.clone(),
                        lock_script_hash: lock_script_hash.to_vec(),
                        type_code_hash: type_code_hash_bytes.map(|b| b.to_vec()),
                        type_hash_type,
                        type_args: type_args_bytes.clone(),
                        type_script_hash: type_script_hash.map(|b| b.to_vec()),
                        data_hash,
                        data_size,
                        data: data.clone(),
                    };
                    // The witness at THIS output's own index: a `.cell` name
                    // cell keeps its records payload there (spec §1.3).
                    let own_witness = witnesses.get(output_index).map(|w| w.raw_data());
                    match parse_protocol_facts(
                        &parsed_cell,
                        semantic_tag,
                        network,
                        &witness_bundle,
                        own_witness.as_deref(),
                        &tx_hash,
                        output_index,
                        block_number,
                    ) {
                        ProtocolCellRead::Item(facts) => Some(facts),
                        ProtocolCellRead::NoItemProtocol => None,
                        // An ordinary cell: no facts; the verdict stays on
                        // the transaction for its marker.
                        ProtocolCellRead::Unreadable(cell) => {
                            unread
                                .get_or_insert_with(Box::default)
                                .outputs
                                .push((output_index_u32, cell));
                            None
                        }
                    }
                }
                // Witnesses are read only for an extension in witness mode.
                ProtocolFactsSource::XudtExtensions => {
                    super::facts::xudt_extension_facts(type_args_bytes.as_deref(), || {
                        (0..witnesses.len()).map(|i| {
                            witnesses
                                .get(i)
                                .expect("witness index below the vector length")
                                .raw_data()
                        })
                    })
                }
                ProtocolFactsSource::None => None,
            };

            // -- Interned identities (after protocol_facts to avoid ownership conflict) --

            let lock_script_hash_id = interner.intern_bytes(lock_script_hash.to_vec());
            let lock_code_hash_id = interner.intern_bytes(lock_code_hash_bytes.to_vec());
            let lock_args_id = interner.intern_bytes(lock_args_bytes);
            let type_script_hash_id = type_script_hash.map(|v| interner.intern_bytes(v.to_vec()));
            let type_code_hash_id = type_code_hash_bytes.map(|v| interner.intern_bytes(v.to_vec()));
            let type_args_id = type_args_bytes.map(|v| interner.intern_bytes(v));

            local_cells.push(CellFacts {
                outpoint: OutPointKey::new(
                    tx_hash,
                    u32::try_from(output_index).unwrap_or_else(|_| {
                        panic!(
                            "binary facts arena output index {} exceeds u32::MAX",
                            output_index
                        )
                    }),
                ),
                created_at_block: block_number,
                created_by_block_dao_ar: block_dao_ar,
                capacity,
                lock_script_hash_id,
                lock_code_hash_id,
                lock_hash_type,
                lock_args_id,
                type_script_hash_id,
                type_code_hash_id,
                type_hash_type,
                type_args_id,
                occupied_capacity,
                data_size,
                data,
                data_hash: Some(data_hash),
                udt_amount,
                semantic_tag,
                dao_state,
                protocol_facts,
            });
        }

        local_txs.push(TxFacts {
            hash: tx_hash,
            block_number,
            block_hash,
            timestamp_ms,
            chain_time_ms: timestamp_ms,
            block_dao_ar,
            tx_index,
            is_cellbase,
            inputs_count,
            outputs_count,
            tx_size,
            cycles,
            dotbit_action: witness_bundle.action.clone(),
            input_outpoints,
            output_range: output_start..local_cells.len(),
            unread,
        });
    }

    let block_facts = BlockFacts {
        number: block_number,
        hash: block_hash,
        timestamp_ms,
        chain_time_ms: timestamp_ms,
        epoch_number,
        epoch_index,
        epoch_length,
        dao,
        compact_target,
        uncles_count,
        proposals_count,
        miner_lock_hash,
        transactions_count,
        // Placeholder tx_range; remapped in the merge phase.
        tx_range: 0..local_txs.len(),
    };

    Ok((block_facts, local_txs, local_cells))
}

// ---------------------------------------------------------------------------
// Cycles extraction
// ---------------------------------------------------------------------------

/// Bulk index keys are ckb-types' hash of the raw script bytes, while the
/// `cells` payload stores only the fields and every reader re-derives the hash
/// from them. The two agree only for the canonical Molecule encoding (16-byte
/// header, 32-byte code hash, hash-type byte, 4-byte args length, args, no
/// extra fields), so any other byte length is refused. O(1), no hashing.
fn ensure_canonical_script(script: &ckb_types::packed::Script, args_len: usize) -> Result<()> {
    let canonical_len = 16 + 32 + 1 + 4 + args_len;
    let actual_len = script.as_slice().len();
    if actual_len != canonical_len {
        return Err(anyhow!(
            "script bytes are not the canonical Molecule encoding: {actual_len} bytes for {args_len} bytes of args, canonical {canonical_len}"
        ));
    }
    Ok(())
}

fn parse_binary_tx_cycles(
    raw: &RawCkbBlock,
    tx_position: usize,
    block_number: i64,
    tx_hash: &[u8; 32],
) -> Result<Option<i64>> {
    if raw.cycles.is_empty() {
        return Ok(None);
    }

    // Cellbase (tx_position 0) has no cycles
    if tx_position == 0 {
        return Ok(None);
    }

    let tx_count = raw.block.transactions().len();
    let expected_len = tx_count.saturating_sub(1);
    if raw.cycles.len() != expected_len {
        return Err(anyhow!(
            "binary facts cycles length mismatch: block={} tx_count={} expected_cycles={} actual_cycles={}",
            block_number,
            tx_count,
            expected_len,
            raw.cycles.len()
        ));
    }

    // cycles[0] corresponds to tx_position 1 (first non-cellbase tx)
    let cycles_index = tx_position - 1;
    let raw_cycles = raw.cycles.get(cycles_index).ok_or_else(|| {
        anyhow!(
            "binary facts cycles missing tx position: block={} tx=0x{} tx_position={} cycles_index={} cycles_count={}",
            block_number,
            hex::encode(tx_hash),
            tx_position,
            cycles_index,
            raw.cycles.len()
        )
    })?;

    match raw_cycles {
        Some(c) if *c > 0 => {
            let cycles_i64 = i64::try_from(*c).map_err(|_| {
                anyhow!(
                    "binary facts cycles exceed i64 range: block={} tx=0x{} tx_position={} cycles={}",
                    block_number,
                    hex::encode(tx_hash),
                    tx_position,
                    c
                )
            })?;
            Ok(Some(cycles_i64))
        }
        // CKB node returns 0 for pre-hardfork blocks where cycles weren't tracked.
        // Treat as unknown (None) so lazy calculation can fill it in.
        Some(_) | None => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// Witness handling (DotBit)
// ---------------------------------------------------------------------------

/// DAS witness magic bytes: b"das" = [0x64, 0x61, 0x73]
const DAS_MAGIC: &[u8; 3] = b"das";
const DAS_WITNESS_HEADER_LEN: usize = 7; // "das"(3) + action_data_type(4)

/// Check if a binary witness starts with the DAS magic prefix.
fn witness_has_das_binary_prefix(witness_bytes: &[u8]) -> bool {
    witness_bytes.len() > DAS_WITNESS_HEADER_LEN && witness_bytes.starts_with(DAS_MAGIC)
}

/// Parse DotBit witness bundle from binary witnesses.
///
/// The existing `parse_dotbit_witness_bundle` expects hex strings, so we convert
/// witness bytes to hex only for witnesses that contain the DAS prefix. This keeps
/// the hot path (non-DotBit witnesses, which are the vast majority) allocation-free.
fn parse_binary_dotbit_witnesses(witnesses: &ckb_types::packed::BytesVec) -> DotbitWitnessBundle {
    // Quick check: does any witness have the DAS prefix in binary?
    let mut has_das = false;
    for i in 0..witnesses.len() {
        let w = witnesses.get(i).unwrap();
        let raw = w.raw_data();
        if witness_has_das_binary_prefix(&raw) {
            has_das = true;
            break;
        }
    }

    if !has_das {
        return DotbitWitnessBundle::default();
    }

    // Convert witnesses to hex strings and delegate to the existing parser.
    let hex_witnesses: Vec<String> = (0..witnesses.len())
        .map(|i| {
            let w = witnesses.get(i).unwrap();
            format!("0x{}", hex::encode(w.raw_data()))
        })
        .collect();

    crate::parser::dotbit::parse_dotbit_witness_bundle(&hex_witnesses)
}

// ---------------------------------------------------------------------------
// Semantic tag classification (via the shared protocol registry)
// ---------------------------------------------------------------------------

/// The tag of a cell under the pair (`code_hash`, `hash_type`) whose type
/// args are an item id of the widest width: the pair's tag, for the tests of
/// the pair's classification. Production classifies a cell by
/// [`cell_semantic_tag`], with the cell's own type args.
#[cfg(test)]
fn code_hash_to_semantic_tag(
    network: crate::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> CellSemanticTag {
    cell_semantic_tag(network, code_hash, hash_type, &[0u8; 32], (&[0u8; 32], 0))
}

/// Classify a cell's semantic tag from its type script: its `code_hash`
/// bytes and `hash_type`, by the registry's pairs of `network` (the store's),
/// and, for the one pair whose cells the args tell apart, its `type_args`.
/// `created_by` (transaction hash, output index) names the cell in the log.
///
/// UDT classification delegates to `UdtParser`, the single source for standard
/// and bundled xUDT-compatible deployments. Every other protocol classifies on
/// `code_hash` through the registry.
///
/// A cell under the did:ckb type script is tagged `DidCkb` only when it is a
/// did:ckb item (`DidCkbParser::is_item_id`, the one decision: type args of
/// 20 to 32 bytes); with other args it is `Plain`, an ordinary cell to every
/// reducer, at its creation and (the tag is kept with the live cell) at its
/// spend, with one line in the log (lane "rvom harvest", P2d: the bulk sync
/// stopped at such a cell when its type args were wider than 32 bytes or
/// empty; one wider than 32 bytes the contract's saved source lets anyone
/// mint, and that the deployed binary is that source is not established:
/// `parser::did_ckb`'s module doc says what is known and how). The args are
/// read in that arm alone.
fn cell_semantic_tag(
    network: crate::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
    type_args: &[u8],
    created_by: (&[u8; 32], usize),
) -> CellSemanticTag {
    if let Some(standard) = UdtParser::is_udt_code_hash_bytes(network, code_hash, hash_type) {
        return CellSemanticTag::of_udt(standard);
    }

    // Exhaustive on purpose: no `_` arm. A new `ProtocolScript` variant must
    // fail to compile here rather than silently classify as `Plain`, which is
    // how did:ckb went unindexed through every from-genesis re-sync while the
    // live-sync classifiers handled it correctly.
    match PROTOCOL_REGISTRY.protocol_on(network, code_hash, hash_type) {
        Some(ProtocolScript::Dao) => CellSemanticTag::Dao,
        Some(ProtocolScript::DotbitAccount) => CellSemanticTag::Dotbit,
        Some(ProtocolScript::BitCell) => CellSemanticTag::BitCell,
        Some(ProtocolScript::DidCkb) => {
            if DidCkbParser::is_item_id(type_args) {
                CellSemanticTag::DidCkb
            } else {
                DidCkbParser::log_cell_without_an_id(
                    "bulk sync",
                    created_by.0,
                    created_by.1,
                    type_args.len(),
                );
                CellSemanticTag::Plain
            }
        }
        Some(
            ProtocolScript::MnftIssuer | ProtocolScript::MnftClass | ProtocolScript::MnftToken,
        ) => CellSemanticTag::Mnft,
        Some(ProtocolScript::SporeNft | ProtocolScript::SporeDid) => CellSemanticTag::Spore,
        Some(ProtocolScript::Cluster) => CellSemanticTag::Cluster,
        Some(ProtocolScript::DotCellAccount) => CellSemanticTag::DotCell,
        // UDT deployments are resolved above by `UdtParser`, the single source
        // for standard and bundled xUDT-compatible code hashes. Reaching here
        // means that parser rejected this (code_hash, hash_type) pair.
        Some(ProtocolScript::Sudt | ProtocolScript::Xudt) => CellSemanticTag::Plain,
        // Lock scripts and non-cell protocols carry no cell-level semantic tag;
        // they are detected from the lock side, not the type script.
        Some(
            ProtocolScript::RgbppLock
            | ProtocolScript::BtcTimeLock
            | ProtocolScript::FiberFunding
            | ProtocolScript::FiberCommitment
            | ProtocolScript::StablePpAsset
            | ProtocolScript::StablePpPool
            | ProtocolScript::StablePpIntent
            | ProtocolScript::StablePpVault
            | ProtocolScript::UtxoSwapIntent
            | ProtocolScript::DotCellAccountLock
            | ProtocolScript::DotCellSaleLock
            // The `.cell` price cell is a protocol parameter, not an asset:
            // Phase 2 decodes its history, Phase 1 leaves it unclassified.
            | ProtocolScript::DotCellPrice,
        ) => CellSemanticTag::Plain,
        // CKBFS gets a read-time file label only; preserve the existing bulk
        // classification, with no protocol facts or domain asset writes.
        Some(ProtocolScript::Ckbfs) => CellSemanticTag::Plain,
        // Unregistered code_hash.
        None => CellSemanticTag::Plain,
    }
}

// ---------------------------------------------------------------------------
// UDT amount extraction (directly from raw data bytes)
// ---------------------------------------------------------------------------

/// Extract UDT amount directly from raw cell data bytes,
/// using the already-determined semantic tag to avoid rebuilding ParsedCell.
/// The live rule is `token_helpers::parse_parsed_cell_udt_amount`: a cell of a
/// UDT pair holds its first 16 bytes as its amount, shorter data none.
///
/// What is recorded here is what every later reader of the cell has of its
/// amount (the bulk reducers from the cell's facts and its live-cell slot,
/// the live path from the payload this build writes): they read it with the
/// cell's data length by `UdtParser::recorded_amount`, and a UDT-tagged cell
/// of `UdtParser::AMOUNT_BYTES` or more with none recorded ends the sync as a
/// lost amount (`facts::lost_udt_cell_amount`).
///
/// Whether a tag is a UDT tag is said in ONE place,
/// `CellSemanticTag::udt_standard` (round 2, B1): this function reads it and
/// decides per standard, exhaustively. The compatible tag (resync fix round 4,
/// item 1) once fell in a `_` arm here and every bulk-synced xUDT-compatible
/// cell had no amount: no token row, holder or transfer, a consumed RUSD cell
/// zero to the Stable++ detector (lane "compatible amount"). A list of the
/// non-UDT tags here was a second statement of `udt_standard` that a new
/// xUDT-layout tag could be written into and compile.
fn parse_binary_udt_amount(
    semantic_tag: CellSemanticTag,
    data: &[u8],
    tx_hash: &[u8; 32],
    output_index: i16,
) -> Result<Option<u128>> {
    let Some(standard) = semantic_tag.udt_standard() else {
        return Ok(None);
    };
    match standard {
        UdtStandard::Sudt => {
            let amount = UdtParser::parse_amount(data);
            if amount.is_none() {
                // A cell tagged sUDT but with data too short for a u128 amount is a
                // non-standard on-chain cell (the real sUDT type script with malformed
                // data — seen on testnet). Record no amount rather than fail-fasting
                // the whole bulk sync; matches the xUDT branch below (identical amount
                // encoding). Logged, not silently dropped, so it stays visible.
                tracing::warn!(
                    tx = %format!("0x{}", hex::encode(tx_hash)),
                    output_index,
                    data_len = data.len(),
                    "sUDT cell amount data too short (<16 bytes); recording no amount"
                );
            }
            Ok(amount)
        }
        // The xUDT layout, canonical or compatible (`UdtStandard::is_xudt`):
        // data too short for an amount is owner-mode data, no amount.
        UdtStandard::Xudt | UdtStandard::XudtCompatible => Ok(UdtParser::parse_amount(data)),
    }
}

use super::facts::parse_protocol_facts;
use crate::parser::protocol_cell::ProtocolCellRead;

// ---------------------------------------------------------------------------
// Arena builder
// ---------------------------------------------------------------------------

/// Compute cell-weighted chunk boundaries from pre-computed per-block cell counts.
pub(crate) fn compute_cell_weighted_chunks_from_counts(
    block_count: usize,
    cell_counts: &[usize],
    total_cells: usize,
) -> Vec<(usize, usize)> {
    debug_assert_eq!(cell_counts.len(), block_count);
    if block_count == 0 {
        return vec![];
    }

    let num_threads = rayon::current_num_threads();
    let target_chunks = (2 * num_threads).max(1);

    if block_count <= target_chunks {
        return (0..block_count).map(|i| (i, i + 1)).collect();
    }

    if total_cells == 0 {
        let chunk_size = block_count.div_ceil(target_chunks);
        return (0..block_count)
            .step_by(chunk_size)
            .map(|start| (start, block_count.min(start + chunk_size)))
            .collect();
    }

    let cells_per_chunk = total_cells.div_ceil(target_chunks);
    let mut chunks = Vec::with_capacity(target_chunks);
    let mut start = 0;
    let mut current_cells = 0;

    for (i, &count) in cell_counts.iter().enumerate() {
        current_cells += count;
        if current_cells >= cells_per_chunk && chunks.len() < target_chunks - 1 {
            chunks.push((start, i + 1));
            start = i + 1;
            current_cells = 0;
        }
    }
    if start < block_count {
        chunks.push((start, block_count));
    }
    chunks
}

/// Compute cell-weighted chunk boundaries so that each rayon work unit gets
/// roughly equal work.  Target: `2 * num_cpus` chunks for good load
/// balancing via work-stealing, with each chunk containing enough cells
/// (1000+) to amortise the ~10-20 µs rayon scheduling overhead.
///
/// Returns a vec of `(start_idx, end_idx)` pairs (exclusive end) into `blocks`.
#[cfg(test)]
fn compute_cell_weighted_chunks(blocks: &[RawCkbBlock]) -> Vec<(usize, usize)> {
    let cell_counts: Vec<usize> = blocks
        .iter()
        .map(|b| {
            b.block
                .transactions()
                .iter()
                .map(|tx| tx.outputs().len())
                .sum()
        })
        .collect();
    let total: usize = cell_counts.iter().sum();
    compute_cell_weighted_chunks_from_counts(blocks.len(), &cell_counts, total)
}

/// Process blocks serially into a FactsArena. Used when total cell count
/// is below the parallelism threshold where rayon overhead exceeds benefit.
fn build_facts_arena_serial(
    blocks: &[RawCkbBlock],
    interner: &IdentityInterner,
    network: Network,
) -> Result<(super::facts::FactsArena, u64)> {
    let mut arena = super::facts::FactsArena::default();
    let mut total_cells: u64 = 0;

    for raw in blocks {
        let (block_facts, txs, cells) = parse_block_to_facts(raw, interner, network)?;
        let tx_start = arena.txs.len();
        let cell_start = arena.cells.len();
        total_cells += cells.len() as u64;

        for mut tx in txs {
            tx.output_range =
                (cell_start + tx.output_range.start)..(cell_start + tx.output_range.end);
            arena.txs.push(tx);
        }
        arena.cells.extend(cells);

        let tx_end = arena.txs.len();
        let mut block = block_facts;
        block.tx_range = tx_start..tx_end;
        arena.blocks.push(block);
    }

    Ok((arena, total_cells))
}

/// Build a FactsArena from raw CKB blocks using binary-native parsing.
///
/// Blocks are split into cell-weighted chunks targeting `2 * num_cpus`
/// parallel work units.  Each chunk gets roughly equal cell count,
/// ensuring good load balancing regardless of block density.
pub(crate) fn build_bulk_facts_arena_from_raw_blocks(
    blocks: &[RawCkbBlock],
    interner: &IdentityInterner,
    network: Network,
) -> Result<(super::facts::FactsArena, FactsTimingBreakdown)> {
    use rayon::prelude::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;

    // Single O(n) pre-scan: count cells per block from molecule headers.
    let cell_counts: Vec<usize> = blocks
        .iter()
        .map(|b| {
            b.block
                .transactions()
                .iter()
                .map(|tx| tx.outputs().len())
                .sum()
        })
        .collect();
    let total_cells_estimate: usize = cell_counts.iter().sum();

    // Serial fast-path: when total cells are small, rayon overhead exceeds
    // the parallelism benefit. Threshold from perf data: batches under ~50K
    // cells averaged 0.30x speedup (3.3x slowdown) with par_iter.
    if total_cells_estimate < 50_000 {
        let start = Instant::now();
        let (arena, cell_count) = build_facts_arena_serial(blocks, interner, network)?;
        let elapsed = start.elapsed();
        let elapsed_ms = elapsed.as_secs_f64() * 1000.0;
        let (intern_total, intern_slow) = interner.drain_counters();
        return Ok((
            arena,
            FactsTimingBreakdown {
                par_iter_ms: elapsed_ms,
                merge_ms: 0.0,
                serial_equivalent_ms: elapsed_ms,
                intern_slow_path_count: intern_slow,
                intern_total_count: intern_total,
                cell_count,
            },
        ));
    }

    let serial_equivalent_us = AtomicU64::new(0);
    let total_cells = AtomicU64::new(0);

    let par_start = Instant::now();

    // Cell-weighted chunks: each rayon work unit processes roughly equal
    // cell count.  This replaces the old fixed par_chunks(500) which gave
    // poor speedup (1.45x on 24 cores) because early-phase blocks have
    // very few cells, producing chunks with microseconds of useful work.
    let chunk_ranges =
        compute_cell_weighted_chunks_from_counts(blocks.len(), &cell_counts, total_cells_estimate);
    let chunk_results: Vec<Result<super::facts::FactsArena>> = chunk_ranges
        .par_iter()
        .map(|&(start, end)| {
            let chunk = &blocks[start..end];
            let chunk_start = Instant::now();
            let mut sub_arena = super::facts::FactsArena::default();
            let mut chunk_cells: u64 = 0;

            for raw in chunk {
                let (block_facts, txs, cells) = parse_block_to_facts(raw, interner, network)?;
                let tx_start = sub_arena.txs.len();
                let cell_start = sub_arena.cells.len();
                chunk_cells += cells.len() as u64;

                for mut tx in txs {
                    tx.output_range =
                        (cell_start + tx.output_range.start)..(cell_start + tx.output_range.end);
                    sub_arena.txs.push(tx);
                }
                sub_arena.cells.extend(cells);

                let tx_end = sub_arena.txs.len();
                let mut block = block_facts;
                block.tx_range = tx_start..tx_end;
                sub_arena.blocks.push(block);
            }

            serial_equivalent_us
                .fetch_add(chunk_start.elapsed().as_micros() as u64, Ordering::Relaxed);
            total_cells.fetch_add(chunk_cells, Ordering::Relaxed);
            Ok(sub_arena)
        })
        .collect();
    let par_elapsed = par_start.elapsed();

    // Merge sub-arenas sequentially, remapping tx/cell offsets.
    let merge_start = Instant::now();
    let mut arena = super::facts::FactsArena::default();
    for result in chunk_results {
        let sub = result?;
        let tx_offset = arena.txs.len();
        let cell_offset = arena.cells.len();

        // Remap block → tx ranges.
        for mut block in sub.blocks {
            block.tx_range = (tx_offset + block.tx_range.start)..(tx_offset + block.tx_range.end);
            arena.blocks.push(block);
        }

        // Remap tx → cell ranges.
        for mut tx in sub.txs {
            tx.output_range =
                (cell_offset + tx.output_range.start)..(cell_offset + tx.output_range.end);
            arena.txs.push(tx);
        }

        arena.cells.extend(sub.cells);
    }
    let merge_elapsed = merge_start.elapsed();

    let (intern_total, intern_slow) = interner.drain_counters();

    let breakdown = FactsTimingBreakdown {
        par_iter_ms: par_elapsed.as_secs_f64() * 1000.0,
        merge_ms: merge_elapsed.as_secs_f64() * 1000.0,
        serial_equivalent_ms: serial_equivalent_us.load(Ordering::Relaxed) as f64 / 1000.0,
        intern_slow_path_count: intern_slow,
        intern_total_count: intern_total,
        cell_count: total_cells.load(Ordering::Relaxed),
    };

    Ok((arena, breakdown))
}

// ---------------------------------------------------------------------------
// A JSON-RPC block as the node's molecule block (the test seams' way in)
// ---------------------------------------------------------------------------

/// A JSON-RPC block (`BlockResponseWithCycles`, the form the test fixtures are
/// written in) as the molecule block this builder reads in production, every
/// header and transaction hash kept as the block states it: a fixture's hashes
/// are names its inputs refer to, not digests of its bytes.
///
/// It is the one point every JSON-RPC fixture block passes on its way to
/// this builder, so a rule about what such a block may be is added here. It
/// has two callers, and neither calls the other: the runtime's
/// `apply_seam_blocks` (the seams that run the whole production batch) and
/// [`build_bulk_facts_arena_from_rpc_blocks`] (the seams and unit tests that
/// want the facts alone); a few unit tests call it themselves. So every bulk
/// test seam runs this builder, the one a bulk sync runs. (A unit test that
/// packs a molecule block by hand, with `ckb-types`, passes no converter: its
/// block is whatever it packs.)
///
/// The seams once ran a builder of their own over the JSON fields, and a
/// bulk-only regression shipped past every test: this builder recorded no
/// amount for an xUDT-compatible cell while the seams' builder did (lane
/// "compatible amount"; lane "bulk seams" moved every seam here and removed
/// that builder). Every field is read strictly: one the node could not have
/// served is an error naming it.
///
/// So is the place of the cellbase: a block a node serves holds its cellbase
/// first and holds no other. The builder reads the first transaction as the
/// cellbase by its position and resolves none of its inputs, so a fixture
/// whose first transaction spends a cell would be read as something it does
/// not say (the cell stays live, and a test that does not look passes). Such
/// a block is refused here ([`ensure_cellbase_first_and_only`]).
///
/// Why not `ckb-jsonrpc-types`' own conversion (`core::BlockView::from`):
/// that one computes every hash from the bytes and resets the header's roots
/// (`IntoBlockView::into_view`), so a fixture's stated block and transaction
/// hashes, which its inputs name, would not survive; it also accepts only
/// canonical JSON numbers. This one builds the same molecule block and keeps
/// the stated hashes (`fake_hash`). No sync calls it: production bulk reads
/// the node's own molecule blocks from its database.
pub(crate) fn raw_block_from_rpc(
    response: &crate::rpc::BlockResponseWithCycles,
) -> Result<RawCkbBlock> {
    use ckb_types::{bytes::Bytes, core, packed};

    let block = &response.block;
    let header_view = |header: &crate::rpc::HeaderView| -> Result<core::HeaderView> {
        let raw = packed::RawHeader::new_builder()
            .version(rpc_u32(&header.version, "header.version")?.pack())
            .compact_target(rpc_u32(&header.compact_target, "header.compact_target")?.pack())
            .timestamp(rpc_u64(&header.timestamp, "header.timestamp")?.pack())
            .number(rpc_u64(&header.number, "header.number")?.pack())
            .epoch(rpc_u64(&header.epoch, "header.epoch")?.pack())
            .parent_hash(rpc_hash(&header.parent_hash, "header.parent_hash")?.pack())
            .transactions_root(
                rpc_hash(&header.transactions_root, "header.transactions_root")?.pack(),
            )
            .proposals_hash(rpc_hash(&header.proposals_hash, "header.proposals_hash")?.pack())
            .extra_hash(rpc_hash(&header.extra_hash, "header.extra_hash")?.pack())
            .dao(rpc_hash(&header.dao, "header.dao")?.pack())
            .build();
        let nonce = rpc_u128(&header.nonce, "header.nonce")?;
        Ok(packed::Header::new_builder()
            .raw(raw)
            .nonce(nonce.pack())
            .build()
            .into_view()
            .fake_hash(rpc_hash(&header.hash, "header.hash")?.pack()))
    };
    let proposals = |ids: &[String], field: &str| -> Result<packed::ProposalShortIdVec> {
        let ids = ids
            .iter()
            .map(|id| {
                let bytes = rpc_bytes(id, field)?;
                packed::ProposalShortId::from_slice(&bytes)
                    .map_err(|e| anyhow!("{field} is no 10-byte proposal id: '{id}': {e}"))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(packed::ProposalShortIdVec::new_builder().set(ids).build())
    };
    let out_point = |out_point: &crate::rpc::OutPoint, field: &str| -> Result<packed::OutPoint> {
        Ok(packed::OutPoint::new_builder()
            .tx_hash(rpc_hash(&out_point.tx_hash, field)?.pack())
            .index(rpc_u32(&out_point.index, field)?.pack())
            .build())
    };
    let script = |script: &crate::rpc::Script, field: &str| -> Result<packed::Script> {
        let hash_type =
            ckbadger_common::hash_type_from_label(&script.hash_type).ok_or_else(|| {
                anyhow!(
                    "{field} hash type '{}' is no CKB hash type",
                    script.hash_type
                )
            })?;
        Ok(packed::Script::new_builder()
            .code_hash(rpc_hash(&script.code_hash, field)?.pack())
            .hash_type(packed::Byte::new(hash_type))
            .args(Bytes::from(rpc_bytes(&script.args, field)?).pack())
            .build())
    };

    let header = header_view(&block.header)?;
    let mut uncles = Vec::with_capacity(block.uncles.len());
    let mut uncle_hashes = Vec::with_capacity(block.uncles.len());
    for uncle in &block.uncles {
        let uncle_header = header_view(&uncle.header)?;
        uncle_hashes.push(uncle_header.hash());
        uncles.push(
            packed::UncleBlock::new_builder()
                .header(uncle_header.data())
                .proposals(proposals(&uncle.proposals, "uncle.proposals")?)
                .build(),
        );
    }
    let uncles: core::UncleBlockVecView = packed::UncleBlockVecView::new_builder()
        .data(packed::UncleBlockVec::new_builder().set(uncles).build())
        .hashes(packed::Byte32Vec::new_builder().set(uncle_hashes).build())
        .build()
        .unpack();

    let mut body = Vec::with_capacity(block.transactions.len());
    for tx in &block.transactions {
        let cell_deps = tx
            .cell_deps
            .iter()
            .map(|dep| {
                let dep_type = match dep.dep_type.as_str() {
                    "code" => 0u8,
                    "dep_group" => 1u8,
                    other => return Err(anyhow!("cell dep type '{other}' is no CKB dep type")),
                };
                Ok(packed::CellDep::new_builder()
                    .out_point(out_point(&dep.out_point, "cell_dep.out_point")?)
                    .dep_type(packed::Byte::new(dep_type))
                    .build())
            })
            .collect::<Result<Vec<_>>>()?;
        let header_deps = tx
            .header_deps
            .iter()
            .map(|hash| Ok(rpc_hash(hash, "header_dep")?.pack()))
            .collect::<Result<Vec<_>>>()?;
        let inputs = tx
            .inputs
            .iter()
            .map(|input| {
                Ok(packed::CellInput::new_builder()
                    .since(rpc_u64(&input.since, "input.since")?.pack())
                    .previous_output(out_point(&input.previous_output, "input.previous_output")?)
                    .build())
            })
            .collect::<Result<Vec<_>>>()?;
        let outputs = tx
            .outputs
            .iter()
            .map(|output| {
                Ok(packed::CellOutput::new_builder()
                    .capacity(rpc_u64(&output.capacity, "output.capacity")?.pack())
                    .lock(script(&output.lock, "output.lock")?)
                    .type_(
                        output
                            .type_
                            .as_ref()
                            .map(|type_script| script(type_script, "output.type"))
                            .transpose()?
                            .pack(),
                    )
                    .build())
            })
            .collect::<Result<Vec<_>>>()?;
        let bytes_vec = |items: &[String], field: &str| -> Result<packed::BytesVec> {
            let items = items
                .iter()
                .map(|item| Ok(Bytes::from(rpc_bytes(item, field)?).pack()))
                .collect::<Result<Vec<packed::Bytes>>>()?;
            Ok(packed::BytesVec::new_builder().set(items).build())
        };
        let raw = packed::RawTransaction::new_builder()
            .version(rpc_u32(&tx.version, "tx.version")?.pack())
            .cell_deps(packed::CellDepVec::new_builder().set(cell_deps).build())
            .header_deps(packed::Byte32Vec::new_builder().set(header_deps).build())
            .inputs(packed::CellInputVec::new_builder().set(inputs).build())
            .outputs(packed::CellOutputVec::new_builder().set(outputs).build())
            .outputs_data(bytes_vec(&tx.outputs_data, "tx.outputs_data")?)
            .build();
        body.push(
            packed::Transaction::new_builder()
                .raw(raw)
                .witnesses(bytes_vec(&tx.witnesses, "tx.witnesses")?)
                .build()
                .into_view()
                .fake_hash(rpc_hash(&tx.hash, "tx.hash")?.pack()),
        );
    }
    ensure_cellbase_first_and_only(&header, &body)?;

    let cycles = match &response.cycles {
        None => Vec::new(),
        Some(cycles) => cycles
            .iter()
            .map(|value| rpc_u64(value, "cycles").map(Some))
            .collect::<Result<Vec<_>>>()?,
    };
    Ok(RawCkbBlock {
        block: core::BlockView::new_unchecked(
            header,
            uncles,
            body,
            proposals(&block.proposals, "block.proposals")?,
        ),
        cycles,
    })
}

/// A block a node serves holds its cellbase as its first transaction and
/// holds no other: the rule of [`raw_block_from_rpc`] for a fixture block.
///
/// A cellbase is told here by its inputs, one input that is the null out
/// point (the zero hash, index `0xffffffff`): that is what makes the
/// builder's reading of the first transaction true, since it resolves no
/// input of it. The node's own test (`Transaction::is_cellbase`) also asks
/// for exactly one witness; the witness is not this rule's (the builder reads
/// it as the miner's and refuses a block after genesis without a valid one).
fn ensure_cellbase_first_and_only(
    header: &ckb_types::core::HeaderView,
    transactions: &[ckb_types::core::TransactionView],
) -> Result<()> {
    fn spends_the_null_out_point_alone(tx: &ckb_types::core::TransactionView) -> bool {
        let inputs = tx.inputs();
        inputs.len() == 1
            && inputs
                .get(0)
                .is_some_and(|input| input.previous_output().is_null())
    }
    let number = header.number();
    let Some((first, rest)) = transactions.split_first() else {
        return Err(anyhow!(
            "block {number} holds no transaction: a block a node serves holds its cellbase"
        ));
    };
    if !spends_the_null_out_point_alone(first) {
        return Err(anyhow!(
            "the first transaction of block {number} ({:#x}) is no cellbase: a block a node serves holds its cellbase first (one input, the null out point)",
            first.hash()
        ));
    }
    if let Some(position) = rest.iter().position(spends_the_null_out_point_alone) {
        return Err(anyhow!(
            "transaction {} of block {number} ({:#x}) is a second cellbase: a block a node serves holds one, its first transaction",
            position + 1,
            rest[position].hash()
        ));
    }
    Ok(())
}

/// The facts of JSON-RPC blocks through this builder, each block read as the
/// node's molecule block ([`raw_block_from_rpc`]): what a bulk sync builds
/// for them. For a caller that wants the facts alone: the test seams that
/// take a facts snapshot, a resolution or one owner's state, and unit tests.
/// It is not the way in of every seam. The seams that run the whole batch go
/// through the runtime's `apply_seam_blocks`, which calls the converter
/// itself and never this function; the converter is the one point the two
/// share, and the place for a rule about fixture blocks. No sync calls it.
pub(crate) fn build_bulk_facts_arena_from_rpc_blocks(
    blocks: &[crate::rpc::BlockResponseWithCycles],
    interner: &IdentityInterner,
    network: Network,
) -> Result<(super::facts::FactsArena, FactsTimingBreakdown)> {
    let raw_blocks = blocks
        .iter()
        .map(raw_block_from_rpc)
        .collect::<Result<Vec<_>>>()?;
    build_bulk_facts_arena_from_raw_blocks(&raw_blocks, interner, network)
}

fn rpc_digits<'a>(value: &'a str, field: &str) -> Result<&'a str> {
    value
        .strip_prefix("0x")
        .ok_or_else(|| anyhow!("{field} '{value}' lacks its 0x prefix"))
}

fn rpc_u32(value: &str, field: &str) -> Result<u32> {
    u32::from_str_radix(rpc_digits(value, field)?, 16)
        .map_err(|e| anyhow!("{field} '{value}' is no hex u32: {e}"))
}

fn rpc_u64(value: &str, field: &str) -> Result<u64> {
    u64::from_str_radix(rpc_digits(value, field)?, 16)
        .map_err(|e| anyhow!("{field} '{value}' is no hex u64: {e}"))
}

fn rpc_u128(value: &str, field: &str) -> Result<u128> {
    u128::from_str_radix(rpc_digits(value, field)?, 16)
        .map_err(|e| anyhow!("{field} '{value}' is no hex u128: {e}"))
}

fn rpc_bytes(value: &str, field: &str) -> Result<Vec<u8>> {
    hex::decode(rpc_digits(value, field)?)
        .map_err(|e| anyhow!("{field} '{value}' is no hex bytes: {e}"))
}

fn rpc_hash(value: &str, field: &str) -> Result<[u8; 32]> {
    let bytes = rpc_bytes(value, field)?;
    <[u8; 32]>::try_from(bytes.as_slice())
        .map_err(|_| anyhow!("{field} '{value}' is {} bytes, not 32", bytes.len()))
}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    mod canonical_scripts {
        use super::*;
        use ckb_types::{bytes::Bytes, packed};

        fn script(code_hash: [u8; 32], hash_type: u8, args: &[u8]) -> packed::Script {
            packed::Script::new_builder()
                .code_hash(code_hash.pack())
                .hash_type(packed::Byte::new(hash_type))
                .args(Bytes::from(args.to_vec()).pack())
                .build()
        }

        fn block_with_output(
            lock: packed::Script,
            type_script: Option<packed::Script>,
        ) -> RawCkbBlock {
            let output = packed::CellOutput::new_builder()
                .capacity(packed::Uint64::from_slice(&500_00000000u64.to_le_bytes()).unwrap())
                .lock(lock)
                .type_(type_script.pack())
                .build();
            let tx = packed::Transaction::new_builder()
                .raw(
                    packed::RawTransaction::new_builder()
                        .outputs(packed::CellOutputVec::new_builder().push(output).build())
                        .outputs_data(
                            packed::BytesVec::new_builder()
                                .push(Bytes::new().pack())
                                .build(),
                        )
                        .build(),
                )
                .build();
            let block = packed::Block::new_builder()
                .header(
                    packed::Header::new_builder()
                        .raw(packed::RawHeader::new_builder().build())
                        .build(),
                )
                .transactions(packed::TransactionVec::new_builder().push(tx).build())
                .build();
            RawCkbBlock {
                block: block.into_view(),
                cycles: Vec::new(),
            }
        }

        /// Bulk keys the indexes by ckb-types' hash of the raw script bytes;
        /// the payload built from the same facts re-derives the hashes from
        /// its fields. For a real (canonical) block they are the same bytes.
        #[test]
        fn bulk_index_key_hashes_equal_the_payload_derived_hashes() {
            let secp: [u8; 32] = crate::rpc::parse_hex_to_bytes(
                "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8",
            )
            .try_into()
            .unwrap();
            let sudt: [u8; 32] = crate::rpc::parse_hex_to_bytes(
                "0x5e7a36a77e68eecc013dfa2fe6a23f3b6c344b04005808694ae6dd45eea4cfd5",
            )
            .try_into()
            .unwrap();
            let raw = block_with_output(
                script(secp, 1, &[0x11; 20]),
                Some(script(sudt, 1, &[0x22; 32])),
            );
            let interner = IdentityInterner::default();
            let (_, _, cells) = parse_block_to_facts(&raw, &interner, Network::Mainnet).unwrap();
            assert_eq!(cells.len(), 1);
            let view = interner.snapshot_for_reads();
            let info = super::super::super::cell_facts_to_live_cell_info(&cells[0], &view).unwrap();
            assert_eq!(
                view.resolve_bytes(cells[0].lock_script_hash_id),
                info.lock_script_hash().as_slice()
            );
            assert_eq!(
                view.resolve_bytes(cells[0].type_script_hash_id.unwrap()),
                info.type_script_hash().unwrap().as_slice()
            );
        }

        /// A Script table with a fourth field is valid Molecule in compatible
        /// mode and hashes differently from its three fields: bulk refuses it
        /// with its location instead of indexing it under that hash.
        #[test]
        fn non_canonical_script_bytes_fail_with_their_location() {
            let mut bytes = Vec::new();
            let total_size: u32 = 20 + 32 + 1 + 4 + 5;
            for word in [total_size, 20, 52, 53, 57] {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
            bytes.extend_from_slice(&[0x9b; 32]); // code_hash
            bytes.push(1); // hash_type
            bytes.extend_from_slice(&0u32.to_le_bytes()); // args: empty
            bytes.extend_from_slice(&1u32.to_le_bytes()); // extra Bytes field
            bytes.push(0xee);
            assert_eq!(bytes.len(), total_size as usize);
            let lock = packed::Script::new_unchecked(Bytes::from(bytes));
            assert!(lock.args().raw_data().is_empty());

            let raw = block_with_output(lock, None);
            let err = parse_block_to_facts(&raw, &IdentityInterner::default(), Network::Mainnet)
                .expect_err("non-canonical script must fail")
                .to_string();
            assert!(
                err.contains("not the canonical Molecule encoding")
                    && err.contains("block=0")
                    && err.contains("tx_index=0")
                    && err.contains("output_index=0"),
                "{err}"
            );

            let raw = block_with_output(
                script([0x9b; 32], 1, &[0x11; 20]),
                Some(packed::Script::new_unchecked(raw_extra_field_type_script())),
            );
            let err = parse_block_to_facts(&raw, &IdentityInterner::default(), Network::Mainnet)
                .expect_err("non-canonical type script must fail")
                .to_string();
            assert!(
                err.contains("type script") && err.contains("output_index=0"),
                "{err}"
            );
        }

        /// A type script with an extra field, built the same way.
        fn raw_extra_field_type_script() -> Bytes {
            let mut bytes = Vec::new();
            for word in [62u32, 20, 52, 53, 57] {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
            bytes.extend_from_slice(&[0x5e; 32]);
            bytes.push(1);
            bytes.extend_from_slice(&0u32.to_le_bytes());
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.push(0xee);
            Bytes::from(bytes)
        }
    }

    #[test]
    fn witness_has_das_binary_prefix_detects_das() {
        // "das" + 4 bytes action_data_type + at least 1 more byte
        let mut witness = b"das".to_vec();
        witness.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
        witness.push(0xFF);
        assert!(witness_has_das_binary_prefix(&witness));
    }

    #[test]
    fn witness_has_das_binary_prefix_rejects_short() {
        let witness = b"das\x00\x00\x00\x00";
        assert!(!witness_has_das_binary_prefix(witness));
    }

    #[test]
    fn witness_has_das_binary_prefix_rejects_non_das() {
        let witness = b"xyz\x00\x00\x00\x00\xFF";
        assert!(!witness_has_das_binary_prefix(witness));
    }

    #[test]
    fn classify_unregistered_code_hash_is_plain() {
        // The historical "no type script" case reduces to Plain at the call site;
        // the classifier itself maps any unregistered code_hash to Plain.
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &[0u8; 32], -1),
            CellSemanticTag::Plain
        );
    }

    #[test]
    fn classify_dao_cell() {
        let hash = hex::decode("82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e")
            .unwrap();
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 1),
            CellSemanticTag::Dao
        );
    }

    // -----------------------------------------------------------------------
    // parse_binary_udt_amount tests
    // -----------------------------------------------------------------------

    #[test]
    fn parse_binary_udt_amount_sudt_valid() {
        let data = 42u128.to_le_bytes().to_vec();
        let result = parse_binary_udt_amount(CellSemanticTag::Sudt, &data, &[0xAA; 32], 0).unwrap();
        assert_eq!(result, Some(42));
    }

    #[test]
    fn parse_binary_udt_amount_xudt_valid() {
        let data = 99u128.to_le_bytes().to_vec();
        let result = parse_binary_udt_amount(CellSemanticTag::Xudt, &data, &[0xAA; 32], 0).unwrap();
        assert_eq!(result, Some(99));
    }

    #[test]
    fn parse_binary_udt_amount_xudt_short_data_returns_none() {
        let data = vec![0u8; 8];
        let result = parse_binary_udt_amount(CellSemanticTag::Xudt, &data, &[0xAA; 32], 0).unwrap();
        assert_eq!(result, None);
    }

    #[test]
    fn parse_binary_udt_amount_sudt_short_data_returns_none() {
        // A cell tagged sUDT but with data too short for a u128 amount (a non-standard
        // on-chain cell, e.g. testnet ~block 988318) must be tolerated, not fail-fast
        // the whole bulk sync — matching the xUDT branch above.
        let data = vec![0u8; 8];
        let result = parse_binary_udt_amount(CellSemanticTag::Sudt, &data, &[0xAA; 32], 0).unwrap();
        assert_eq!(result, None);
    }

    /// Lane "compatible amount" (1a): a cell of a deployment of the
    /// registry's xUDT-compatible list has the xUDT layout, so its first 16
    /// bytes are its amount, as an xUDT cell's are; shorter data is no amount.
    /// The bulk path read no amount for any compatible cell (a `_` arm), and a
    /// bulk-synced RUSD, ccBTC or wCKB had no token row, holder or transfer.
    #[test]
    fn parse_binary_udt_amount_xudt_compatible_reads_the_xudt_layout() {
        let mut data = 77u128.to_le_bytes().to_vec();
        assert_eq!(
            parse_binary_udt_amount(CellSemanticTag::XudtCompatible, &data, &[0xAA; 32], 0)
                .unwrap(),
            Some(77)
        );
        data.extend_from_slice(&[0xEE; 4]); // extension data after the amount
        assert_eq!(
            parse_binary_udt_amount(CellSemanticTag::XudtCompatible, &data, &[0xAA; 32], 0)
                .unwrap(),
            Some(77)
        );
        assert_eq!(
            parse_binary_udt_amount(CellSemanticTag::XudtCompatible, &[0u8; 15], &[0xAA; 32], 0)
                .unwrap(),
            None
        );
    }

    const SECP256K1_CODE_HASH: &str =
        "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";

    /// One JSON-RPC block a node serves (its first transaction the cellbase):
    /// block 100, a cellbase, then one transaction with `outputs`.
    fn json_block_with_outputs(
        outputs: Vec<(crate::rpc::CellOutput, Vec<u8>)>,
    ) -> crate::rpc::BlockResponseWithCycles {
        use crate::rpc::{BlockView, CellInput, HeaderView, OutPoint, Script, TransactionView};
        let hex = |bytes: &[u8]| format!("0x{}", hex::encode(bytes));
        let secp = Script {
            code_hash: SECP256K1_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: hex(&[0x11; 20]),
        };
        let cellbase = TransactionView {
            hash: hex(&[0xc1; 32]),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![CellInput {
                since: "0x64".to_string(),
                previous_output: OutPoint {
                    tx_hash: hex(&[0; 32]),
                    index: "0xffffffff".to_string(),
                },
            }],
            outputs: vec![crate::rpc::CellOutput {
                capacity: "0x174876e800".to_string(),
                lock: secp.clone(),
                type_: None,
            }],
            outputs_data: vec!["0x".to_string()],
            witnesses: vec![crate::sync::TEST_CELLBASE_WITNESS.to_string()],
        };
        let (outputs, outputs_data): (Vec<_>, Vec<_>) = outputs
            .into_iter()
            .map(|(output, data)| (output, hex(&data)))
            .unzip();
        let tx = TransactionView {
            hash: hex(&[0xd1; 32]),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![CellInput {
                since: "0x0".to_string(),
                previous_output: OutPoint {
                    tx_hash: hex(&[0xb0; 32]),
                    index: "0x0".to_string(),
                },
            }],
            outputs,
            outputs_data,
            witnesses: vec!["0x".to_string()],
        };
        crate::rpc::BlockResponseWithCycles {
            block: BlockView {
                header: HeaderView {
                    version: "0x0".to_string(),
                    compact_target: "0x1a08a97e".to_string(),
                    timestamp: "0x18c7b3b2b00".to_string(),
                    number: "0x64".to_string(),
                    epoch: "0x7080006000028".to_string(),
                    parent_hash: hex(&[0x11; 32]),
                    transactions_root: hex(&[0x22; 32]),
                    proposals_hash: hex(&[0x33; 32]),
                    extra_hash: hex(&[0x44; 32]),
                    dao: hex(&[0; 32]),
                    nonce: "0x1".to_string(),
                    hash: hex(&[0x55; 32]),
                },
                uncles: vec![],
                transactions: vec![cellbase, tx],
                proposals: vec![],
            },
            cycles: None,
        }
    }

    /// Lane "compatible amount" (1d): the facts a cell of each UDT kind gets
    /// from this builder by two of its callers, the bulk sync's own (the
    /// node's molecule block) and the one the facts-only test seams call
    /// ([`build_bulk_facts_arena_from_rpc_blocks`], the JSON-RPC block through
    /// the converter): the same tag, amount and protocol facts. A compatible
    /// deployment has the xUDT layout (resync fix round 4, item 1: "the xUDT
    /// layout, its own standard"), so its amount is its first 16 bytes and an
    /// extension its args name is read as an xUDT's is, by the live rule
    /// (`token_helpers::extract_xudt_extension_scripts`).
    ///
    /// When it was written the seams ran a second builder (`pipeline`, over
    /// the JSON fields), and this test held the two side by side: before the
    /// fix this builder read no compatible amount and the seams' builder read
    /// no compatible extension, two spellings of the xUDT layout, each wrong
    /// about one half. Lane "bulk seams" removed the second builder; the
    /// seams' half of the assertion now runs the function the facts-only
    /// seams call, which is this builder behind the converter (the test keeps
    /// its name).
    #[test]
    fn both_facts_builders_read_every_udt_kind_alike_and_a_compatible_cell_as_the_xudt_layout() {
        use crate::rpc::{CellOutput, Script};
        use crate::sync::bulk_build::facts::CellProtocolFacts;
        use ckb_types::{bytes::Bytes, packed};

        let hex = |bytes: &[u8]| format!("0x{}", hex::encode(bytes));
        let (compatible_code, compatible_hash_type) =
            crate::parser::registry::a_compatible_pair_for_test();
        let compatible = |args: &[u8]| Script {
            code_hash: hex(&compatible_code),
            hash_type: ckbadger_common::hash_type_label(compatible_hash_type)
                .expect("a CKB hash type")
                .to_string(),
            args: hex(args),
        };
        let xudt = |args: &[u8]| Script {
            code_hash: crate::parser::udt::XUDT_CODE_HASH_TYPE_MAINNET.to_string(),
            hash_type: "type".to_string(),
            args: hex(args),
        };
        let sudt = Script {
            code_hash: crate::parser::udt::SUDT_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: hex(&[0x5a; 32]),
        };
        // RFC-0052 flags 0x1: the owner lock hash, the flags, then the
        // extension scripts as a molecule ScriptVec.
        let extension_args = [0x7e; 20];
        let extension = packed::Script::new_builder()
            .code_hash([0x3c; 32].pack())
            .hash_type(packed::Byte::new(1))
            .args(Bytes::from(extension_args.to_vec()).pack())
            .build();
        let mut extended_args = vec![0x5c; 32];
        extended_args.extend_from_slice(&1u32.to_le_bytes());
        // A one-item molecule dynvec (the xUDT schema's ScriptVec; ckb-types
        // has none): total size, the item's offset, the item.
        let item = extension.as_slice();
        extended_args.extend_from_slice(&(8 + item.len() as u32).to_le_bytes());
        extended_args.extend_from_slice(&8u32.to_le_bytes());
        extended_args.extend_from_slice(item);
        let lock = Script {
            code_hash: SECP256K1_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: hex(&[0x22; 20]),
        };
        let typed = |type_script: Script, data: Vec<u8>| {
            (
                CellOutput {
                    capacity: "0x34e62ce00".to_string(),
                    lock: lock.clone(),
                    type_: Some(type_script),
                },
                data,
            )
        };
        let amount = |units: u128| units.to_le_bytes().to_vec();
        let block = json_block_with_outputs(vec![
            typed(sudt, amount(11)),
            typed(xudt(&[0x5c; 32]), amount(22)),
            typed(compatible(&[0x5c; 32]), amount(33)),
            typed(compatible(&[0x5c; 32]), vec![1, 2, 3, 4, 5, 6, 7, 8]),
            typed(compatible(&extended_args), amount(44)),
            typed(xudt(&extended_args), amount(55)),
        ]);

        let seams = build_bulk_facts_arena_from_rpc_blocks(
            std::slice::from_ref(&block),
            &IdentityInterner::default(),
            Network::Mainnet,
        )
        .expect("the seams' way into the facts builder")
        .0;
        let bulk = build_bulk_facts_arena_from_raw_blocks(
            &[raw_block_from_rpc(&block).expect("a block a node serves")],
            &IdentityInterner::default(),
            Network::Mainnet,
        )
        .expect("the bulk sync's facts builder")
        .0;
        let facts = |arena: &crate::sync::bulk_build::facts::FactsArena| {
            arena.cells[1..]
                .iter()
                .map(|cell| {
                    (
                        cell.semantic_tag,
                        cell.udt_amount,
                        cell.protocol_facts.clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let extensions = Some(CellProtocolFacts::XudtExtensions(vec![
            extension_args.to_vec()
        ]));
        let expected = vec![
            (CellSemanticTag::Sudt, Some(11), None),
            (CellSemanticTag::Xudt, Some(22), None),
            (CellSemanticTag::XudtCompatible, Some(33), None),
            (CellSemanticTag::XudtCompatible, None, None),
            (
                CellSemanticTag::XudtCompatible,
                Some(44),
                extensions.clone(),
            ),
            (CellSemanticTag::Xudt, Some(55), extensions),
        ];
        let live_rule =
            crate::sync::token_helpers::extract_xudt_extension_scripts(&extended_args, &[])
                .expect("the live rule reads the args' extension");
        assert_eq!(
            live_rule
                .into_iter()
                .map(|script| script.args)
                .collect::<Vec<_>>(),
            vec![extension_args.to_vec()],
            "the live rule's extension args"
        );
        assert_eq!(
            (facts(&bulk), facts(&seams)),
            (expected.clone(), expected),
            "(the bulk sync's way in, the seams' way in)"
        );
    }

    /// Round 2, B2: for every tag, its data holds an amount exactly when the
    /// tag is a UDT tag (`CellSemanticTag::udt_standard`, the one statement
    /// the amount rule reads), and data shorter than an amount holds none.
    ///
    /// What it pins (round 3): since B1 the first half is true by
    /// construction (the function returns none exactly when `udt_standard()`
    /// is none), so it guards no tag's classification. What it still pins is
    /// each standard's arms: 16 bytes are the amount, 15 bytes are none, for
    /// sUDT, xUDT and xUDT-compatible alike.
    #[test]
    fn a_tags_data_holds_an_amount_exactly_when_the_tag_is_a_udt_tag() {
        let data = 5u128.to_le_bytes();
        for &tag in CellSemanticTag::ALL {
            let read = parse_binary_udt_amount(tag, &data, &[0xAA; 32], 0).unwrap();
            assert_eq!(read.is_some(), tag.udt_standard().is_some(), "{tag:?}");
            if read.is_some() {
                assert_eq!(read, Some(5), "{tag:?}");
            }
            assert_eq!(
                parse_binary_udt_amount(tag, &data[..15], &[0xAA; 32], 0).unwrap(),
                None,
                "{tag:?}: 15 bytes"
            );
        }
    }

    /// Round 2, B4: the tag a registered pair classifies to has the standard
    /// the pair rule gives it (`UdtParser::is_udt_code_hash_bytes`), for every
    /// pair the registry knows by every hash type and for a pair of the
    /// compatible list.
    ///
    /// What is its own (round 3, the doc corrected): a compatible pair tagged
    /// as the canonical xUDT through `CellSemanticTag::of_udt` is also caught
    /// by `facts::every_udt_tag_maps_to_its_standard_and_back` (`of_udt` must
    /// invert the table); only such a mis-tag made by a short-circuit inside
    /// `code_hash_to_semantic_tag`, before `of_udt`, is this test's alone. Its
    /// real addition is the other direction: no non-UDT arm of the registry
    /// match yields a UDT tag, and no UDT pair falls through to a non-UDT one.
    #[test]
    fn every_registered_pairs_tag_has_the_standard_its_pair_runs() {
        let network = crate::parser::registry::Network::Mainnet;
        let (compatible_code, compatible_hash_type) =
            crate::parser::registry::a_compatible_pair_for_test();
        let mut pairs: Vec<(Vec<u8>, i16)> = PROTOCOL_REGISTRY
            .protocol_pairs_on(network)
            .flat_map(|((code_hash, _), _)| {
                [0i16, 1, 2, 4].map(|hash_type| (code_hash.to_vec(), hash_type))
            })
            .collect();
        pairs.push((compatible_code.to_vec(), i16::from(compatible_hash_type)));
        let mut standards = std::collections::BTreeSet::new();
        for (code_hash, hash_type) in pairs {
            let by_tag =
                code_hash_to_semantic_tag(Network::Mainnet, &code_hash, hash_type).udt_standard();
            let by_pair = UdtParser::is_udt_code_hash_bytes(network, &code_hash, hash_type);
            assert_eq!(
                by_tag,
                by_pair,
                "0x{} by hash type {hash_type}",
                hex::encode(&code_hash)
            );
            if let Some(standard) = by_pair {
                standards.insert(standard.as_str());
            }
        }
        assert_eq!(
            standards.into_iter().collect::<Vec<_>>(),
            vec!["sudt", "xudt", "xudt_compatible"],
            "every standard is among the pairs"
        );
    }

    /// Round 3, B: the registry's own statement of which scripts are tokens,
    /// every pair of every entry of category `udt` (sUDT and xUDT among them,
    /// by THE pair rule, both networks; `registry::udt_category_pairs_for_test`),
    /// held to the production facts builder: a cell of each pair whose data is
    /// 16 bytes has that amount. This is 1d
    /// (`both_facts_builders_read_every_udt_kind_alike_and_a_compatible_cell_as_the_xudt_layout`)
    /// over the registry instead of over a hand list of kinds, and it is the
    /// test that catches a tag declared for a token family with
    /// `udt_standard() == None` (that family's cells would have no amount
    /// here), as long as the family is registered with category `udt`.
    #[test]
    fn every_udt_category_pair_has_its_amount_through_the_production_builder() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::rpc::{CellOutput, Script};
        let pairs = crate::parser::registry::udt_category_pairs_for_test(network);
        for slug in ["simple-udt", "xudt", "stable-asset"] {
            assert!(
                pairs.iter().any(|(listed, ..)| listed == slug),
                "{slug} is in the registry's udt category: {pairs:?}"
            );
        }
        let hex = |bytes: &[u8]| format!("0x{}", hex::encode(bytes));
        let lock = Script {
            code_hash: SECP256K1_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: hex(&[0x22; 20]),
        };
        let outputs = pairs
            .iter()
            .enumerate()
            .map(|(place, (_, code_hash, hash_type))| {
                (
                    CellOutput {
                        capacity: "0x34e62ce00".to_string(),
                        lock: lock.clone(),
                        type_: Some(Script {
                            code_hash: hex(code_hash),
                            hash_type: ckbadger_common::hash_type_label(*hash_type)
                                .expect("a CKB hash type")
                                .to_string(),
                            args: hex(&[0x5c; 32]),
                        }),
                    },
                    (place as u128 + 1).to_le_bytes().to_vec(),
                )
            })
            .collect();
        let block = json_block_with_outputs(outputs);
        let arena = build_bulk_facts_arena_from_raw_blocks(
            &[raw_block_from_rpc(&block).expect("a block a node serves")],
            &IdentityInterner::default(),
            Network::Mainnet,
        )
        .expect("the bulk sync's facts builder")
        .0;
        // `arena.cells[0]` is the cellbase's output.
        for (place, (slug, code_hash, hash_type)) in pairs.iter().enumerate() {
            let cell = &arena.cells[place + 1];
            assert_eq!(
                cell.udt_amount,
                Some(place as u128 + 1),
                "{slug} 0x{} by hash type {hash_type}: tag {:?}",
                hex::encode(code_hash),
                cell.semantic_tag
            );
        }
    }

    /// The JSON of a block a node serves, every field the converter reads
    /// set: block 100, one uncle with a proposal, a proposal, the cellbase and
    /// one transaction with a code and a dep-group cell dep, a header dep, a
    /// typed and an untyped output and two witnesses. Its hashes are names,
    /// not digests, as a fixture's are.
    fn converter_fixture_json() -> serde_json::Value {
        let h = |byte: u8| format!("0x{}", hex::encode([byte; 32]));
        let header = |number: u64, hash: u8| {
            serde_json::json!({
                "version": "0x0",
                "compact_target": "0x1a08a97e",
                "timestamp": "0x18c7b3b2b00",
                "number": format!("0x{number:x}"),
                "epoch": "0x7080006000028",
                "parent_hash": h(0x11),
                "transactions_root": h(0x22),
                "proposals_hash": h(0x33),
                "extra_hash": h(0x44),
                "dao": h(0x01),
                "nonce": "0x1f",
                "hash": h(hash),
            })
        };
        let lock = serde_json::json!({
            "code_hash": SECP256K1_CODE_HASH, "hash_type": "type", "args": format!("0x{}", "11".repeat(20)),
        });
        serde_json::json!({
            "header": header(100, 0x55),
            "uncles": [{ "header": header(99, 0x56), "proposals": ["0x0102030405060708090a"] }],
            "transactions": [
                {
                    "version": "0x0", "cell_deps": [], "header_deps": [],
                    "inputs": [{ "since": "0x64", "previous_output": { "tx_hash": h(0), "index": "0xffffffff" } }],
                    "outputs": [{ "capacity": "0x174876e800", "lock": lock, "type": null }],
                    "outputs_data": ["0x"],
                    "witnesses": [crate::sync::TEST_CELLBASE_WITNESS],
                    "hash": h(0xc1),
                },
                {
                    "version": "0x0",
                    "cell_deps": [
                        { "out_point": { "tx_hash": h(0xd0), "index": "0x0" }, "dep_type": "code" },
                        { "out_point": { "tx_hash": h(0xd1), "index": "0x2" }, "dep_type": "dep_group" },
                    ],
                    "header_deps": [h(0xe0)],
                    "inputs": [{ "since": "0x0", "previous_output": { "tx_hash": h(0xb0), "index": "0x1" } }],
                    "outputs": [
                        {
                            "capacity": "0x34e62ce00", "lock": lock,
                            "type": { "code_hash": crate::parser::udt::XUDT_CODE_HASH_TYPE_MAINNET, "hash_type": "type", "args": h(0x5c) },
                        },
                        { "capacity": "0x2540be400", "lock": lock, "type": null },
                    ],
                    "outputs_data": [format!("0x{}", hex::encode(9u128.to_le_bytes())), "0x"],
                    "witnesses": ["0x", "0xabcd"],
                    "hash": h(0xd2),
                },
            ],
            "proposals": ["0x0a0b0c0d0e0f10111213"],
        })
    }

    /// Round 2, C: the converter against the node's own types. One JSON
    /// block, read as the indexer's RPC block and as `ckb-jsonrpc-types`'
    /// block: the converter's molecule block is byte for byte the block the
    /// node's types pack from the same JSON, its block, uncle and transaction
    /// hashes are the ones the JSON states (the node's conversion,
    /// `core::BlockView::from`, computes others), and the cycles are read
    /// per transaction.
    #[test]
    fn the_converter_packs_the_nodes_block_and_keeps_the_stated_hashes() {
        let json = converter_fixture_json();
        let ours: crate::rpc::BlockResponseWithCycles = serde_json::from_value(
            serde_json::json!({ "block": json.clone(), "cycles": ["0x10"] }),
        )
        .unwrap();
        let node: ckb_jsonrpc_types::BlockView = serde_json::from_value(json).unwrap();

        let raw = raw_block_from_rpc(&ours).expect("a block a node serves");
        let packed: ckb_types::packed::Block = ckb_jsonrpc_types::Block {
            header: node.header.inner.clone(),
            uncles: node
                .uncles
                .iter()
                .map(|uncle| ckb_jsonrpc_types::UncleBlock {
                    header: uncle.header.inner.clone(),
                    proposals: uncle.proposals.clone(),
                })
                .collect(),
            transactions: node
                .transactions
                .iter()
                .map(|tx| tx.inner.clone())
                .collect(),
            proposals: node.proposals.clone(),
            extension: None,
        }
        .into();
        assert_eq!(
            hex::encode(raw.block.data().as_slice()),
            hex::encode(packed.as_slice()),
            "the molecule block"
        );

        let stated = |hash: &ckb_types::H256| -> [u8; 32] { hash.0 };
        let block_hash: [u8; 32] = raw.block.hash().unpack();
        assert_eq!(block_hash, stated(&node.header.hash));
        let uncle_hashes: Vec<[u8; 32]> = raw
            .block
            .uncle_hashes()
            .into_iter()
            .map(|hash| hash.unpack())
            .collect();
        assert_eq!(uncle_hashes, vec![stated(&node.uncles[0].header.hash)]);
        let tx_hashes: Vec<[u8; 32]> = raw
            .block
            .transactions()
            .iter()
            .map(|tx| tx.hash().unpack())
            .collect();
        assert_eq!(
            tx_hashes,
            node.transactions
                .iter()
                .map(|tx| stated(&tx.hash))
                .collect::<Vec<_>>()
        );
        let computed: [u8; 32] = ckb_types::core::BlockView::from(node.clone())
            .hash()
            .unpack();
        assert_ne!(
            computed, block_hash,
            "the node's own conversion computes the hash, so it is no fixture's way in"
        );
        assert_eq!(raw.cycles, vec![Some(16)]);
    }

    /// Round 2, C: every strict-field error of the converter, raised once,
    /// naming its field and value.
    #[test]
    fn the_converter_refuses_each_field_a_node_could_not_serve() {
        let cases: [(&str, serde_json::Value, &str); 10] = [
            (
                "/block/header/version",
                "0xzz".into(),
                "header.version '0xzz' is no hex u32",
            ),
            (
                "/block/header/timestamp",
                "18c7b3b2b00".into(),
                "header.timestamp '18c7b3b2b00' lacks its 0x prefix",
            ),
            (
                "/block/header/nonce",
                "0xg".into(),
                "header.nonce '0xg' is no hex u128",
            ),
            (
                "/block/header/dao",
                format!("0x{}", "01".repeat(31)).into(),
                "is 31 bytes, not 32",
            ),
            (
                "/block/transactions/1/hash",
                "0xabc".into(),
                "tx.hash '0xabc' is no hex bytes",
            ),
            (
                "/block/proposals/0",
                "0x0102".into(),
                "block.proposals is no 10-byte proposal id: '0x0102'",
            ),
            (
                "/block/transactions/1/outputs/0/lock/hash_type",
                "lock".into(),
                "output.lock hash type 'lock' is no CKB hash type",
            ),
            (
                "/block/transactions/1/cell_deps/0/dep_type",
                "code_group".into(),
                "cell dep type 'code_group' is no CKB dep type",
            ),
            (
                "/block/transactions/1/inputs/0/previous_output/index",
                "0x100000000".into(),
                "input.previous_output '0x100000000' is no hex u32",
            ),
            ("/cycles/0", "0x".into(), "cycles '0x' is no hex u64"),
        ];
        for (pointer, value, expected) in cases {
            let mut json =
                serde_json::json!({ "block": converter_fixture_json(), "cycles": ["0x10"] });
            *json
                .pointer_mut(pointer)
                .unwrap_or_else(|| panic!("{pointer}")) = value;
            let block: crate::rpc::BlockResponseWithCycles = serde_json::from_value(json).unwrap();
            let error = raw_block_from_rpc(&block)
                .err()
                .unwrap_or_else(|| panic!("{pointer}: accepted"))
                .to_string();
            assert!(error.contains(expected), "{pointer}: {error}");
        }
    }

    /// Lane "bulk seams": the converter refuses a block whose cellbase is not
    /// its first transaction, or not its only one, naming the block and the
    /// transaction. A fixture of a bulk test held such a block (an update as a
    /// block's only transaction): the builder read the update as the cellbase
    /// (`the_builder_reads_the_first_transaction_as_the_cellbase_by_its_position`),
    /// the cell it spent stayed live, and the test passed without seeing it.
    #[test]
    fn the_converter_refuses_a_block_whose_cellbase_is_not_its_first_transaction_alone() {
        fn h(byte: u8) -> String {
            format!("0x{}", hex::encode([byte; 32]))
        }
        fn null_input() -> serde_json::Value {
            serde_json::json!({
                "since": "0x0",
                "previous_output": { "tx_hash": h(0), "index": "0xffffffff" },
            })
        }
        fn spending_input() -> serde_json::Value {
            serde_json::json!({
                "since": "0x0",
                "previous_output": { "tx_hash": h(0xb0), "index": "0x0" },
            })
        }
        let convert = |change: &dyn Fn(&mut serde_json::Value)| {
            let mut block = converter_fixture_json();
            change(&mut block);
            let block: crate::rpc::BlockResponseWithCycles =
                serde_json::from_value(serde_json::json!({ "block": block, "cycles": null }))
                    .unwrap();
            raw_block_from_rpc(&block).map(|raw| raw.block.transactions().len())
        };
        // The fixture is block 100: the cellbase 0xc1… and the transaction 0xd2….
        assert_eq!(convert(&|_| {}).expect("a block a node serves"), 2);

        let first_is_no_cellbase = |hash: u8| {
            format!(
                "the first transaction of block 100 ({}) is no cellbase",
                h(hash)
            )
        };
        type Change = Box<dyn Fn(&mut serde_json::Value)>;
        let cases: Vec<(&str, Change, String)> = vec![
            (
                "the transaction first, the cellbase after it",
                Box::new(|block| {
                    block["transactions"].as_array_mut().unwrap().reverse();
                }),
                first_is_no_cellbase(0xd2),
            ),
            (
                "the first transaction spends output 0 of the zero hash",
                Box::new(|block| {
                    block["transactions"][0]["inputs"][0]["previous_output"]["index"] =
                        "0x0".into();
                }),
                first_is_no_cellbase(0xc1),
            ),
            (
                "the first transaction spends output 0xffffffff of a transaction",
                Box::new(|block| {
                    block["transactions"][0]["inputs"][0]["previous_output"]["tx_hash"] =
                        h(0xb0).into();
                }),
                first_is_no_cellbase(0xc1),
            ),
            (
                "the first transaction spends a cell beside the null out point",
                Box::new(|block| {
                    block["transactions"][0]["inputs"]
                        .as_array_mut()
                        .unwrap()
                        .push(spending_input());
                }),
                first_is_no_cellbase(0xc1),
            ),
            (
                "the first transaction has no input",
                Box::new(|block| {
                    block["transactions"][0]["inputs"] = serde_json::json!([]);
                }),
                first_is_no_cellbase(0xc1),
            ),
            (
                "a second cellbase",
                Box::new(|block| {
                    block["transactions"][1]["inputs"] = serde_json::json!([null_input()]);
                }),
                format!(
                    "transaction 1 of block 100 ({}) is a second cellbase",
                    h(0xd2)
                ),
            ),
            (
                "no transaction",
                Box::new(|block| {
                    block["transactions"] = serde_json::json!([]);
                }),
                "block 100 holds no transaction".to_string(),
            ),
        ];
        for (case, change, expected) in cases {
            let error = convert(change.as_ref())
                .err()
                .unwrap_or_else(|| panic!("{case}: accepted"))
                .to_string();
            assert!(error.contains(&expected), "{case}: {error}");
        }

        // A caller behind the converter refuses with it: the function the
        // facts-only seams call. (`apply_seam_blocks`, the converter's other
        // caller, hands every block to the same converter.)
        let mut block = converter_fixture_json();
        block["transactions"].as_array_mut().unwrap().reverse();
        let block: crate::rpc::BlockResponseWithCycles =
            serde_json::from_value(serde_json::json!({ "block": block, "cycles": null })).unwrap();
        let error = build_bulk_facts_arena_from_rpc_blocks(
            std::slice::from_ref(&block),
            &IdentityInterner::default(),
            Network::Mainnet,
        )
        .expect_err("the seams refuse the block")
        .to_string();
        assert!(error.contains(&first_is_no_cellbase(0xd2)), "{error}");
    }

    /// Why the converter holds the cellbase to its place: this builder tells
    /// the cellbase by its position alone, as the node's blocks let it. Of
    /// two transactions that each spend the same kind of input, the first is
    /// read as the cellbase and none of its inputs is resolved; the second's
    /// is. No node serves a block whose first transaction spends a cell, so a
    /// sync never meets one; a fixture that did reach the builder had its
    /// spent cell stay live.
    #[test]
    fn the_builder_reads_the_first_transaction_as_the_cellbase_by_its_position() {
        use ckb_types::packed;
        let spending = packed::CellInput::new_builder()
            .previous_output(
                packed::OutPoint::new_builder()
                    .tx_hash([0xb0; 32].pack())
                    .index(0u32.pack())
                    .build(),
            )
            .build();
        let tx = packed::Transaction::new_builder()
            .raw(
                packed::RawTransaction::new_builder()
                    .inputs(packed::CellInputVec::new_builder().push(spending).build())
                    .build(),
            )
            .build();
        // Block 0: the one block whose cellbase witness the builder does not read.
        let block = packed::Block::new_builder()
            .header(
                packed::Header::new_builder()
                    .raw(packed::RawHeader::new_builder().build())
                    .build(),
            )
            .transactions(
                packed::TransactionVec::new_builder()
                    .push(tx.clone())
                    .push(tx)
                    .build(),
            )
            .build();
        let raw = RawCkbBlock {
            block: block.into_view(),
            cycles: vec![],
        };
        let (_, txs, _) =
            parse_block_to_facts(&raw, &IdentityInterner::default(), Network::Mainnet).unwrap();
        assert_eq!(
            txs.iter()
                .map(|tx| (tx.is_cellbase, tx.inputs_count, tx.input_outpoints.len()))
                .collect::<Vec<_>>(),
            vec![(true, 1, 0), (false, 1, 1)],
            "(is the cellbase, inputs, inputs to resolve)"
        );
    }

    #[test]
    fn parse_binary_udt_amount_plain_returns_none() {
        let result = parse_binary_udt_amount(CellSemanticTag::Plain, &[], &[0xAA; 32], 0).unwrap();
        assert_eq!(result, None);
    }

    // -----------------------------------------------------------------------
    // A built cell's DAO state and a built transaction's cycles. These four
    // tests pinned the second facts builder's helpers in
    // `sync::pipeline::tests` (`parse_bulk_dao_cell_state`,
    // `parse_bulk_tx_cycles`); lane "bulk seams" removed that builder and
    // moved them here, onto this one, under their names.
    // -----------------------------------------------------------------------

    /// One DAO-typed output holding `data`, in the transaction after the
    /// cellbase (`json_block_with_outputs`: its hash is 0xd1…, the cell is
    /// output 0).
    fn json_block_with_dao_output(data: Vec<u8>) -> crate::rpc::BlockResponseWithCycles {
        use crate::rpc::{CellOutput, Script};
        json_block_with_outputs(vec![(
            CellOutput {
                capacity: format!("0x{:x}", 200_00000000u64),
                lock: Script {
                    code_hash: SECP256K1_CODE_HASH.to_string(),
                    hash_type: "type".to_string(),
                    args: format!("0x{}", "22".repeat(20)),
                },
                type_: Some(Script {
                    code_hash: crate::parser::dao::DAO_CODE_HASH.to_string(),
                    hash_type: "type".to_string(),
                    args: "0x".to_string(),
                }),
            },
            data,
        )])
    }

    #[test]
    fn parse_bulk_dao_cell_state_recognizes_withdraw_request_block_number() {
        let block = json_block_with_dao_output(123u64.to_le_bytes().to_vec());
        let arena = build_bulk_facts_arena_from_rpc_blocks(
            std::slice::from_ref(&block),
            &IdentityInterner::default(),
            Network::Mainnet,
        )
        .expect("dao state")
        .0;
        // `arena.cells[0]` is the cellbase's output.
        let cell = &arena.cells[1];
        assert_eq!(cell.semantic_tag, CellSemanticTag::Dao);

        assert_eq!(
            cell.dao_state,
            Some(DaoCellState::WithdrawRequest {
                deposit_block_number: 123,
            })
        );
    }

    /// Lane X7: a Nervos DAO output of 7 non-zero bytes (a datum a block the
    /// script alone checked can hold) is read, not refused: a cell in no DAO
    /// lifecycle, its length kept.
    #[test]
    fn parse_bulk_dao_cell_state_reads_another_data_length_as_unspendable() {
        let block = json_block_with_dao_output(vec![0x11; 7]);
        let arena = build_bulk_facts_arena_from_rpc_blocks(
            std::slice::from_ref(&block),
            &IdentityInterner::default(),
            Network::Mainnet,
        )
        .expect("a Nervos DAO cell of 7 bytes is read")
        .0;
        let cell = &arena.cells[1];
        assert_eq!(cell.semantic_tag, CellSemanticTag::Dao);
        assert_eq!(
            cell.dao_state,
            Some(DaoCellState::Unspendable { data_len: 7 })
        );
    }

    #[test]
    fn parse_bulk_tx_cycles_excludes_cellbase_and_offsets_correctly() {
        // The cellbase (0xc1…) and one transaction (0xd1…), block 100.
        let mut block = json_block_with_outputs(vec![]);
        // CKB returns cycles for non-cellbase txs only (1 entry for 2 txs)
        block.cycles = Some(vec!["0x1f4".to_string()]);
        let raw = raw_block_from_rpc(&block).expect("a block a node serves");

        let cellbase_hash = [0xc1; 32];
        let tx1_hash = [0xd1; 32];

        // Cellbase (tx_position=0) => None
        let result = parse_binary_tx_cycles(&raw, 0, 100, &cellbase_hash).unwrap();
        assert_eq!(result, None);

        // Non-cellbase tx (tx_position=1) => Some(500) (0x1f4)
        let result = parse_binary_tx_cycles(&raw, 1, 100, &tx1_hash).unwrap();
        assert_eq!(result, Some(500));

        // And the built transactions carry them.
        let arena = build_bulk_facts_arena_from_raw_blocks(
            &[raw],
            &IdentityInterner::default(),
            Network::Mainnet,
        )
        .expect("facts")
        .0;
        assert_eq!(
            arena.txs.iter().map(|tx| tx.cycles).collect::<Vec<_>>(),
            vec![None, Some(500)]
        );
    }

    #[test]
    fn parse_bulk_tx_cycles_detects_length_mismatch() {
        let mut block = json_block_with_outputs(vec![]);
        // Wrong: 2 cycles for 2 txs (should be 1 for non-cellbase only)
        block.cycles = Some(vec!["0x0".to_string(), "0x1f4".to_string()]);
        let raw = raw_block_from_rpc(&block).expect("the converter reads the block");

        let tx1_hash = [0xd1; 32];
        let err = parse_binary_tx_cycles(&raw, 1, 100, &tx1_hash).unwrap_err();
        assert!(err.to_string().contains("cycles length mismatch"));
    }

    // -----------------------------------------------------------------------
    // DAO state mapping tests (DaoParser → DaoCellState)
    // -----------------------------------------------------------------------

    #[test]
    fn dao_deposit_data_maps_to_deposit_state() {
        let data = vec![0u8; 8];
        assert_eq!(DaoParser::phase(&data), DaoPhase::Deposit);
    }

    #[test]
    fn dao_withdraw_request_data_maps_to_withdraw_state() {
        let data = 123u64.to_le_bytes().to_vec();
        assert_eq!(
            DaoParser::phase(&data),
            DaoPhase::Withdrawing { deposit_block: 123 }
        );
    }

    /// Lane X7: a length other than 8 is the third reading (lane B7 refused
    /// it; before that it was `None`).
    #[test]
    fn dao_other_data_length_maps_to_unspendable() {
        let data = vec![0u8; 4];
        assert_eq!(
            DaoParser::phase(&data),
            DaoPhase::Unspendable { data_len: 4 }
        );
    }

    /// Lane X7 (after lane B7's one rule): the bulk sync's facts builder,
    /// where a bulk build first reads a cell, reads a Nervos DAO cell's phase
    /// by the one rule (`DaoParser::phase`): 8 zero bytes a deposit, any other
    /// 8 bytes a withdrawing cell naming its deposit's block, as before; data
    /// of any other length (0, 7, 9, 16 bytes, the lengths a dev chain
    /// committed) a cell in no DAO lifecycle, its length kept.
    #[test]
    fn the_facts_builder_reads_a_dao_cell_by_the_one_rule_and_another_length_as_unspendable() {
        use crate::rpc::{CellOutput, Script};
        let hex = |bytes: &[u8]| format!("0x{}", hex::encode(bytes));
        let dao_output = CellOutput {
            capacity: format!("0x{:x}", 200_00000000u64),
            lock: Script {
                code_hash: SECP256K1_CODE_HASH.to_string(),
                hash_type: "type".to_string(),
                args: hex(&[0x22; 20]),
            },
            type_: Some(Script {
                code_hash: crate::parser::dao::DAO_CODE_HASH.to_string(),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            }),
        };
        // The DAO cell is output 0 of the block's second transaction (block 100).
        let facts = |data: Vec<u8>| {
            let block = json_block_with_outputs(vec![(dao_output.clone(), data)]);
            let raw = raw_block_from_rpc(&block).expect("a block a node serves");
            build_bulk_facts_arena_from_raw_blocks(
                &[raw],
                &IdentityInterner::default(),
                Network::Mainnet,
            )
            .map(|(arena, _)| arena.cells[1].dao_state)
        };

        assert_eq!(facts(vec![0u8; 8]).unwrap(), Some(DaoCellState::Deposit));
        assert_eq!(
            facts(123u64.to_le_bytes().to_vec()).unwrap(),
            Some(DaoCellState::WithdrawRequest {
                deposit_block_number: 123
            })
        );
        for len in [0usize, 7, 9, 16] {
            assert_eq!(
                facts(vec![0u8; len]).unwrap(),
                Some(DaoCellState::Unspendable { data_len: len }),
                "{len} bytes"
            );
        }
    }

    // -----------------------------------------------------------------------
    // code_hash_to_semantic_tag tests
    // -----------------------------------------------------------------------

    #[test]
    fn classify_from_code_hash_plain_without_type() {
        // A cell whose code_hash is not in the registry classifies as Plain.
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &[0u8; 32], 1),
            CellSemanticTag::Plain
        );
    }

    #[test]
    fn classify_from_code_hash_dao() {
        let hash = crate::rpc::parse_hex_to_bytes(crate::parser::dao::DAO_CODE_HASH);
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 1),
            CellSemanticTag::Dao
        );
    }

    #[test]
    fn classify_from_code_hash_sudt() {
        let hash = crate::rpc::parse_hex_to_bytes(crate::parser::udt::SUDT_CODE_HASH);
        // sUDT's mainnet reference is by type; by data it is no sUDT.
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 1),
            CellSemanticTag::Sudt
        );
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 0),
            CellSemanticTag::Plain
        );
    }

    #[test]
    fn classify_from_code_hash_xudt_data1() {
        let hash = crate::rpc::parse_hex_to_bytes(crate::parser::udt::XUDT_CODE_HASH_DATA1);
        // hash_type 2 (data1) → Xudt
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 2),
            CellSemanticTag::Xudt
        );
        // The binary runs by every data hash type; by type it runs nothing
        // registered (resync/protocol-pairs).
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 0),
            CellSemanticTag::Xudt
        );
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 4),
            CellSemanticTag::Xudt
        );
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 1),
            CellSemanticTag::Plain
        );
    }

    #[test]
    fn classify_from_code_hash_xudt_type() {
        let hash = crate::rpc::parse_hex_to_bytes(crate::parser::udt::XUDT_CODE_HASH_TYPE_MAINNET);
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 1),
            CellSemanticTag::Xudt
        );
    }

    #[test]
    fn classify_testnet_xudt_compatible_assets_as_xudt_compatible() {
        // These deployments back the USDI and RUSD verification failures. They
        // use the xUDT amount encoding but have application-specific type-script
        // code hashes declared as UDTs in the bundled script metadata.
        for code_hash in [
            "0xcc9dc33ef234e14bc788c43a4848556a5fb16401a04662fc55db9bb201987037",
            "0x1142755a044bf2ee358cba9f2da187ce928c91cd4dc8692ded0337efa677d21a",
        ] {
            let hash = crate::rpc::parse_hex_to_bytes(code_hash);
            assert_eq!(
                code_hash_to_semantic_tag(Network::Testnet, &hash, 1),
                // re-pinned on purpose (resync fix round 4, item 1): a compatible deployment's standard is its own; it reaches the bulk token owner as the xUDT layout does
                CellSemanticTag::XudtCompatible,
                "xUDT-compatible deployment {code_hash} must reach the bulk token owner"
            );
        }
    }

    #[test]
    fn classify_from_code_hash_spore_mainnet_v2() {
        let hash = crate::rpc::parse_hex_to_bytes(crate::parser::spore::SPORE_CODE_HASH_MAINNET_V2);
        // registered by data1 (resync/protocol-pairs: the pair, not the code hash)
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 2),
            CellSemanticTag::Spore
        );
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 1),
            CellSemanticTag::Plain
        );
    }

    #[test]
    fn classify_from_code_hash_bit_cell_independently() {
        let hash = crate::rpc::parse_hex_to_bytes(
            "0xcfba73b58b6f30e70caed8a999748781b164ef9a1e218424a6fb55ebf641cb33",
        );
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 1),
            CellSemanticTag::BitCell
        );
    }

    #[test]
    fn binary_facts_parse_legacy_testnet_bit_cell_from_failed_sync_transaction() {
        use ckb_types::{bytes::Bytes, packed};

        let code_hash = packed::Byte32::from_slice(&crate::rpc::parse_hex_to_bytes(
            crate::parser::bit_cell::BIT_CELL_CODE_HASH_TESTNET,
        ))
        .unwrap();
        let type_script = packed::Script::new_builder()
            .code_hash(code_hash)
            .hash_type(packed::Byte::new(1))
            .args(Bytes::new().pack())
            .build();
        let output = packed::CellOutput::new_builder()
            .capacity(packed::Uint64::from_slice(&200_00000000u64.to_le_bytes()).unwrap())
            .lock(
                packed::Script::new_builder()
                    .code_hash(packed::Byte32::default())
                    .hash_type(packed::Byte::new(1))
                    .args(Bytes::new().pack())
                    .build(),
            )
            .type_(Some(type_script).pack())
            .build();
        let data = crate::rpc::parse_hex_to_bytes(
            "0x000000003c00000010000000240000002c000000a7d4860aaf1dc83daedf75d6022811d2c2ae250b1b46fc69000000000c00000032303234303530372e626974",
        );
        let tx = packed::Transaction::new_builder()
            .raw(
                packed::RawTransaction::new_builder()
                    .outputs(packed::CellOutputVec::new_builder().push(output).build())
                    .outputs_data(
                        packed::BytesVec::new_builder()
                            .push(Bytes::from(data).pack())
                            .build(),
                    )
                    .build(),
            )
            .build();
        let block = packed::Block::new_builder()
            .header(
                packed::Header::new_builder()
                    .raw(packed::RawHeader::new_builder().build())
                    .build(),
            )
            .transactions(packed::TransactionVec::new_builder().push(tx).build())
            .build();
        let raw = RawCkbBlock {
            block: block.into_view(),
            cycles: Vec::new(),
        };

        let (_, _, cells) =
            parse_block_to_facts(&raw, &IdentityInterner::default(), Network::Testnet)
                .expect("production binary facts path must parse the legacy testnet .bit Cell");
        assert_eq!(cells.len(), 1);
        assert_eq!(cells[0].semantic_tag, CellSemanticTag::BitCell);
        let crate::sync::bulk_build::facts::CellProtocolFacts::BitCell(bit_cell) = cells[0]
            .protocol_facts
            .as_ref()
            .expect(".bit Cell protocol facts")
        else {
            panic!("expected independent .bit Cell facts");
        };
        assert_eq!(bit_cell.account, "20240507.bit");
        assert_eq!(bit_cell.expired_at, 1_778_140_699);
        assert_eq!(
            hex::encode(bit_cell.identity_id),
            "81d34cd1dfc27716073d1018a63712926d8e3ab36345847129d0cc4135d1ffd4"
        );
    }

    #[test]
    fn classify_from_code_hash_cluster() {
        let hash =
            crate::rpc::parse_hex_to_bytes(crate::parser::spore::CLUSTER_CODE_HASH_MAINNET_V2);
        // registered by data1 (resync/protocol-pairs)
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 2),
            CellSemanticTag::Cluster
        );
    }

    #[test]
    fn classify_from_code_hash_dotbit() {
        let hash = crate::rpc::parse_hex_to_bytes(
            "0x4f170a048198408f4f4d36bdbcddcebe7a0ae85244d3ab08fd40a80cbfc70918",
        );
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 1),
            CellSemanticTag::Dotbit
        );
    }

    #[test]
    fn classify_from_code_hash_mnft_issuer() {
        let hash = crate::rpc::parse_hex_to_bytes(
            "0x24b04faf80ded836efc05247778eec4ec02548dab6e2012c0107374aa3f68b81",
        );
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 1),
            CellSemanticTag::Mnft
        );
    }

    /// The Cells Account type script is the only `.cell` script that tags a
    /// cell. The Account Lock, Sale Lock and Price scripts must NOT produce a
    /// DotCell tag: two of them are locks (detected from the lock side) and the
    /// price cell is Phase 2.
    #[test]
    fn classify_from_code_hash_dotcell_account_is_dotcell_and_locks_are_plain() {
        // Each network's reference on its network (re-sync round E, rule 1).
        for (network, hex) in [
            (
                Network::Mainnet,
                crate::parser::test_helpers::real_dotcell::ACCOUNT_TYPE_CODE_HASH_MAINNET,
            ),
            (
                Network::Testnet,
                crate::parser::test_helpers::real_dotcell::ACCOUNT_TYPE_CODE_HASH_TESTNET,
            ),
        ] {
            let hash = crate::rpc::parse_hex_to_bytes(hex);
            assert_eq!(
                code_hash_to_semantic_tag(network, &hash, 1),
                CellSemanticTag::DotCell,
                "Cells Account code_hash {hex} must classify as DotCell in bulk build"
            );
        }
        for hex in [
            crate::parser::test_helpers::real_dotcell::ACCOUNT_LOCK_CODE_HASH_MAINNET,
            crate::parser::test_helpers::real_dotcell::ACCOUNT_LOCK_CODE_HASH_TESTNET,
            crate::parser::test_helpers::real_dotcell::SALE_LOCK_CODE_HASH_MAINNET,
            crate::parser::test_helpers::real_dotcell::SALE_LOCK_CODE_HASH_TESTNET,
            crate::parser::test_helpers::real_dotcell::PRICE_TYPE_CODE_HASH_MAINNET,
            crate::parser::test_helpers::real_dotcell::PRICE_TYPE_CODE_HASH_TESTNET,
        ] {
            let hash = crate::rpc::parse_hex_to_bytes(hex);
            assert_eq!(
                code_hash_to_semantic_tag(Network::Mainnet, &hash, 1),
                CellSemanticTag::Plain,
                "{hex} carries no cell-level semantic tag"
            );
        }
    }

    #[test]
    fn classify_from_code_hash_unknown_type_is_plain() {
        let hash = [0xFF; 32];
        assert_eq!(
            code_hash_to_semantic_tag(Network::Mainnet, &hash, 1),
            CellSemanticTag::Plain
        );
    }

    /// Regression: did:ckb cells must classify as `DidCkb` in the bulk-build
    /// path. This classifier is the ONLY one a from-genesis re-sync exercises,
    /// so a missing arm here silently drops every did:ckb identity even though
    /// the live-sync classifiers handle it.
    #[test]
    fn classify_from_code_hash_did_ckb() {
        // Each network's reference on its network (re-sync round E, rule 1).
        for (network, hex) in [
            (
                Network::Mainnet,
                crate::parser::test_helpers::real_did_ckb::TYPE_CODE_HASH_MAINNET,
            ),
            (
                Network::Testnet,
                crate::parser::test_helpers::real_did_ckb::TYPE_CODE_HASH_TESTNET,
            ),
        ] {
            let hash = crate::rpc::parse_hex_to_bytes(hex);
            assert_eq!(
                code_hash_to_semantic_tag(network, &hash, 1),
                CellSemanticTag::DidCkb,
                "did:ckb code_hash {hex} must classify as DidCkb in bulk build"
            );
        }
    }

    /// PROTO-009: a semantic tag whose protocol facts are discarded leaves the
    /// cells classified but unindexed. The real testnet registration carries a
    /// six-record witness on its ring predecessor and an empty one on the new
    /// name, so this proves the witness is read at each output's OWN index.
    #[test]
    fn binary_facts_emit_dotcell_facts_with_records_for_real_testnet_registration() {
        use crate::parser::test_helpers::real_dotcell as fixture;
        use crate::sync::bulk_build::facts::CellProtocolFacts;
        use ckb_types::packed;
        use ckb_types::prelude::*;

        let block = packed::Block::new_builder()
            .header(
                packed::Header::new_builder()
                    .raw(packed::RawHeader::new_builder().build())
                    .build(),
            )
            .transactions(
                packed::TransactionVec::new_builder()
                    .push(fixture::T2_REGISTER_JOAOM.packed_transaction())
                    .build(),
            )
            .build();
        let raw = RawCkbBlock {
            block: block.into_view(),
            cycles: Vec::new(),
        };

        // A testnet registration: read under the testnet namespace.
        let (_, _, cells) =
            parse_block_to_facts(&raw, &IdentityInterner::default(), Network::Testnet)
                .expect("binary facts must parse the real testnet .cell registration");
        assert_eq!(cells.len(), fixture::T2_REGISTER_JOAOM.outputs.len());
        assert_eq!(cells[0].semantic_tag, CellSemanticTag::DotCell);
        assert_eq!(cells[1].semantic_tag, CellSemanticTag::DotCell);

        match cells[0].protocol_facts.as_ref().expect("out[0] facts") {
            CellProtocolFacts::DotCell(facts) => {
                assert_eq!(facts.name.label, "maria");
                assert_eq!(facts.records.len(), 6);
                assert_eq!(facts.records[0].key, "address.309");
                assert_eq!(
                    facts.namespace_args.to_vec(),
                    crate::rpc::parse_hex_to_bytes(fixture::NAMESPACE_ARGS_TESTNET)
                );
            }
            other => panic!("out[0] must carry DotCell facts, got {other:?}"),
        }
        match cells[1].protocol_facts.as_ref().expect("out[1] facts") {
            CellProtocolFacts::DotCell(facts) => {
                assert_eq!(facts.name.label, "joaom");
                assert!(
                    facts.records.is_empty(),
                    "joaom was registered with no records"
                );
            }
            other => panic!("out[1] must carry DotCell facts, got {other:?}"),
        }
    }

    /// Re-pinned in re-sync round C (rule 2: a `.cell` name its one read
    /// cannot read is an ordinary cell, never a stop). It was
    /// `bulk_facts_bail_when_dotcell_witness_missing`, which pinned the facts
    /// builder's error (containing "witness") for the real registration with
    /// its witnesses removed. A name cell says how its records hash; with the
    /// witness that holds them gone, the read cannot read the name: both name
    /// outputs have no facts (the reducer writes their marker), and the
    /// builder names each once in the log.
    #[test]
    fn bulk_facts_read_a_dotcell_without_its_witness_as_an_ordinary_cell() {
        use crate::parser::test_helpers::real_dotcell as fixture;
        use ckb_types::packed;
        use ckb_types::prelude::*;

        let block = packed::Block::new_builder()
            .header(
                packed::Header::new_builder()
                    .raw(packed::RawHeader::new_builder().build())
                    .build(),
            )
            .transactions(
                packed::TransactionVec::new_builder()
                    .push(fixture::T2_REGISTER_JOAOM.packed_transaction_with_witnesses(&[]))
                    .build(),
            )
            .build();
        let raw = RawCkbBlock {
            block: block.into_view(),
            cycles: Vec::new(),
        };

        let (facts, logs) = crate::label_import::test_log_capture::capture_warnings(|| {
            parse_block_to_facts(&raw, &IdentityInterner::default(), Network::Testnet)
        });
        let (_, _, cells) = facts.expect("an unreadable name cell is no error");
        assert_eq!(cells[0].semantic_tag, CellSemanticTag::DotCell);
        assert_eq!(cells[1].semantic_tag, CellSemanticTag::DotCell);
        assert!(cells[0].protocol_facts.is_none() && cells[1].protocol_facts.is_none());
        assert_eq!(
            logs.matches("reason=no witness at its output index")
                .count(),
            2,
            "{logs}"
        );
        for index in [0, 1] {
            assert!(
                logs.contains(&format!("output_index={index}")),
                "output {index}: {logs}"
            );
        }
    }

    #[test]
    fn binary_facts_emit_protocol_facts_for_real_testnet_did_ckb() {
        use crate::parser::test_helpers::real_did_ckb as fixture;
        use ckb_types::{bytes::Bytes, packed};

        let code_hash = packed::Byte32::from_slice(&crate::rpc::parse_hex_to_bytes(
            fixture::TYPE_CODE_HASH_TESTNET,
        ))
        .unwrap();
        let type_script = packed::Script::new_builder()
            .code_hash(code_hash)
            .hash_type(packed::Byte::new(1))
            .args(Bytes::from(crate::rpc::parse_hex_to_bytes(fixture::CELL_20_ARGS)).pack())
            .build();
        let lock = packed::Script::new_builder()
            .code_hash(
                packed::Byte32::from_slice(&crate::rpc::parse_hex_to_bytes(
                    fixture::CELL_20_LOCK_CODE_HASH,
                ))
                .unwrap(),
            )
            .hash_type(packed::Byte::new(1))
            .args(Bytes::from(crate::rpc::parse_hex_to_bytes(fixture::CELL_20_LOCK_ARGS)).pack())
            .build();
        let capacity =
            u64::from_str_radix(fixture::CELL_20_CAPACITY.trim_start_matches("0x"), 16).unwrap();
        let output = packed::CellOutput::new_builder()
            .capacity(packed::Uint64::from_slice(&capacity.to_le_bytes()).unwrap())
            .lock(lock)
            .type_(Some(type_script).pack())
            .build();
        let tx = packed::Transaction::new_builder()
            .raw(
                packed::RawTransaction::new_builder()
                    .outputs(packed::CellOutputVec::new_builder().push(output).build())
                    .outputs_data(
                        packed::BytesVec::new_builder()
                            .push(
                                Bytes::from(crate::rpc::parse_hex_to_bytes(fixture::CELL_20_DATA))
                                    .pack(),
                            )
                            .build(),
                    )
                    .build(),
            )
            .build();
        let block = packed::Block::new_builder()
            .header(
                packed::Header::new_builder()
                    .raw(packed::RawHeader::new_builder().build())
                    .build(),
            )
            .transactions(packed::TransactionVec::new_builder().push(tx).build())
            .build();
        let raw = RawCkbBlock {
            block: block.into_view(),
            cycles: Vec::new(),
        };

        let (_, _, cells) =
            parse_block_to_facts(&raw, &IdentityInterner::default(), Network::Testnet)
                .expect("production binary facts path must parse the real testnet did:ckb cell");
        assert_eq!(cells.len(), 1);
        assert_eq!(cells[0].semantic_tag, CellSemanticTag::DidCkb);
        let crate::sync::bulk_build::facts::CellProtocolFacts::DidCkb(did) = cells[0]
            .protocol_facts
            .as_ref()
            .expect("did:ckb semantic tags must carry did:ckb protocol facts")
        else {
            panic!("expected did:ckb protocol facts");
        };
        assert_eq!(
            did.did_id,
            crate::rpc::parse_hex_to_bytes(fixture::CELL_20_ARGS)
        );
    }

    #[test]
    fn ckbfs_recognition_preserves_plain_bulk_semantics() {
        let network = crate::parser::registry::Network::Mainnet;
        for ((hash, _), protocol) in PROTOCOL_REGISTRY.protocol_pairs_on(network) {
            if protocol == ProtocolScript::Ckbfs {
                for hash_type in [0, 1, 2, 4] {
                    assert_eq!(
                        code_hash_to_semantic_tag(Network::Mainnet, hash, hash_type),
                        CellSemanticTag::Plain
                    );
                }
            }
        }
    }

    /// Cross-path parity: for every code_hash the protocol registry knows, the
    /// bulk-build classifier and the live-sync classifier must agree.
    ///
    /// The did:ckb outage was invisible to per-protocol unit tests because they
    /// only exercised one path. Any future `ProtocolScript` variant that is
    /// wired into one classifier but not the other fails here.
    #[test]
    fn bulk_and_live_classifiers_agree_on_every_registered_code_hash() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::parser::cell::ParsedCell;
        use crate::parser::registry::PROTOCOL_REGISTRY;

        let mut divergences = Vec::new();
        // The type args by their width: the one pair whose cells the args
        // tell apart (did:ckb, an id of 20 to 32 bytes) is classified by
        // both with the cell's own args (lane "rvom harvest", P2d).
        let mut did_ckb_tags = std::collections::BTreeMap::new();
        for ((code_hash, _), protocol) in PROTOCOL_REGISTRY.protocol_pairs_on(network) {
            for hash_type in [0i16, 1, 2, 4] {
                for args_len in [0usize, 19, 20, 32, 33] {
                    let cell = ParsedCell {
                        capacity: 0,
                        lock_code_hash: vec![0u8; 32],
                        lock_hash_type: 1,
                        lock_args: Vec::new(),
                        lock_script_hash: vec![0u8; 32],
                        type_code_hash: Some(code_hash.to_vec()),
                        type_hash_type: Some(hash_type),
                        type_args: Some(vec![0x5a; args_len]),
                        type_script_hash: Some(vec![0u8; 32]),
                        data_hash: [0u8; 32],
                        data_size: 0,
                        data: Vec::new(),
                    };
                    let live =
                        crate::sync::pipeline::classify_bulk_cell_semantic_tag(network, &cell);
                    let bulk = cell_semantic_tag(
                        network,
                        code_hash,
                        hash_type,
                        &vec![0x5a; args_len],
                        (&[0; 32], 0),
                    );
                    if live != bulk {
                        divergences.push(format!(
                            "code_hash=0x{} protocol={:?} hash_type={} type args of {} bytes: \
                             live={:?} bulk={:?}",
                            hex::encode(code_hash),
                            protocol,
                            hash_type,
                            args_len,
                            live,
                            bulk
                        ));
                    }
                    if PROTOCOL_REGISTRY.is_on(
                        network,
                        code_hash,
                        hash_type,
                        ProtocolScript::DidCkb,
                    ) {
                        did_ckb_tags
                            .entry(args_len)
                            .or_insert_with(std::collections::BTreeSet::new)
                            .insert(format!("{bulk:?}"));
                    }
                }
            }
        }
        let tags = |tag: &str| std::collections::BTreeSet::from([tag.to_string()]);
        assert_eq!(
            did_ckb_tags,
            std::collections::BTreeMap::from([
                (0, tags("Plain")),
                (19, tags("Plain")),
                (20, tags("DidCkb")),
                (32, tags("DidCkb")),
                (33, tags("Plain")),
            ]),
            "a cell under a did:ckb pair is tagged by the width of its type args"
        );
        assert!(
            divergences.is_empty(),
            "bulk and live semantic-tag classifiers diverge:\n  {}",
            divergences.join("\n  ")
        );
    }

    /// Testnet regression: testnet sUDT + testnet mNFT token classify in bulk
    /// sync via the registry. Under the old mainnet-only static lookup table
    /// these code_hashes were absent and silently fell through to `Plain`.
    #[test]
    fn classifies_testnet_sudt_and_mnft() {
        let sudt_t = crate::rpc::parse_hex_to_bytes(
            "0xc5e5dcf215925f7ef4dfaf5f4b4f105bc321c02776d6e7d52a1db3fcd9d011a4",
        );
        assert_eq!(
            code_hash_to_semantic_tag(Network::Testnet, &sudt_t, 1),
            CellSemanticTag::Sudt
        );
        let mnft_t = crate::rpc::parse_hex_to_bytes(
            "0xb1837b5ad01a88558731953062d1f5cb547adf89ece01e8934a9f0aeed2d959f",
        );
        assert_eq!(
            code_hash_to_semantic_tag(Network::Testnet, &mnft_t, 1),
            CellSemanticTag::Mnft
        );
    }

    // -----------------------------------------------------------------------
    // compute_cell_weighted_chunks tests
    // -----------------------------------------------------------------------

    /// Helper to build a minimal `RawCkbBlock` with a given number of outputs.
    fn make_raw_block_with_outputs(num_outputs: usize) -> RawCkbBlock {
        use ckb_types::packed;
        use ckb_types::prelude::*;

        let outputs: Vec<packed::CellOutput> = (0..num_outputs)
            .map(|_| {
                packed::CellOutput::new_builder()
                    .capacity(packed::Uint64::from_slice(&100u64.to_le_bytes()).unwrap())
                    .lock(
                        packed::Script::new_builder()
                            .code_hash(packed::Byte32::default())
                            .hash_type(packed::Byte::new(1))
                            .build(),
                    )
                    .build()
            })
            .collect();
        let outputs_data: Vec<packed::Bytes> =
            (0..num_outputs).map(|_| packed::Bytes::default()).collect();

        let tx = packed::Transaction::new_builder()
            .raw(
                packed::RawTransaction::new_builder()
                    .outputs(packed::CellOutputVec::new_builder().set(outputs).build())
                    .outputs_data(packed::BytesVec::new_builder().set(outputs_data).build())
                    .build(),
            )
            .build();

        let header = packed::Header::new_builder()
            .raw(packed::RawHeader::new_builder().build())
            .build();

        let block = packed::Block::new_builder()
            .header(header)
            .transactions(packed::TransactionVec::new_builder().push(tx).build())
            .build();

        RawCkbBlock {
            block: block.into_view(),
            cycles: vec![],
        }
    }

    #[test]
    fn cell_weighted_chunks_empty() {
        let chunks = compute_cell_weighted_chunks(&[]);
        assert!(chunks.is_empty());
    }

    #[test]
    fn cell_weighted_chunks_single_block() {
        let blocks = vec![make_raw_block_with_outputs(10)];
        let chunks = compute_cell_weighted_chunks(&blocks);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0], (0, 1));
    }

    #[test]
    fn cell_weighted_chunks_covers_all_blocks() {
        // Many blocks with varying cell counts
        let blocks: Vec<RawCkbBlock> = (0..100)
            .map(|i| make_raw_block_with_outputs(if i < 50 { 1 } else { 20 }))
            .collect();
        let chunks = compute_cell_weighted_chunks(&blocks);

        // Every block is in exactly one chunk
        let mut covered = vec![false; blocks.len()];
        for &(start, end) in &chunks {
            assert!(start < end, "chunk must be non-empty");
            for slot in &mut covered[start..end] {
                assert!(!*slot, "block in multiple chunks");
                *slot = true;
            }
        }
        assert!(covered.iter().all(|&c| c), "every block must be covered");
    }

    #[test]
    fn cell_weighted_chunks_balances_cell_count() {
        // 50 blocks with 1 cell + 50 blocks with 100 cells = 5050 cells total
        let blocks: Vec<RawCkbBlock> = (0..100)
            .map(|i| make_raw_block_with_outputs(if i < 50 { 1 } else { 100 }))
            .collect();
        let chunks = compute_cell_weighted_chunks(&blocks);

        // Should have created multiple chunks
        assert!(
            chunks.len() > 1,
            "expected multiple chunks, got {}",
            chunks.len()
        );

        // Heavy blocks (50-99 with 100 cells each) should be spread across chunks,
        // not all in one chunk.  Check that no single chunk has more than 60%
        // of total cells.
        let total_cells: usize = 50 + 50 * 100;
        for &(start, end) in &chunks {
            let chunk_cells: usize = (start..end).map(|i| if i < 50 { 1 } else { 100 }).sum();
            assert!(
                chunk_cells <= total_cells * 60 / 100,
                "chunk ({start}..{end}) has {chunk_cells} cells ({:.0}% of {total_cells}), too unbalanced",
                chunk_cells as f64 / total_cells as f64 * 100.0,
            );
        }
    }

    #[test]
    fn cell_weighted_chunks_from_counts_matches_wrapper() {
        let blocks: Vec<RawCkbBlock> = (0..100)
            .map(|i| make_raw_block_with_outputs(if i < 50 { 1 } else { 20 }))
            .collect();
        let wrapper_result = compute_cell_weighted_chunks(&blocks);

        let cell_counts: Vec<usize> = blocks
            .iter()
            .map(|b| {
                b.block
                    .transactions()
                    .iter()
                    .map(|tx| tx.outputs().len())
                    .sum()
            })
            .collect();
        let total: usize = cell_counts.iter().sum();
        let direct_result =
            compute_cell_weighted_chunks_from_counts(blocks.len(), &cell_counts, total);

        assert_eq!(wrapper_result, direct_result);
    }

    #[test]
    fn cell_weighted_chunks_zero_cells() {
        // Blocks with no transactions (no cells)
        let blocks: Vec<RawCkbBlock> = (0..10)
            .map(|_| {
                use ckb_types::packed;
                use ckb_types::prelude::*;
                let header = packed::Header::new_builder()
                    .raw(packed::RawHeader::new_builder().build())
                    .build();
                let block = packed::Block::new_builder().header(header).build();
                RawCkbBlock {
                    block: block.into_view(),
                    cycles: vec![],
                }
            })
            .collect();
        let chunks = compute_cell_weighted_chunks(&blocks);

        // Should still partition all blocks
        let total_blocks: usize = chunks.iter().map(|&(s, e)| e - s).sum();
        assert_eq!(total_blocks, 10);
    }
}
