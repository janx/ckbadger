use crate::rpc::{parse_hex_to_bytes, CellOutput, TransactionView};

use super::script::ScriptParser;

pub const DAO_CODE_HASH: &str =
    "0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaoState {
    Deposit,
    WithdrawRequest,
}

#[derive(Debug, Clone)]
pub struct ParsedDaoCell {
    pub lock_script_hash: Vec<u8>,
    pub capacity: i64,
    pub state: DaoState,
    pub deposit_block_number: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct ParsedDaoDeposit {
    pub tx_hash: Vec<u8>,
    pub output_index: i32,
    pub lock_script_hash: Vec<u8>,
    pub capacity: i64,
    pub occupied_capacity: i64,
}

#[derive(Debug, Clone)]
pub struct ParsedDaoWithdrawRequest {
    pub tx_hash: Vec<u8>,
    pub output_index: i32,
    pub lock_script_hash: Vec<u8>,
    pub capacity: i64,
    pub deposit_block_number: u64,
    pub original_tx_hash: Vec<u8>,
    pub original_output_index: i32,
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

    pub fn is_dao_cell(network: crate::parser::registry::Network, output: &CellOutput) -> bool {
        if let Some(ref type_script) = output.type_ {
            let code_hash = parse_hex_to_bytes(&type_script.code_hash);
            return Self::is_dao_code_hash(
                network,
                &code_hash,
                crate::parser::script::ScriptParser::hash_type_to_i16(&type_script.hash_type),
            );
        }
        false
    }

    pub fn parse_dao_state(data: &[u8]) -> Option<DaoState> {
        if data.len() != 8 {
            return None;
        }

        if data == [0u8; 8] {
            Some(DaoState::Deposit)
        } else {
            Some(DaoState::WithdrawRequest)
        }
    }

    pub fn parse_deposit_block_number(data: &[u8]) -> Option<u64> {
        if data.len() != 8 {
            return None;
        }
        if data == [0u8; 8] {
            return None;
        }
        let bytes: [u8; 8] = data.try_into().ok()?;
        Some(u64::from_le_bytes(bytes))
    }

    pub fn parse_dao_cell(
        network: crate::parser::registry::Network,
        output: &CellOutput,
        data_hex: &str,
    ) -> Option<ParsedDaoCell> {
        if !Self::is_dao_cell(network, output) {
            return None;
        }

        let data = parse_hex_to_bytes(data_hex);
        if data.len() != 8 {
            panic!(
                "DAO cell data length invariant violation while parsing DAO cell: expected=8, got={}, data_hex={}",
                data.len(),
                data_hex
            );
        }
        let state = Self::parse_dao_state(&data)
            .unwrap_or_else(|| panic!("DAO state parse failed with validated 8-byte data"));
        let lock_script_hash = ScriptParser::compute_script_hash(&output.lock);
        let deposit_block_number = Self::parse_deposit_block_number(&data);

        Some(ParsedDaoCell {
            lock_script_hash,
            capacity: super::parse_capacity_i64(&output.capacity),
            state,
            deposit_block_number,
        })
    }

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
                if cell.data_size != 8 {
                    return Ok(None);
                }
                if cell.data != [0u8; 8] {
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

    pub fn parse_withdraw_requests(
        network: crate::parser::registry::Network,
        tx: &TransactionView,
        tx_hash: &[u8],
        input_cells: &[(Vec<u8>, i32, CellOutput, String)],
    ) -> anyhow::Result<Vec<ParsedDaoWithdrawRequest>> {
        super::validate_outputs_data_len(&tx.outputs, &tx.outputs_data, &tx.hash);
        tx.outputs
            .iter()
            .zip(tx.outputs_data.iter())
            .enumerate()
            .map(|(idx, (output, data_hex))| -> anyhow::Result<Option<ParsedDaoWithdrawRequest>> {
                let dao_cell = match Self::parse_dao_cell(network, output, data_hex) {
                    Some(c) => c,
                    None => return Ok(None),
                };
                if dao_cell.state != DaoState::WithdrawRequest {
                    return Ok(None);
                }

                let deposit_block_number = dao_cell.deposit_block_number
                    .ok_or_else(|| anyhow::anyhow!(
                        "DAO WithdrawRequest at output index {} has no deposit_block_number, tx_hash=0x{}",
                        idx, hex::encode(tx_hash)
                    ))?;

                let (orig_tx, orig_idx, _, _) = input_cells.get(idx)
                    .ok_or_else(|| anyhow::anyhow!(
                        "DAO WithdrawRequest at output index {} has no corresponding input cell \
                         (input_cells.len()={}), tx_hash=0x{}",
                        idx, input_cells.len(), hex::encode(tx_hash)
                    ))?;

                Ok(Some(ParsedDaoWithdrawRequest {
                    tx_hash: tx_hash.to_vec(),
                    output_index: checked_usize_to_i32(idx, "withdraw request output index")?,
                    lock_script_hash: dao_cell.lock_script_hash,
                    capacity: dao_cell.capacity,
                    deposit_block_number,
                    original_tx_hash: orig_tx.clone(),
                    original_output_index: *orig_idx,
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
    fn test_parse_dao_state_deposit() {
        let deposit_data = [0u8; 8];
        assert_eq!(
            DaoParser::parse_dao_state(&deposit_data),
            Some(DaoState::Deposit)
        );
    }

    #[test]
    fn test_parse_dao_state_withdraw_request() {
        let block_number: u64 = 12345;
        let withdraw_data = block_number.to_le_bytes();
        assert_eq!(
            DaoParser::parse_dao_state(&withdraw_data),
            Some(DaoState::WithdrawRequest)
        );
    }

    #[test]
    fn test_parse_dao_state_invalid_length() {
        let invalid_data = [0u8; 4];
        assert_eq!(DaoParser::parse_dao_state(&invalid_data), None);
    }

    #[test]
    fn test_parse_deposit_block_number() {
        let block_number: u64 = 123456789;
        let data = block_number.to_le_bytes();
        assert_eq!(
            DaoParser::parse_deposit_block_number(&data),
            Some(123456789)
        );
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
    fn test_parse_deposit_block_number_zero_is_none() {
        let data = [0u8; 8];
        assert_eq!(DaoParser::parse_deposit_block_number(&data), None);
    }

    #[test]
    #[should_panic(expected = "DAO cell data length invariant violation while parsing DAO cell")]
    fn test_parse_dao_cell_panics_on_invalid_data_length_for_dao_type() {
        let network = crate::parser::registry::Network::Mainnet;
        let output = crate::rpc::CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: crate::rpc::Script {
                code_hash: "0x".to_string() + &"11".repeat(32),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            },
            type_: Some(crate::rpc::Script {
                code_hash: DAO_CODE_HASH.to_string(),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            }),
        };

        let _ = DaoParser::parse_dao_cell(network, &output, "0x0102");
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

    /// Lane B7: a Nervos DAO cell whose data is not 8 bytes is no deposit
    /// to skip: it is refused with the cell's out point and length.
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
            let err = DaoParser::parse_deposits_from_cells(network, &[0xd7; 32], &cells)
                .expect_err("a Nervos DAO cell of other than 8 data bytes is refused")
                .to_string();
            for named in [
                format!("0x{}:0", hex::encode([0xd7u8; 32])),
                format!("{len} bytes"),
            ] {
                assert!(err.contains(&named), "{len} bytes: {named} in {err}");
            }
        }
    }

    #[test]
    fn test_parse_withdraw_requests_errors_on_missing_input() {
        let network = crate::parser::registry::Network::Mainnet;
        let dao_code_hash = DAO_CODE_HASH.to_string();
        let lock = crate::rpc::Script {
            code_hash: "0x".to_string() + &"11".repeat(32),
            hash_type: "type".to_string(),
            args: "0x".to_string(),
        };
        let dao_type = crate::rpc::Script {
            code_hash: dao_code_hash,
            hash_type: "type".to_string(),
            args: "0x".to_string(),
        };
        let output = crate::rpc::CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: lock.clone(),
            type_: Some(dao_type.clone()),
        };
        let tx = crate::rpc::TransactionView {
            hash: "0x".to_string() + &"aa".repeat(32),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![output.clone(), output],
            outputs_data: vec![
                "0x0100000000000000".to_string(),
                "0x0200000000000000".to_string(),
            ],
            witnesses: vec![],
        };

        let input_cells = vec![(
            vec![0xAB; 32],
            0,
            crate::rpc::CellOutput {
                capacity: "0x174876e800".to_string(),
                lock,
                type_: Some(dao_type),
            },
            "0x00".to_string(),
        )];

        // Should error: output[0] matches input[0], but output[1] has
        // no corresponding input — this is an invariant violation.
        let err = DaoParser::parse_withdraw_requests(network, &tx, &[0xCC; 32], &input_cells)
            .unwrap_err();
        assert!(err.to_string().contains("no corresponding input cell"));
    }

    #[test]
    fn test_parse_withdraw_requests_positional_match() {
        let network = crate::parser::registry::Network::Mainnet;
        let dao_code_hash = DAO_CODE_HASH.to_string();
        let lock = crate::rpc::Script {
            code_hash: "0x".to_string() + &"11".repeat(32),
            hash_type: "type".to_string(),
            args: "0x".to_string(),
        };
        let dao_type = crate::rpc::Script {
            code_hash: dao_code_hash,
            hash_type: "type".to_string(),
            args: "0x".to_string(),
        };
        let output = crate::rpc::CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: lock.clone(),
            type_: Some(dao_type.clone()),
        };
        let tx = crate::rpc::TransactionView {
            hash: "0x".to_string() + &"aa".repeat(32),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![output],
            outputs_data: vec!["0x0100000000000000".to_string()],
            witnesses: vec![],
        };

        let input_cells = vec![(
            vec![0xAB; 32],
            0,
            crate::rpc::CellOutput {
                capacity: "0x174876e800".to_string(),
                lock,
                type_: Some(dao_type),
            },
            "0x00".to_string(),
        )];

        let parsed =
            DaoParser::parse_withdraw_requests(network, &tx, &[0xCC; 32], &input_cells).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].original_tx_hash, vec![0xAB; 32]);
        assert_eq!(parsed[0].original_output_index, 0);
    }

    #[test]
    #[should_panic(expected = "outputs/outputs_data length mismatch")]
    fn test_parse_withdraw_requests_panics_on_outputs_data_length_mismatch() {
        let network = crate::parser::registry::Network::Mainnet;
        let tx = crate::rpc::TransactionView {
            hash: "0x".to_string() + &"bb".repeat(32),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![crate::rpc::CellOutput {
                capacity: "0x174876e800".to_string(),
                lock: crate::rpc::Script {
                    code_hash: "0x".to_string() + &"11".repeat(32),
                    hash_type: "type".to_string(),
                    args: "0x".to_string(),
                },
                type_: None,
            }],
            outputs_data: vec![],
            witnesses: vec![],
        };
        let _ = DaoParser::parse_withdraw_requests(network, &tx, &[0xCC; 32], &[]);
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
            let state = DaoParser::parse_dao_state(&data);
            prop_assert_eq!(state, Some(DaoState::WithdrawRequest));

            let parsed_block = DaoParser::parse_deposit_block_number(&data);
            prop_assert_eq!(parsed_block, Some(block_number));
        }
    }
}
