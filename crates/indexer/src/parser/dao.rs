pub const DAO_CODE_HASH: &str =
    "0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e";

/// A Nervos DAO cell's phase, as its own data states it ([`DaoParser::phase`]).
///
/// RFC-0023: a deposit cell "MUST have 8 bytes length cell data, filled with
/// all zeros"; the withdrawing cell phase 1 creates "MUST also have 8 bytes
/// length cell data, but instead of 8 zero, it MUST store the block number of
/// the deposit cell's including block", a u64 little-endian. The DAO script
/// (`dao.c`) tells the two apart the same way: 0 is a deposit, any other
/// number a withdrawing cell. A Nervos DAO-typed cell of any other data length
/// is neither ([`DaoPhase::Unspendable`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaoPhase {
    /// A deposit cell: 8 zero bytes.
    Deposit,
    /// A withdrawing cell: 8 bytes naming a block, never 0.
    ///
    /// Phase 1's output names the block of the deposit it withdraws. Whether a
    /// deposit stands behind a withdrawing cell is the creating transaction's
    /// fact ([`DaoParser::first_unpaired_withdrawing_output`]), not the data's.
    /// One that no deposit stands behind is refused
    /// ([`UnpairedWithdrawingCellError`]).
    Withdrawing { deposit_block: u64 },
    /// A Nervos DAO-typed cell whose data is not 8 bytes, whatever its bytes
    /// (lane X7): neither a deposit nor a withdrawing cell, in no DAO
    /// lifecycle. No deposit or withdrawal record, transition or DAO action
    /// holds it, nor any total built from those records; the counts that go by
    /// the type script (the Nervos DAO script family's cells, the knowledge
    /// composition's `dao` row) do count it.
    ///
    /// It can never be spent: the DAO script refuses a DAO input whose data is
    /// not 8 bytes (`dao.c` v0.5.4, lines 499-500, `-4`). The chain accepts one
    /// because the script marks the outputs it has checked in a 64-bit mask
    /// with a 32-bit shift (`output_withdrawing_mask |= (1 << index)`, its
    /// line 533; the test at 591): output `k` and output `k ± 32` share a mark,
    /// so a DAO output 32 places from a deposit being withdrawn is passed over
    /// unchecked. The CKB node's own rule (`DaoScriptSizeVerifier::
    /// verify_output_data`, in the pool and in every block once rfc0044 is
    /// active) admits all-zero data of any length there and refuses other data
    /// unless it sits at a deposit input's index.
    ///
    /// EXECUTED on a CKB dev chain (`ckb 0.210.0 (2592ddf 2026-09-17)`, the
    /// DAO binary mainnet runs, lane X7 stage 1): the node accepted and
    /// committed such cells of 0, 1, 7, 9 and 16 zero bytes 32 places from a
    /// withdrawal request, refused the same cell 31 places from it (the script
    /// checked it), refused non-zero data 32 places from it (the node's rule),
    /// and refused a spend of a 0-byte and of a 7-byte one (`-4`). Still only
    /// READ: a non-zero datum of another length, valid in a block the script
    /// alone checked (mainnet before epoch 8,651, testnet before 5,711, or a
    /// node without that rule). A count of every Nervos DAO-typed cell on
    /// mainnet found none, to block 21,155,237.
    Unspendable {
        /// The cell's data length: any but 8.
        data_len: usize,
    },
}

impl DaoPhase {
    /// Whether the cell is in the DAO lifecycle: a deposit or a withdrawing
    /// cell, never an [`DaoPhase::Unspendable`] one.
    pub fn in_lifecycle(self) -> bool {
        match self {
            DaoPhase::Deposit | DaoPhase::Withdrawing { .. } => true,
            DaoPhase::Unspendable { .. } => false,
        }
    }
}

/// The data length of a Nervos DAO cell in the DAO lifecycle (RFC 0023).
const DAO_DATA_LEN: usize = 8;

/// THE refusal of a withdrawing Nervos DAO cell that no deposit stands behind
/// (code review 2026-12-04, D1, option B), in the same words on both sync
/// paths. Such a cell holds 8 non-zero bytes ([`DaoPhase::Withdrawing`]) at an
/// output index where its transaction spends no Nervos DAO deposit
/// ([`DaoParser::first_unpaired_withdrawing_output`]).
///
/// How a chain can hold one:
/// - `dao.c` marks the outputs it has checked with `1 << index` on a 32-bit
///   `int`, so outputs `k` and `k ± 32` share a mark.
/// - A block that the script alone checked passes such a cell: mainnet before
///   epoch 8,651, testnet before 5,711.
/// - Today's node refuses it (`DaoScriptSizeVerifier`; lane X7 stage 1, case
///   08).
/// - Mainnet holds none, to block 21,155,237. Testnet's history before epoch
///   5,711 has never been counted.
///
/// What the chain does with it: the Nervos DAO script spends it as a phase-2
/// withdrawal when the block its data names comes before its own. It is then
/// paid compensation out of the DAO's `S`, with no deposit behind it.
///
/// Why this indexer refuses it: reading it exactly needs a store change and a
/// re-sync (lane D's DESIGN.md, option A), which the owner rules on. Until
/// then, both paths stop at the block that creates it, before anything of that
/// block is written: the live DAO writer (`LiveDaoBatch`) and the bulk
/// sequencer. A cellbase is refused the same way: it spends no deposit.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "Nervos DAO cell 0x{tx_hash}:{output_index}, created in block {block}, holds 8 bytes naming block {named_block}, the data of a withdrawing cell (RFC 0023), but its transaction spends no Nervos DAO deposit at input {output_index}, so no deposit stands behind it. This indexer does not read such a cell yet. Nothing in the store is wrong: the chain holds a cell this build refuses, and this build cannot sync past block {block}"
)]
pub struct UnpairedWithdrawingCellError {
    /// The creating transaction's hash, lower-case hex without `0x`.
    tx_hash: String,
    output_index: usize,
    /// The block that creates the cell.
    block: i64,
    /// The block its 8 bytes name.
    named_block: u64,
}

impl UnpairedWithdrawingCellError {
    /// The refusal of output `output_index` of transaction `tx_hash`, created
    /// in `block`, whose data names `named_block`.
    pub fn new(tx_hash: &[u8], output_index: usize, block: i64, named_block: u64) -> Self {
        Self {
            tx_hash: hex::encode(tx_hash),
            output_index,
            block,
            named_block,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ParsedDaoDeposit {
    pub tx_hash: Vec<u8>,
    pub output_index: i32,
    pub lock_script_hash: Vec<u8>,
    pub capacity: i64,
    pub occupied_capacity: i64,
}

pub struct DaoParser;

fn checked_usize_to_i32(value: usize, context: &str) -> anyhow::Result<i32> {
    i32::try_from(value).map_err(|_| {
        anyhow::anyhow!(
            "DAO index exceeds i32 range while parsing {}: {}",
            context,
            value
        )
    })
}

impl DaoParser {
    /// THE DAO recognition (resync fix round, logic NOTE N2): whether a type
    /// script `(code_hash, hash_type)` runs the Nervos DAO, by the registry's
    /// DAO pair, its consensus reference by type alone (the consensus pays
    /// compensation for that script only). Every site that identifies the DAO
    /// asks this function, never the code hash alone or a second hash type
    /// check.
    pub fn is_dao_code_hash(
        network: crate::parser::registry::Network,
        code_hash: &[u8],
        hash_type: i16,
    ) -> bool {
        crate::parser::registry::PROTOCOL_REGISTRY.is_on(
            network,
            code_hash,
            hash_type,
            crate::parser::registry::ProtocolScript::Dao,
        )
    }

    /// THE reading of a Nervos DAO cell's phase from its data, for every site
    /// that reads one (the live DAO writer, the activity builder, the daily
    /// DAO deltas, the live-cell summary, the bulk facts builder, verify, and
    /// the API's transaction detail, cell page, holdings and tx-pool mirror),
    /// by the data's length alone:
    /// - 8 zero bytes: a deposit;
    /// - any other 8 bytes: a withdrawing cell naming a block (u64
    ///   little-endian);
    /// - any other length, whatever its bytes: [`DaoPhase::Unspendable`].
    ///
    /// The named block is its deposit's when a deposit stands behind it. That
    /// is the creating transaction's fact, which the live DAO writer and the
    /// bulk sequencer decide with [`Self::first_unpaired_withdrawing_output`]
    /// before any other site reads the cell. They refuse a withdrawing cell no
    /// deposit stands behind, so every later indexer site, and every API site
    /// that reads the store, meets only paired ones. The exception is the
    /// API's provisional detail of a transaction the node has committed and
    /// the store has not indexed: it reads such an output by its data alone.
    /// The caller has identified the cell as the DAO's
    /// ([`Self::is_dao_code_hash`]).
    pub fn phase(data: &[u8]) -> DaoPhase {
        if !Self::is_lifecycle_len(data.len()) {
            return DaoPhase::Unspendable {
                data_len: data.len(),
            };
        }
        let mut bytes = [0u8; DAO_DATA_LEN];
        bytes.copy_from_slice(data);
        match u64::from_le_bytes(bytes) {
            0 => DaoPhase::Deposit,
            deposit_block => DaoPhase::Withdrawing { deposit_block },
        }
    }

    /// The length half of [`Self::phase`], for a site that holds a Nervos DAO
    /// cell's data length but not its data (the live-cell summary, the
    /// holdings route, a stored payload): whether a cell of that length is in
    /// the DAO lifecycle (a deposit or a withdrawing cell), else it is
    /// [`DaoPhase::Unspendable`].
    pub fn is_lifecycle_len(data_len: usize) -> bool {
        data_len == DAO_DATA_LEN
    }

    /// THE Nervos DAO pairing (RFC 0023; `dao.c` v0.5.4, lines 518-533 and
    /// 591-604): output `k` of a transaction is the withdrawing cell of a
    /// deposit exactly when its input `k` is a Nervos DAO deposit cell. The
    /// script checks a deposit's withdrawing cell at the deposit's own index,
    /// and nowhere else.
    ///
    /// [`Self::phase`] reads a withdrawing cell by its data alone, 8 bytes
    /// naming a block. Whether a deposit stands behind it is a fact of the
    /// transaction that creates it, and this function is where every sync
    /// path decides it: the live DAO writer and the bulk sequencer.
    ///
    /// `withdrawing_outputs` holds the transaction's withdrawing outputs, as
    /// `(output index, what the caller keeps of it)`, in output order.
    /// `input_is_deposit` answers whether the input at an index is a Nervos DAO
    /// deposit cell (a cellbase spends none). The result is the first
    /// withdrawing output no deposit stands behind, if any. Both paths refuse
    /// it ([`UnpairedWithdrawingCellError`]).
    pub fn first_unpaired_withdrawing_output<T>(
        withdrawing_outputs: impl IntoIterator<Item = (usize, T)>,
        input_is_deposit: impl Fn(usize) -> bool,
    ) -> Option<(usize, T)> {
        withdrawing_outputs
            .into_iter()
            .find(|(index, _)| !input_is_deposit(*index))
    }

    /// The deposits `cells` (the outputs of transaction `tx_hash`) create:
    /// every Nervos DAO cell whose phase ([`Self::phase`]) is a deposit, with
    /// its exact occupied capacity. A withdrawing cell and a cell outside the
    /// DAO lifecycle ([`DaoPhase::Unspendable`]) create no deposit.
    pub fn parse_deposits_from_cells(
        network: crate::parser::registry::Network,
        tx_hash: &[u8],
        cells: &[super::cell::ParsedCell],
    ) -> anyhow::Result<Vec<ParsedDaoDeposit>> {
        cells
            .iter()
            .enumerate()
            .map(|(idx, cell)| -> anyhow::Result<Option<ParsedDaoDeposit>> {
                let type_code_hash = match cell.type_code_hash.as_ref() {
                    Some(v) => v,
                    None => return Ok(None),
                };
                // The DAO by its consensus pair (its reference by type), the
                // one function: no second hash type check beside it.
                if !Self::is_dao_code_hash(network, type_code_hash, cell.type_hash_type.ok_or_else(|| anyhow::anyhow!("a typed cell without a hash type: tx=0x{} output={idx}", hex::encode(tx_hash)))?) {
                    return Ok(None);
                }
                match Self::phase(&cell.data) {
                    DaoPhase::Deposit => {}
                    DaoPhase::Withdrawing { .. } | DaoPhase::Unspendable { .. } => {
                        return Ok(None)
                    }
                }
                Ok(Some(ParsedDaoDeposit {
                    tx_hash: tx_hash.to_vec(),
                    output_index: checked_usize_to_i32(idx, "deposit output index")?,
                    lock_script_hash: cell.lock_script_hash.clone(),
                    capacity: cell.capacity,
                    occupied_capacity: ckbadger_common::dao::occupied_capacity_shannons(
                        usize::try_from(cell.data_size).map_err(|_| {
                            anyhow::anyhow!(
                                "negative DAO cell data size: tx_hash=0x{}, output_index={}, data_size={}",
                                hex::encode(tx_hash),
                                idx,
                                cell.data_size
                            )
                        })?,
                        cell.lock_args.len(),
                        cell.type_args.as_ref().map(Vec::len),
                    )?,
                }))
            })
            .filter_map(|r| r.transpose())
            .collect::<anyhow::Result<Vec<_>>>()
    }

    pub fn extract_ar_from_dao_field(dao: &[u8]) -> Option<u64> {
        if dao.len() < 16 {
            return None;
        }
        let bytes: [u8; 8] = dao[8..16].try_into().ok()?;
        Some(u64::from_le_bytes(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rpc::parse_hex_to_bytes;

    /// THE pairing (code review 2026-12-04, D1): a withdrawing output is paired
    /// exactly when its input at the same index is a deposit. The first that
    /// is not comes back, with what the caller keeps of it.
    #[test]
    fn the_pairing_finds_the_first_withdrawing_output_no_deposit_stands_behind() {
        fn deposits_at(indices: &[usize]) -> impl Fn(usize) -> bool + '_ {
            move |k| indices.contains(&k)
        }
        assert_eq!(
            DaoParser::first_unpaired_withdrawing_output(Vec::<(usize, u64)>::new(), |_| false),
            None,
            "no withdrawing output"
        );
        assert_eq!(
            DaoParser::first_unpaired_withdrawing_output([(0, 12u64)], deposits_at(&[0])),
            None,
            "a request at its deposit's index"
        );
        assert_eq!(
            DaoParser::first_unpaired_withdrawing_output([(0, 12u64), (32, 12)], deposits_at(&[0])),
            Some((32, 12)),
            "dao.c's 32-bit mark: output 32 beside the request at 0, no deposit at input 32"
        );
        assert_eq!(
            DaoParser::first_unpaired_withdrawing_output([(1, 7u64)], deposits_at(&[0])),
            Some((1, 7)),
            "a deposit at another index stands behind nothing else"
        );
        assert_eq!(
            DaoParser::first_unpaired_withdrawing_output([(0, 5u64)], |_| false),
            Some((0, 5)),
            "a cellbase spends no deposit"
        );
        assert_eq!(
            DaoParser::first_unpaired_withdrawing_output((0..62).map(|k| (k, 1u64)), |k| k < 62),
            None,
            "62 requests, outputs 32 to 61 sharing dao.c's marks with 0 to 29, each paired"
        );
        assert_eq!(
            DaoParser::first_unpaired_withdrawing_output([(3, 1u64), (5, 2)], |_| false),
            Some((3, 1)),
            "the first of two, in output order"
        );
    }

    /// THE refusal names the cell's out point, the block that creates it, the
    /// block its data names and why, and blames no writer.
    #[test]
    fn the_refusal_names_the_cell_its_block_the_block_its_data_names_and_why() {
        let error = UnpairedWithdrawingCellError::new(&[0xab; 32], 32, 2, 1);
        assert_eq!(
            error.to_string(),
            format!(
                "Nervos DAO cell 0x{}:32, created in block 2, holds 8 bytes naming block 1, the data of a withdrawing cell (RFC 0023), but its transaction spends no Nervos DAO deposit at input 32, so no deposit stands behind it. This indexer does not read such a cell yet. Nothing in the store is wrong: the chain holds a cell this build refuses, and this build cannot sync past block 2",
                "ab".repeat(32)
            )
        );
    }

    #[test]
    fn test_is_dao_code_hash() {
        let network = crate::parser::registry::Network::Mainnet;
        let dao_hash = parse_hex_to_bytes(
            "0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e",
        );
        assert!(DaoParser::is_dao_code_hash(network, &dao_hash, 1));

        let other_hash = vec![0u8; 32];
        assert!(!DaoParser::is_dao_code_hash(network, &other_hash, 1));

        let secp_hash = parse_hex_to_bytes(
            "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8",
        );
        assert!(!DaoParser::is_dao_code_hash(network, &secp_hash, 1));
    }

    #[test]
    fn detects_dao_via_registry_not_other_protocols() {
        let network = crate::parser::registry::Network::Mainnet;
        // DAO shares one code_hash across mainnet and testnet; detection now
        // flows through PROTOCOL_REGISTRY. The canonical DAO hash must classify,
        // and a *different* registered protocol (sUDT) must NOT be seen as DAO.
        let dao = parse_hex_to_bytes(DAO_CODE_HASH);
        assert!(DaoParser::is_dao_code_hash(network, &dao, 1));

        let sudt = parse_hex_to_bytes(
            "0x5e7a36a77e68eecc013dfa2fe6a23f3b6c344b04005808694ae6dd45eea4cfd5",
        );
        assert!(!DaoParser::is_dao_code_hash(network, &sudt, 1));
    }

    #[test]
    fn test_phase_of_8_zero_bytes_is_a_deposit() {
        assert_eq!(DaoParser::phase(&[0u8; 8]), DaoPhase::Deposit);
    }

    #[test]
    fn test_phase_of_other_8_bytes_is_withdrawing_from_their_block() {
        assert_eq!(
            DaoParser::phase(&12345u64.to_le_bytes()),
            DaoPhase::Withdrawing {
                deposit_block: 12345
            }
        );
        assert_eq!(
            DaoParser::phase(&123456789u64.to_le_bytes()),
            DaoPhase::Withdrawing {
                deposit_block: 123456789
            }
        );
        // The mainnet request 0xc0aee100…3f83ee:0 (the cell page's test).
        assert_eq!(
            DaoParser::phase(&hex::decode("39bd3e0100000000").unwrap()),
            DaoPhase::Withdrawing {
                deposit_block: 20_888_889
            }
        );
        assert_eq!(
            DaoParser::phase(&u64::MAX.to_le_bytes()),
            DaoPhase::Withdrawing {
                deposit_block: u64::MAX
            }
        );
    }

    /// Lane X7: any length but 8, whatever its bytes, is the third reading,
    /// a cell in no DAO lifecycle (`DaoPhase::Unspendable`, its length kept):
    /// the empty data and the lengths the dev chain committed (0, 1, 7, 9,
    /// 16), one short and one over, the 2 bytes `parse_dao_cell` (removed)
    /// panicked on, and all-zero and non-zero bytes alike.
    #[test]
    fn test_phase_of_every_length_but_8_is_unspendable_whatever_its_bytes() {
        for len in [0usize, 1, 2, 4, 7, 9, 16, 32, 64] {
            for byte in [0x00u8, 0x01, 0xff] {
                let phase = DaoParser::phase(&vec![byte; len]);
                assert_eq!(
                    phase,
                    DaoPhase::Unspendable { data_len: len },
                    "{len} bytes of 0x{byte:02x}"
                );
                assert!(!phase.in_lifecycle(), "{len} bytes");
            }
        }
        assert!(DaoParser::phase(&[0u8; 8]).in_lifecycle());
        assert!(DaoParser::phase(&7u64.to_le_bytes()).in_lifecycle());
    }

    /// Lane X7: the length half of the rule (`is_lifecycle_len`, for a site
    /// that holds a length and no data) agrees with `phase` on every length,
    /// for all-zero and non-zero data: 8 alone is in the DAO lifecycle.
    #[test]
    fn test_is_lifecycle_len_is_the_length_half_of_phase() {
        for len in 0usize..=72 {
            for byte in [0x00u8, 0x5a] {
                assert_eq!(
                    DaoParser::is_lifecycle_len(len),
                    DaoParser::phase(&vec![byte; len]).in_lifecycle(),
                    "{len} bytes of 0x{byte:02x}"
                );
            }
        }
        assert!(DaoParser::is_lifecycle_len(8));
    }

    /// Lane B7, "no stored row changes": every copy of the rule the sites
    /// held before the one rule, each written as on main `295bd545` with
    /// `cell.` dropped (the copies that read the cell's recorded `data_size`
    /// beside its data take it as an argument, as they read it), agrees with
    /// [`DaoParser::phase`] on every 8-byte datum (a deposit, or a withdrawing
    /// cell and its deposit block). The test passes `data_size` = 8 with the
    /// 8 bytes: the live path's one constructor of a cell sets one from the
    /// other (`ParsedCell::parse_output`, `parser/cell.rs:124-126`). Each site
    /// keeps the rest of its code, so for every 8-byte cell each writes what
    /// it wrote. Their only difference is the datum of another length: the
    /// copies skipped it, answered no phase, or panicked.
    mod former_copies {
        use super::super::{DaoParser, DaoPhase};

        /// What a copy decided of an 8-byte datum: `None` no DAO phase (it
        /// skipped the cell), else the phase.
        type Decision = Option<DaoPhase>;

        /// `db/writer/activities.rs` `classify_output`: `if cell_data.len()
        /// == 8 { deposit_block == 0 → dao_deposits, else
        /// dao_withdraw_requests(deposit_block) }`.
        fn activity_builder(data: &[u8]) -> Decision {
            if data.len() != 8 {
                return None;
            }
            let deposit_block = u64::from_le_bytes(data[..8].try_into().unwrap());
            Some(if deposit_block == 0 {
                DaoPhase::Deposit
            } else {
                DaoPhase::Withdrawing { deposit_block }
            })
        }

        /// `sync/dao_helpers.rs:423-425` `accumulate_dao_snapshot_deltas_for_txs`:
        /// a deposit when `cell.data_size == 8 && cell.data.len() == 8 &&
        /// cell.data.iter().all(|&b| b == 0)`; it reads no withdrawing cell
        /// (an output that is not a deposit adds nothing), so its decision is
        /// "deposit or not".
        fn daily_deltas_is_deposit(data_size: i32, data: &[u8]) -> bool {
            data_size == 8 && data.len() == 8 && data.iter().all(|&b| b == 0)
        }

        /// `parser/dao.rs:98-107` `parse_deposit_block_number`, as written.
        fn parse_deposit_block_number(data: &[u8]) -> Option<u64> {
            if data.len() != 8 {
                return None;
            }
            if data == [0u8; 8] {
                return None;
            }
            let bytes: [u8; 8] = data.try_into().ok()?;
            Some(u64::from_le_bytes(bytes))
        }

        /// `parser/dao.rs:86-96` `parse_dao_state`, then
        /// `parse_deposit_block_number` for a request, as the bulk facts
        /// builder, the API's transaction detail, cell page and tx-pool
        /// mirror called them.
        fn parser(data: &[u8]) -> Decision {
            if data.len() != 8 {
                return None;
            }
            if data == [0u8; 8] {
                return Some(DaoPhase::Deposit);
            }
            Some(DaoPhase::Withdrawing {
                deposit_block: parse_deposit_block_number(data)?,
            })
        }

        /// `parser/dao.rs:157-162` `parse_deposits_from_cells`: `if
        /// cell.data_size != 8 { return Ok(None) }`, `if cell.data != [0u8; 8]
        /// { return Ok(None) }`, else a deposit.
        fn deposit_reader_is_deposit(data_size: i32, data: &[u8]) -> bool {
            if data_size != 8 {
                return false;
            }
            if data != [0u8; 8] {
                return false;
            }
            true
        }

        /// `db/writer/dao.rs:657-665` `dao_tx_outputs`: `if !is_dao ||
        /// cell.data_size != 8` no DAO cell (a withdraw-to candidate); else
        /// `let Some(deposit_block) = parse_deposit_block_number(&cell.data)
        /// else` a deposit; else a request of that block.
        fn live_writer_outputs(data_size: i32, data: &[u8]) -> Decision {
            if data_size != 8 {
                return None;
            }
            let Some(deposit_block) = parse_deposit_block_number(data) else {
                return Some(DaoPhase::Deposit);
            };
            Some(DaoPhase::Withdrawing { deposit_block })
        }

        /// `verify/dao_cells.rs` `DaoCell::from_data`: `deposit_block == 0`
        /// a deposit, else a request; any other length an error.
        fn verify_walk(data: &[u8]) -> Decision {
            let bytes: [u8; 8] = data.try_into().ok()?;
            let deposit_block = u64::from_le_bytes(bytes);
            Some(if deposit_block == 0 {
                DaoPhase::Deposit
            } else {
                DaoPhase::Withdrawing { deposit_block }
            })
        }

        fn assert_every_copy_agrees(data: [u8; 8]) {
            let one = DaoParser::phase(&data);
            assert!(one.in_lifecycle(), "8 bytes are in the DAO lifecycle");
            let data_size = 8;
            for (copy, decision) in [
                ("activity builder", activity_builder(&data)),
                ("parser", parser(&data)),
                ("live writer outputs", live_writer_outputs(data_size, &data)),
                ("verify walk", verify_walk(&data)),
            ] {
                assert_eq!(decision, Some(one), "{copy} on 0x{}", hex::encode(data));
            }
            for (copy, is_deposit) in [
                ("daily deltas", daily_deltas_is_deposit(data_size, &data)),
                (
                    "deposit reader",
                    deposit_reader_is_deposit(data_size, &data),
                ),
            ] {
                assert_eq!(
                    is_deposit,
                    one == DaoPhase::Deposit,
                    "{copy} on 0x{}",
                    hex::encode(data)
                );
            }
        }

        #[test]
        fn every_former_copy_agrees_with_the_one_rule_on_these_8_byte_data() {
            for block in [
                0u64,
                1,
                255,
                256,
                65_535,
                20_888_889,
                u64::from(u32::MAX),
                i64::MAX as u64,
                i64::MAX as u64 + 1,
                u64::MAX,
            ] {
                assert_every_copy_agrees(block.to_le_bytes());
            }
            // One nonzero byte in each place.
            for place in 0..8 {
                let mut data = [0u8; 8];
                data[place] = 1;
                assert_every_copy_agrees(data);
            }
        }

        proptest::proptest! {
            #[test]
            fn every_former_copy_agrees_with_the_one_rule_on_any_8_bytes(data in proptest::prelude::any::<[u8; 8]>()) {
                assert_every_copy_agrees(data);
            }
        }
    }

    #[test]
    fn test_checked_usize_to_i32_accepts_valid_value() {
        assert_eq!(checked_usize_to_i32(123, "test").unwrap(), 123);
    }

    #[test]
    fn test_checked_usize_to_i32_errors_on_overflow() {
        let err =
            checked_usize_to_i32((i32::MAX as usize) + 1, "deposit output index").unwrap_err();
        assert!(err.to_string().contains("exceeds i32 range"));
    }

    #[test]
    fn test_extract_ar_from_dao_field() {
        let mut dao = vec![0u8; 32];
        let ar: u64 = 0x0001_0000_0000_0000;
        dao[8..16].copy_from_slice(&ar.to_le_bytes());

        assert_eq!(DaoParser::extract_ar_from_dao_field(&dao), Some(ar));
    }

    #[test]
    fn test_extract_ar_from_dao_field_invalid_length() {
        let short_dao = vec![0u8; 8];
        assert_eq!(DaoParser::extract_ar_from_dao_field(&short_dao), None);
    }

    #[test]
    fn test_calculate_compensation_basic() {
        use ckbadger_common::dao::calculate_dao_compensation_from_ar;
        let capacity: i64 = 200_00000000;
        let ar_deposit: u64 = 10_000_000_000_000_000;
        let ar_withdraw: u64 = 10_100_000_000_000_000;

        let compensation =
            calculate_dao_compensation_from_ar(capacity, 102_00000000, ar_deposit, ar_withdraw)
                .unwrap();

        let free_capacity = (capacity as u128) - 102_00000000u128;
        let expected = (free_capacity * ar_withdraw as u128 / ar_deposit as u128) - free_capacity;
        assert_eq!(compensation, expected as i64);
    }

    #[test]
    fn test_calculate_compensation_zero_ar_deposit() {
        use ckbadger_common::dao::calculate_dao_compensation_from_ar;
        // ar_deposit == 0 is invalid chain data (AR starts at 10^16), returns Err
        let result = calculate_dao_compensation_from_ar(200_00000000, 102_00000000, 0, 100);
        assert!(result.is_err());
    }

    #[test]
    fn test_calculate_compensation_no_growth() {
        use ckbadger_common::dao::calculate_dao_compensation_from_ar;
        let ar = 10_000_000_000_000_000u64;
        let compensation =
            calculate_dao_compensation_from_ar(200_00000000, 102_00000000, ar, ar).unwrap();
        assert_eq!(compensation, 0);
    }

    #[test]
    fn test_calculate_compensation_returns_err_when_capacity_below_occupied() {
        use ckbadger_common::dao::calculate_dao_compensation_from_ar;
        let result = calculate_dao_compensation_from_ar(100, 102_00000000, 10, 11);
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_deposits_from_cells_deposit() {
        let network = crate::parser::registry::Network::Mainnet;
        use super::super::cell::ParsedCell;

        let dao_hash = parse_hex_to_bytes(DAO_CODE_HASH);
        let cells = vec![ParsedCell {
            capacity: 300_00000000,
            lock_code_hash: vec![0; 32],
            lock_hash_type: 1,
            // Non-standard lock args make this DAO cell occupy 142 CKB,
            // proving the parser does not substitute the 102 CKB default.
            lock_args: vec![0; 60],
            lock_script_hash: vec![1; 32],
            type_code_hash: Some(dao_hash.clone()),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            type_script_hash: Some(vec![2; 32]),
            data_hash: [0; 32],
            data_size: 8,
            data: vec![0; 8],
        }];

        let deposits = DaoParser::parse_deposits_from_cells(network, &[0; 32], &cells).unwrap();
        assert_eq!(deposits.len(), 1);
        assert_eq!(deposits[0].capacity, 300_00000000);
        assert_eq!(deposits[0].occupied_capacity, 142_00000000);
    }

    #[test]
    fn test_parse_deposits_from_cells_withdrawing_not_counted() {
        let network = crate::parser::registry::Network::Mainnet;
        use super::super::cell::ParsedCell;

        let dao_hash = parse_hex_to_bytes(DAO_CODE_HASH);
        let block_num: u64 = 12345;
        let cells = vec![ParsedCell {
            capacity: 100_00000000,
            lock_code_hash: vec![0; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            lock_script_hash: vec![1; 32],
            type_code_hash: Some(dao_hash.clone()),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            type_script_hash: Some(vec![2; 32]),
            data_hash: [0; 32],
            data_size: 8,
            data: block_num.to_le_bytes().to_vec(),
        }];

        let deposits = DaoParser::parse_deposits_from_cells(network, &[0; 32], &cells).unwrap();
        assert_eq!(deposits.len(), 0);
    }

    /// Lane X7: a Nervos DAO cell whose data is not 8 bytes (0, 7, 9 or 16
    /// zero bytes, the lengths the dev chain committed) is no deposit: the
    /// deposit reader reads none from it, and reads the deposit beside it.
    #[test]
    fn test_parse_deposits_from_cells_reads_no_deposit_from_a_cell_of_another_length() {
        let network = crate::parser::registry::Network::Mainnet;
        use super::super::cell::ParsedCell;
        let dao_cell = |len: usize| ParsedCell {
            capacity: 200_00000000,
            lock_code_hash: vec![0; 32],
            lock_hash_type: 1,
            lock_args: vec![0; 20],
            lock_script_hash: vec![1; 32],
            type_code_hash: Some(parse_hex_to_bytes(DAO_CODE_HASH)),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            type_script_hash: Some(vec![2; 32]),
            data_hash: [0; 32],
            data_size: i32::try_from(len).unwrap(),
            data: vec![0; len],
        };
        for len in [0usize, 7, 9, 16] {
            let deposits =
                DaoParser::parse_deposits_from_cells(network, &[0xd7; 32], &[dao_cell(len)])
                    .unwrap();
            assert!(deposits.is_empty(), "{len} bytes");
            let deposits = DaoParser::parse_deposits_from_cells(
                network,
                &[0xd7; 32],
                &[dao_cell(len), dao_cell(8)],
            )
            .unwrap();
            assert_eq!(deposits.len(), 1, "{len} bytes beside a deposit");
            assert_eq!(deposits[0].output_index, 1);
        }
    }
}

#[cfg(test)]
mod proptest_tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn prop_compensation_non_negative(
            // Canonical function uses i64, so cap at i64::MAX
            capacity in 102_00000000i64..10_000_000_000_000i64,
            ar_deposit in 1u64..u64::MAX / 2,
            ar_growth in 0u64..1_000_000_000_000u64,
        ) {
            use ckbadger_common::dao::calculate_dao_compensation_from_ar;
            let ar_withdraw = ar_deposit.saturating_add(ar_growth);

            let compensation = calculate_dao_compensation_from_ar(
                capacity,
                102_00000000,
                ar_deposit,
                ar_withdraw
            ).unwrap();

            prop_assert!(compensation <= capacity);
        }

        #[test]
        fn prop_compensation_bounded_by_capacity(
            capacity in 102_00000000i64..10_000_000_000_000i64,
            ar_deposit in 1_000_000_000_000_000u64..10_000_000_000_000_000u64,
            ar_multiplier in 1u64..10u64,
        ) {
            use ckbadger_common::dao::calculate_dao_compensation_from_ar;
            let ar_withdraw = ar_deposit.saturating_mul(ar_multiplier);

            let compensation = calculate_dao_compensation_from_ar(
                capacity,
                102_00000000,
                ar_deposit,
                ar_withdraw
            ).unwrap();

            let max_possible = (capacity as i128).saturating_mul(ar_multiplier as i128);
            prop_assert!(
                (compensation as i128) <= max_possible,
                "Compensation {} should not exceed {} (capacity * ar_multiplier)",
                compensation,
                max_possible
            );
        }

        #[test]
        fn prop_dao_state_roundtrip(block_number in 1u64..u64::MAX) {
            let data = block_number.to_le_bytes();
            prop_assert_eq!(
                DaoParser::phase(&data),
                DaoPhase::Withdrawing { deposit_block: block_number }
            );
        }
    }
}
