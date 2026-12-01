use crate::parser::registry::Network;

pub const DAO_CODE_HASH: &str =
    "0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e";

/// A Nervos DAO cell's phase, as its own data states it ([`DaoParser::phase`]).
///
/// RFC-0023: a deposit cell "MUST have 8 bytes length cell data, filled with
/// all zeros"; the withdrawing cell phase 1 creates "MUST also have 8 bytes
/// length cell data, but instead of 8 zero, it MUST store the block number of
/// the deposit cell's including block", a u64 little-endian. The DAO script
/// (`dao.c`) tells the two apart the same way: 0 is a deposit, any other
/// number a withdrawing cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaoPhase {
    /// A deposit cell: 8 zero bytes.
    Deposit,
    /// A withdrawing cell (phase 1's output): 8 bytes naming the block of the
    /// deposit it withdraws, never 0.
    Withdrawing { deposit_block: u64 },
}

/// The one refusal of [`DaoParser::phase`]: data of any length but 8 under the
/// Nervos DAO type script, a cell this indexer does not read.
///
/// RFC 0023 gives a deposit cell and a withdrawing cell 8 bytes of data, and
/// the DAO script refuses a DAO-typed input of another length (so such a cell
/// can never be spent). By the script's source and the node's rule, read and
/// never executed by anyone, it does not data-check every DAO-typed output:
/// `dao.c` (ckb-system-scripts v0.5.4, the binary mainnet runs) marks the
/// outputs it has checked in a 64-bit mask, but shifts a 32-bit `int`
/// (`output_withdrawing_mask |= (1 << index);` at its line 533, the test at
/// 591), so output `j` and output `j ± 32` share one bit, and a DAO-typed
/// output 32 places from a deposit being withdrawn is passed over. The CKB
/// node's newer rule (`DaoScriptSizeVerifier::verify_output_data`,
/// ckb-verification 1.2.1) admits all-zero data of any length at such an
/// index, and refuses other data unless it sits at a deposit input's index.
/// So such a cell with all-zero data can be valid on chain today; one with
/// other data, only on a node without that rule. A count of every DAO-typed
/// cell on mainnet found none, to block 21,151,835. This indexer does not read
/// one yet: it stops, as it did before this rule (live sync before any
/// commit, the bulk build at its facts builder), now naming the cell. Whether
/// it should read one instead is an open question for the owner.
///
/// Its text states the length and the rule only. Where the datum came from is
/// the caller's to say: data read from the chain (a node's block or pool,
/// [`DAO_OTHER_LENGTH_ON_CHAIN`]) or a length this indexer stored
/// ([`DAO_OTHER_LENGTH_STORED`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DaoDataLengthError {
    /// The cell's data length.
    pub len: usize,
}

/// The data length of a Nervos DAO cell this indexer reads (RFC 0023).
const DAO_DATA_LEN: usize = 8;

/// What every refusal of a Nervos DAO cell's data says after its length.
const DAO_DATA_RULE: &str = "this indexer reads only 8-byte Nervos DAO data (RFC 0023: a \
                             deposit's 8 zero bytes, a withdrawing cell's deposit block)";

/// What a refusal of a datum read from the chain adds (a sync path, the
/// verify walk, the tx-pool mirror): the chain can hold such a cell.
pub const DAO_OTHER_LENGTH_ON_CHAIN: &str =
    "a Nervos DAO cell of another data length can be valid on chain and is not read yet";

/// What a refusal of a length this indexer STORED adds (the holdings route,
/// the cell page): no store it writes holds one, since both sync paths stop at
/// such a cell first, so the store is broken.
pub const DAO_OTHER_LENGTH_STORED: &str = "the store holds a Nervos DAO cell of another data \
                                           length, which this indexer never writes (both sync \
                                           paths stop at one): the store is broken";

impl std::fmt::Display for DaoDataLengthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "a Nervos DAO cell holds {} bytes of data; {DAO_DATA_RULE}",
            self.len
        )
    }
}

impl std::error::Error for DaoDataLengthError {}

/// Where a Nervos DAO cell is: what a refusal of its data names
/// ([`DaoParser::phase_at`]).
#[derive(Debug, Clone, Copy)]
pub struct DaoCellAt<'a> {
    pub network: Network,
    /// The block whose transaction created the cell.
    pub block_number: i64,
    pub tx_hash: &'a [u8],
    pub output_index: usize,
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
    /// DAO deltas, the bulk facts builder, the verify walk, and the API's
    /// transaction detail, cell page and tx-pool mirror): 8 zero bytes are a
    /// deposit, any other 8 bytes a withdrawing cell naming its deposit's
    /// block (u64 little-endian), and any other length refused
    /// ([`DaoDataLengthError`]), never skipped. The caller has identified the
    /// cell as the DAO's ([`Self::is_dao_code_hash`]); a site that knows where
    /// the cell is reads it through [`Self::phase_at`], whose refusal names
    /// the cell.
    pub fn phase(data: &[u8]) -> Result<DaoPhase, DaoDataLengthError> {
        Self::check_data_len(data.len())?;
        // `check_data_len` admitted DAO_DATA_LEN bytes: the conversion cannot
        // fail, and would refuse the same way if it did.
        let bytes: [u8; DAO_DATA_LEN] = data
            .try_into()
            .map_err(|_| DaoDataLengthError { len: data.len() })?;
        Ok(match u64::from_le_bytes(bytes) {
            0 => DaoPhase::Deposit,
            deposit_block => DaoPhase::Withdrawing { deposit_block },
        })
    }

    /// The length half of [`Self::phase`], for a site that holds a Nervos DAO
    /// cell's data length but not its data (the holdings route reads the
    /// stored payload): 8, or the same refusal.
    pub fn check_data_len(len: usize) -> Result<(), DaoDataLengthError> {
        if len == DAO_DATA_LEN {
            Ok(())
        } else {
            Err(DaoDataLengthError { len })
        }
    }

    /// [`Self::phase`] of the Nervos DAO cell `at`, read from the chain (a
    /// sync path's block, the verify walk's node, the tx-pool mirror's): its
    /// refusal is an error naming the network, the block, the out point and
    /// the data's length, and saying that such a cell can be valid on chain.
    pub fn phase_at(at: DaoCellAt<'_>, data: &[u8]) -> anyhow::Result<DaoPhase> {
        Self::phase(data).map_err(|refused| {
            anyhow::anyhow!(
                "Nervos DAO cell 0x{}:{} on {}, created in block {}, holds {} bytes of data; \
                 {DAO_DATA_RULE}; {DAO_OTHER_LENGTH_ON_CHAIN}",
                hex::encode(at.tx_hash),
                at.output_index,
                at.network,
                at.block_number,
                refused.len,
            )
        })
    }

    /// The deposits `cells` (the outputs of transaction `tx_hash` in block
    /// `block_number`) create: every Nervos DAO cell whose phase
    /// ([`Self::phase_at`]) is a deposit, with its exact occupied capacity.
    pub fn parse_deposits_from_cells(
        network: crate::parser::registry::Network,
        block_number: i64,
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
                let at = DaoCellAt {
                    network,
                    block_number,
                    tx_hash,
                    output_index: idx,
                };
                if Self::phase_at(at, &cell.data)? != DaoPhase::Deposit {
                    return Ok(None);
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
        assert_eq!(DaoParser::phase(&[0u8; 8]), Ok(DaoPhase::Deposit));
    }

    #[test]
    fn test_phase_of_other_8_bytes_is_withdrawing_from_their_block() {
        assert_eq!(
            DaoParser::phase(&12345u64.to_le_bytes()),
            Ok(DaoPhase::Withdrawing {
                deposit_block: 12345
            })
        );
        assert_eq!(
            DaoParser::phase(&123456789u64.to_le_bytes()),
            Ok(DaoPhase::Withdrawing {
                deposit_block: 123456789
            })
        );
        // The mainnet request 0xc0aee100…3f83ee:0 (the cell page's test).
        assert_eq!(
            DaoParser::phase(&hex::decode("39bd3e0100000000").unwrap()),
            Ok(DaoPhase::Withdrawing {
                deposit_block: 20_888_889
            })
        );
        assert_eq!(
            DaoParser::phase(&u64::MAX.to_le_bytes()),
            Ok(DaoPhase::Withdrawing {
                deposit_block: u64::MAX
            })
        );
    }

    /// Any length but 8 is refused, never read as no phase: the empty data,
    /// one byte short and one over, and the 2 bytes `parse_dao_cell` (removed:
    /// no caller) panicked on.
    #[test]
    fn test_phase_refuses_every_length_but_8() {
        for len in [0usize, 2, 4, 7, 9, 16, 32] {
            assert_eq!(
                DaoParser::phase(&vec![0u8; len]),
                Err(DaoDataLengthError { len }),
                "{len} bytes"
            );
        }
    }

    /// Lane B7 fix round (READ-B7 B8): the length half of the rule, for a
    /// site that holds a length and no data, admits 8 alone, and refuses
    /// every other length as `phase` does.
    #[test]
    fn test_check_data_len_admits_8_alone_as_phase_does() {
        assert_eq!(DaoParser::check_data_len(8), Ok(()));
        for len in [0usize, 2, 4, 7, 9, 16, 32] {
            assert_eq!(
                DaoParser::check_data_len(len),
                Err(DaoDataLengthError { len })
            );
            assert_eq!(
                DaoParser::check_data_len(len),
                DaoParser::phase(&vec![0u8; len]).map(|_| ()),
                "{len} bytes"
            );
        }
        // The refusal's own text states the length and the rule only: where
        // the datum came from (the chain, or this indexer's store) is the
        // caller's to say (READ-B7 R1, R2).
        let refused = DaoParser::check_data_len(7).unwrap_err().to_string();
        assert!(
            refused.contains("holds 7 bytes of data")
                && refused.contains("this indexer reads only 8-byte Nervos DAO data"),
            "{refused}"
        );
        for context in ["valid on chain", "store"] {
            assert!(!refused.contains(context), "{context} in {refused}");
        }
    }

    #[test]
    fn test_phase_at_names_the_network_block_out_point_and_length() {
        let at = DaoCellAt {
            network: Network::Testnet,
            block_number: 987,
            tx_hash: &[0xd7; 32],
            output_index: 3,
        };
        assert_eq!(
            DaoParser::phase_at(at, &[0u8; 8]).unwrap(),
            DaoPhase::Deposit
        );
        for len in [2usize, 7, 9] {
            let err = DaoParser::phase_at(at, &vec![1u8; len])
                .unwrap_err()
                .to_string();
            for named in [
                format!("0x{}:3", hex::encode([0xd7u8; 32])),
                "on testnet".to_string(),
                "block 987".to_string(),
                format!("{len} bytes"),
                "this indexer reads only 8-byte Nervos DAO data".to_string(),
                "can be valid on chain and is not read yet".to_string(),
            ] {
                assert!(err.contains(&named), "{len} bytes: {named} in {err}");
            }
        }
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
            let one = DaoParser::phase(&data).expect("8 bytes always have a phase");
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

        let deposits = DaoParser::parse_deposits_from_cells(network, 7, &[0; 32], &cells).unwrap();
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

        let deposits = DaoParser::parse_deposits_from_cells(network, 7, &[0; 32], &cells).unwrap();
        assert_eq!(deposits.len(), 0);
    }

    /// Lane B7: a Nervos DAO cell whose data is not 8 bytes is no deposit
    /// to skip: it is refused with the cell's network, block, out point and
    /// length.
    #[test]
    fn test_parse_deposits_from_cells_refuses_7_or_9_data_bytes() {
        let network = crate::parser::registry::Network::Mainnet;
        use super::super::cell::ParsedCell;
        for len in [7usize, 9] {
            let cells = vec![ParsedCell {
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
            }];
            let err = DaoParser::parse_deposits_from_cells(network, 7, &[0xd7; 32], &cells)
                .expect_err("a Nervos DAO cell of other than 8 data bytes is refused")
                .to_string();
            for named in [
                format!("0x{}:0", hex::encode([0xd7u8; 32])),
                "mainnet".to_string(),
                "block 7".to_string(),
                format!("{len} bytes"),
            ] {
                assert!(err.contains(&named), "{len} bytes: {named} in {err}");
            }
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
                Ok(DaoPhase::Withdrawing { deposit_block: block_number })
            );
        }
    }
}
