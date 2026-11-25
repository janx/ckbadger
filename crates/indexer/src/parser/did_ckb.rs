//! did:ckb (Web5 DID) identity-cell parser.
//!
//! did:ckb is an independent identity protocol (docs/metadata/scripts/
//! did-ckb.toml, registry `ProtocolScript::DidCkb`). It is NOT a Spore NFT
//! and must never flow through the Spore/object pipeline or the legacy
//! `ProtocolScript::SporeDid` variant.
//!
//! Identity model (matches the shipped identity store + API routes):
//! - a cell under the did:ckb type script is a did:ckb ITEM when its type
//!   args are an id this index holds: 20 to 32 bytes
//!   ([`DidCkbParser::is_item_id`]). The item id is the args, verbatim. On
//!   chain the args are not fixed-width: live testnet holds both 32-byte and
//!   20-byte ids.
//! - with any other type args the cell is NO item: an ordinary cell under a
//!   type script, where it is created and where it is spent (both see the
//!   type script, so nothing has to be recorded to tell a spend), with no
//!   identity row, no outpoint index row and no collection statistics. Args
//!   shorter than 20 bytes the rule holds the same way.
//! - what the contract admits, and how that is known: a saved copy of the
//!   contract's source (did-ckb-ts, `entry.rs`), whose `entry()` first calls
//!   `check_type_id(0, 20)`, read with that function as `ckb-std` 1.1.0
//!   has it (it loads `args[0..20]`, fails when the args are shorter, and
//!   reads nothing after byte 20). By that reading, a cell whose type args
//!   are longer than 32 bytes can be minted (the first 20 bytes the Type ID,
//!   the rest free), and one whose args are shorter than 20 bytes can be
//!   neither created nor spent. Not established: that the deployed binary
//!   is built from that source, and against which `ckb-std`; and the
//!   did:ckb script is referenced by `type`, so its code cell can be
//!   replaced and any reading holds for one moment. The rule does not rest
//!   on the reading: a cell of any width outside 20 to 32 is an ordinary
//!   cell.
//! - that decision is in ONE place, [`DidCkbParser::is_item_id`], which the
//!   bulk sync's and the live path's classification, the collection
//!   statistics, the activity builder and the API's cell display all read
//!   (lane "rvom harvest", P2d). Both sync paths stopped at such a cell
//!   whose type args were wider than 32 bytes or empty, and indexed one of
//!   1 to 19 bytes as an item.
//! - cell data (a molecule-wrapped CBOR DID document) is not parsed; the
//!   identity entry carries no derived name.

use crate::rpc::{parse_hex_to_bytes, CellOutput, TransactionView};

use super::cell::ParsedCell;
use super::registry::{ProtocolScript, PROTOCOL_REGISTRY};
use super::script::ScriptParser;

/// A did:ckb identity cell parsed from a transaction output.
#[derive(Debug, Clone)]
pub struct ParsedDidCkbCell {
    /// Identity item id: the full type-script args, verbatim.
    pub did_id: Vec<u8>,
    pub owner_lock_hash: Vec<u8>,
}

pub struct DidCkbParser;

impl DidCkbParser {
    /// The widths of a did:ckb item id: from the 20 bytes the contract's
    /// Type ID check reads (by its saved source, read with `ckb-std` 1.1.0;
    /// the deployed binary is not established to be that source: the module
    /// doc says what is known and how), to the 32 bytes every id-keyed row
    /// and the API's item routes hold (`keys::SPORE_OUTPOINT_BY_ID_MAX_ID_LEN`,
    /// `parse_asset_id_max32`).
    pub const ITEM_ID_BYTES: std::ops::RangeInclusive<usize> = 20..=32;

    /// Single classification path for did:ckb type scripts (both networks),
    /// resolved through the bundled metadata registry: the PAIR. Whether a
    /// cell under it is an item is [`Self::is_item`].
    pub fn is_type_script(
        network: crate::parser::registry::Network,
        code_hash: &[u8],
        hash_type: i16,
    ) -> bool {
        PROTOCOL_REGISTRY.is_on(network, code_hash, hash_type, ProtocolScript::DidCkb)
    }

    /// THE one decision of which cells under the did:ckb type script are
    /// did:ckb items: those whose type args are an id this index holds
    /// ([`Self::ITEM_ID_BYTES`]). Every reader asks it, each with the args
    /// of a type script whose pair is did:ckb's.
    pub fn is_item_id(type_args: &[u8]) -> bool {
        Self::ITEM_ID_BYTES.contains(&type_args.len())
    }

    /// Whether a cell under this type script is a did:ckb item: the pair is
    /// did:ckb's and the args are an id ([`Self::is_item_id`]).
    pub fn is_item(
        network: crate::parser::registry::Network,
        code_hash: &[u8],
        hash_type: i16,
        type_args: &[u8],
    ) -> bool {
        Self::is_type_script(network, code_hash, hash_type) && Self::is_item_id(type_args)
    }

    /// The one line a sync path logs for a cell under the did:ckb type
    /// script that is no item, where the cell is created.
    pub fn log_cell_without_an_id(
        sync_path: &'static str,
        tx_hash: &[u8],
        output_index: usize,
        type_args_len: usize,
    ) {
        tracing::warn!(
            sync_path,
            tx = %format!("0x{}", hex::encode(tx_hash)),
            output_index,
            type_args_len,
            "cell under the did:ckb type script is no did:ckb item: its type args are no id \
             (an id is {} to {} bytes); indexed as an ordinary cell",
            Self::ITEM_ID_BYTES.start(),
            Self::ITEM_ID_BYTES.end()
        );
    }

    /// Parse a did:ckb item from an RPC output (live sync path). `None` for
    /// a cell that is no did:ckb item: not did:ckb-typed, or did:ckb-typed
    /// with type args that are no id.
    pub fn parse_did_cell(
        network: crate::parser::registry::Network,
        output: &CellOutput,
    ) -> Option<ParsedDidCkbCell> {
        let type_script = output.type_.as_ref()?;
        if !Self::is_type_script(
            network,
            &parse_hex_to_bytes(&type_script.code_hash),
            ScriptParser::hash_type_to_i16(&type_script.hash_type),
        ) {
            return None;
        }
        let did_id = parse_hex_to_bytes(&type_script.args);
        if !Self::is_item_id(&did_id) {
            return None;
        }

        Some(ParsedDidCkbCell {
            did_id,
            owner_lock_hash: ScriptParser::compute_script_hash(&output.lock),
        })
    }

    /// Parse a did:ckb item from a `ParsedCell` (bulk facts path, the API's
    /// cell display). `None` for a cell that is no did:ckb item: not
    /// did:ckb-typed, or did:ckb-typed with type args that are no id.
    pub fn parse_did_parsed_cell(
        network: crate::parser::registry::Network,
        cell: &ParsedCell,
    ) -> Option<ParsedDidCkbCell> {
        let type_code_hash = cell.type_code_hash.as_ref()?;
        let type_args = cell.type_args.as_ref()?;
        if !Self::is_item(network, type_code_hash, cell.type_hash_type?, type_args) {
            return None;
        }

        Some(ParsedDidCkbCell {
            did_id: type_args.clone(),
            owner_lock_hash: cell.lock_script_hash.clone(),
        })
    }

    /// The outputs of `tx` under the did:ckb type script that are no item,
    /// each with its output index and the length of its type args: what the
    /// live path logs where they are created.
    pub fn outputs_without_an_id(
        network: crate::parser::registry::Network,
        tx: &TransactionView,
    ) -> Vec<(usize, usize)> {
        tx.outputs
            .iter()
            .enumerate()
            .filter_map(|(output_index, output)| {
                let type_script = output.type_.as_ref()?;
                if !Self::is_type_script(
                    network,
                    &parse_hex_to_bytes(&type_script.code_hash),
                    ScriptParser::hash_type_to_i16(&type_script.hash_type),
                ) {
                    return None;
                }
                let type_args = parse_hex_to_bytes(&type_script.args);
                (!Self::is_item_id(&type_args)).then_some((output_index, type_args.len()))
            })
            .collect()
    }

    /// Parse all did:ckb identity cells in a transaction's outputs, preserving
    /// real output indices (live sync path).
    pub fn parse_did_cells_with_output_indices(
        network: crate::parser::registry::Network,
        tx: &TransactionView,
    ) -> Vec<(usize, ParsedDidCkbCell)> {
        tx.outputs
            .iter()
            .enumerate()
            .filter_map(|(output_index, output)| {
                Self::parse_did_cell(network, output).map(|did| (output_index, did))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::cell::CellParser;
    use crate::parser::spore::SPORE_CODE_HASH_MAINNET_V2;
    use crate::parser::test_helpers::{create_lock_script, real_did_ckb};
    use crate::rpc::Script;

    #[test]
    fn test_real_did_ckb_code_hashes_classify_on_both_networks() {
        use crate::parser::registry::Network;
        // Each network's reference on its own network, and nothing on the
        // other (re-sync round E, rule 1).
        let testnet = parse_hex_to_bytes(real_did_ckb::TYPE_CODE_HASH_TESTNET);
        assert!(
            DidCkbParser::is_type_script(Network::Testnet, &testnet, 1),
            "did:ckb testnet code_hash must classify as did:ckb"
        );
        assert!(!DidCkbParser::is_type_script(Network::Mainnet, &testnet, 1));
        let mainnet = parse_hex_to_bytes(real_did_ckb::TYPE_CODE_HASH_MAINNET);
        assert!(
            DidCkbParser::is_type_script(Network::Mainnet, &mainnet, 1),
            "did:ckb mainnet code_hash must classify as did:ckb"
        );
        assert!(!DidCkbParser::is_type_script(Network::Testnet, &mainnet, 1));
    }

    #[test]
    fn test_real_testnet_did_ckb_cell_parses_item_id_from_args() {
        let network = crate::parser::registry::Network::Testnet;
        // Live-path parse of the audited testnet cell 0x00290adc…:0
        // (block 18082860): the identity item id is the full type-script args.
        let (output, _data_hex) = real_did_ckb::cell_32();
        let parsed = DidCkbParser::parse_did_cell(network, &output)
            .expect("real did:ckb cell must be classified by the live parse path");
        assert_eq!(
            parsed.did_id,
            parse_hex_to_bytes(real_did_ckb::CELL_32_ARGS),
            "item id must be the exact type-script args"
        );
        assert_eq!(
            parsed.owner_lock_hash,
            ScriptParser::compute_script_hash(&output.lock)
        );
    }

    #[test]
    fn test_real_testnet_did_ckb_20_byte_args_cell_parses_in_bulk_path() {
        let network = crate::parser::registry::Network::Testnet;
        // 31 of 421 live testnet did:ckb cells carry 20-byte args. The bulk
        // (ParsedCell) path must classify them and preserve the exact 20-byte
        // item id.
        let (output, data_hex) = real_did_ckb::cell_20();
        let parsed_cell = CellParser::parse_output(&output, data_hex).expect("parsed cell");
        let parsed = DidCkbParser::parse_did_parsed_cell(network, &parsed_cell)
            .expect("real 20-byte-args did:ckb cell must be classified by the bulk parse path");
        let expected_id = parse_hex_to_bytes(real_did_ckb::CELL_20_ARGS);
        assert_eq!(expected_id.len(), 20);
        assert_eq!(
            parsed.did_id, expected_id,
            "20-byte item id must be preserved verbatim"
        );
        assert_eq!(parsed.owner_lock_hash, parsed_cell.lock_script_hash);
    }

    #[test]
    fn test_live_and_bulk_paths_agree_on_real_cells() {
        let network = crate::parser::registry::Network::Testnet;
        for (output, data_hex) in [real_did_ckb::cell_32(), real_did_ckb::cell_20()] {
            let live = DidCkbParser::parse_did_cell(network, &output).expect("live parse");
            let parsed_cell = CellParser::parse_output(&output, data_hex).expect("parsed cell");
            let bulk =
                DidCkbParser::parse_did_parsed_cell(network, &parsed_cell).expect("bulk parse");
            assert_eq!(live.did_id, bulk.did_id);
            assert_eq!(live.owner_lock_hash, bulk.owner_lock_hash);
        }
    }

    /// Lane "rvom harvest", P2d: the one decision, by the width of the type
    /// args, and the two parse paths and the live path's list reading it
    /// alike: an id of 20 to 32 bytes is an item, any other args are none.
    #[test]
    fn test_a_did_ckb_typed_cell_is_an_item_exactly_when_its_type_args_are_an_id() {
        let network = crate::parser::registry::Network::Mainnet;
        let code_hash = parse_hex_to_bytes(real_did_ckb::TYPE_CODE_HASH_MAINNET);
        assert_eq!(
            *DidCkbParser::ITEM_ID_BYTES.end(),
            ckbadger_store::keys::SPORE_OUTPOINT_BY_ID_MAX_ID_LEN,
            "the widest id is the widest the outpoint reverse index holds"
        );
        for (len, is_item) in [
            (0usize, false),
            (1, false),
            (19, false),
            (20, true),
            (21, true),
            (31, true),
            (32, true),
            (33, false),
            (64, false),
        ] {
            let args = vec![0x5a; len];
            assert_eq!(DidCkbParser::is_item_id(&args), is_item, "{len} bytes");
            assert_eq!(
                DidCkbParser::is_item(network, &code_hash, 1, &args),
                is_item,
                "{len} bytes, by the pair"
            );
            // not the pair: no item, whatever the args
            assert!(
                !DidCkbParser::is_item(network, &[0x99; 32], 1, &args),
                "{len} bytes"
            );
            assert!(
                !DidCkbParser::is_item(network, &code_hash, 0, &args),
                "{len} bytes"
            );

            let output = CellOutput {
                capacity: "0x174876e800".to_string(),
                lock: create_lock_script(),
                type_: Some(Script {
                    code_hash: real_did_ckb::TYPE_CODE_HASH_MAINNET.to_string(),
                    hash_type: "type".to_string(),
                    args: format!("0x{}", hex::encode(&args)),
                }),
            };
            let live = DidCkbParser::parse_did_cell(network, &output);
            let parsed_cell = CellParser::parse_output(&output, "0x").expect("parsed cell");
            let bulk = DidCkbParser::parse_did_parsed_cell(network, &parsed_cell);
            assert_eq!(
                (live.map(|did| did.did_id), bulk.map(|did| did.did_id)),
                (is_item.then(|| args.clone()), is_item.then(|| args.clone())),
                "{len} bytes: both parse paths"
            );
            let tx = TransactionView {
                hash: "0xaa".to_string(),
                version: "0x0".to_string(),
                cell_deps: vec![],
                header_deps: vec![],
                inputs: vec![],
                outputs: vec![
                    CellOutput {
                        capacity: "0x174876e800".to_string(),
                        lock: create_lock_script(),
                        type_: None,
                    },
                    output,
                ],
                outputs_data: vec!["0x".to_string(), "0x".to_string()],
                witnesses: vec![],
            };
            assert_eq!(
                DidCkbParser::parse_did_cells_with_output_indices(network, &tx).len(),
                usize::from(is_item),
                "{len} bytes: the items of a transaction"
            );
            assert_eq!(
                DidCkbParser::outputs_without_an_id(network, &tx),
                if is_item { vec![] } else { vec![(1, len)] },
                "{len} bytes: the cells of a transaction that are no item"
            );
        }
    }

    #[test]
    fn test_spore_nft_cell_is_not_did_ckb() {
        let network = crate::parser::registry::Network::Mainnet;
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(Script {
                code_hash: SPORE_CODE_HASH_MAINNET_V2.to_string(),
                hash_type: "data1".to_string(),
                args: "0x1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef"
                    .to_string(),
            }),
        };
        assert!(DidCkbParser::parse_did_cell(network, &output).is_none());
        assert!(!DidCkbParser::is_type_script(
            network,
            &parse_hex_to_bytes(SPORE_CODE_HASH_MAINNET_V2),
            1
        ));
    }

    #[test]
    fn test_bit_cell_is_not_did_ckb() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::parser::bit_cell::BIT_CELL_CODE_HASH_MAINNET;
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: Some(Script {
                code_hash: BIT_CELL_CODE_HASH_MAINNET.to_string(),
                hash_type: "type".to_string(),
                args: "0x1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef"
                    .to_string(),
            }),
        };
        assert!(DidCkbParser::parse_did_cell(network, &output).is_none());
        assert!(!DidCkbParser::is_type_script(
            network,
            &parse_hex_to_bytes(BIT_CELL_CODE_HASH_MAINNET),
            1
        ));
    }

    #[test]
    fn test_typeless_cell_is_not_did_ckb() {
        let network = crate::parser::registry::Network::Mainnet;
        let output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: None,
        };
        assert!(DidCkbParser::parse_did_cell(network, &output).is_none());
    }

    #[test]
    fn test_parse_did_cells_with_output_indices_preserves_real_index() {
        let network = crate::parser::registry::Network::Testnet;
        let (did_output, _) = real_did_ckb::cell_32();
        let plain_output = CellOutput {
            capacity: "0x174876e800".to_string(),
            lock: create_lock_script(),
            type_: None,
        };
        let tx = TransactionView {
            hash: "0xaa".to_string(),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![],
            outputs: vec![plain_output, did_output],
            outputs_data: vec!["0x".to_string(), real_did_ckb::CELL_32_DATA.to_string()],
            witnesses: vec![],
        };

        let parsed = DidCkbParser::parse_did_cells_with_output_indices(network, &tx);
        assert_eq!(parsed.len(), 1);
        assert_eq!(
            parsed[0].0, 1,
            "did cell at output index 1 must preserve real index"
        );
        assert_eq!(
            parsed[0].1.did_id,
            parse_hex_to_bytes(real_did_ckb::CELL_32_ARGS)
        );
    }
}
