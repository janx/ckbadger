//! Fiber Network protocol detector: describes a transaction's Fiber shape as
//! activity actions.
//!
//! Stateless (plan 2026-11-12 §2.1): the actions come from the transaction's
//! shape alone (`fiber_tx::FiberTxShape`, the parser's role function on each
//! cell), never from what the indexer tracks, so the bulk history branch and
//! the live writer build identical rows without sharing state. One action per
//! Fiber-role input, in input order, then one `channel_open` per funding
//! output, in output order; every action names the out points of the Fiber
//! cells it describes. Which channel an action belongs to — or that it belongs
//! to none — the API resolves when it reads it (`routes::fiber`).

use anyhow::Result;
use ckbadger_store::types::ProtocolAction;

use crate::parser::fiber::{is_commitment_lock, is_funding_lock};
use crate::parser::registry::Network;

use super::activities::{OwnerAccum, ProtocolDetector, TxView};
use super::fiber_tx::{CommitmentOutput, FiberInput, FiberOutPoint, FiberTxShape};

/// Fiber lock classification for a code hash: the batch / transaction
/// prefilter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FiberLockType {
    FundingLock,
    CommitmentLock,
    Other,
}

/// The Fiber lock a lock script's pair runs on `network`: the batch /
/// transaction prefilter (each cell's role is the role function's, on the
/// same network).
fn classify_lock(
    network: crate::parser::registry::Network,
    code_hash: &[u8],
    hash_type: i16,
) -> FiberLockType {
    if is_funding_lock(network, code_hash, hash_type) {
        FiberLockType::FundingLock
    } else if is_commitment_lock(network, code_hash, hash_type) {
        FiberLockType::CommitmentLock
    } else {
        FiberLockType::Other
    }
}

pub(crate) struct FiberDetector {
    /// The network whose Fiber deployments decide each cell's role.
    network: Network,
}

impl FiberDetector {
    pub fn new(network: Network) -> Self {
        Self { network }
    }
}

fn hex(bytes: &[u8]) -> serde_json::Value {
    serde_json::json!(format!("0x{}", hex::encode(bytes)))
}

/// The actions describing a transaction's Fiber shape. The transaction's
/// first commitment-role output C belongs to its FIRST Fiber input (plan
/// rvom R1: a commitment lock checks its successor at output 0 only, so a
/// channel has one commitment cell at a time):
///
/// - the first Fiber input, a funding cell: `force_close` when C exists, else
///   `channel_close`; a later funding input: `channel_close`. Both carry
///   `channelOutpoint` (the spent funding cell, the channel's identity),
///   `capacity`, `fundingLockArgs`; the force close adds C's
///   `commitmentLockArgs`, `commitmentOutputIndex` and `commitmentOutpoint`;
/// - the first Fiber input, a commitment cell: `commitment_revocation` when C
///   exists (`oldCommitmentLockArgs`, `newCommitmentLockArgs`,
///   `newCommitmentOutputIndex`, plus `oldCommitmentOutpoint` and
///   `newCommitmentOutpoint`), else `settlement`; a later commitment input:
///   `settlement` (`capacity`, `commitmentLockArgs`, plus `commitmentOutpoint`);
/// - each funding output: `channel_open` — `channelOutpoint`, `capacity`,
///   `fundingLockArgs`, the UDT when typed, and `participants` (the
///   transaction's locks with no Fiber role, sorted: the channel row's
///   participants, by the same shape).
///
/// Stateless: the actions name the cells; which channel each belongs to — a
/// commitment cell no channel tracked belongs to none — the API resolves when
/// it reads them.
///
/// Two rules, both kept (re-sync round B, round 2, R1): these actions give C
/// to the FIRST Fiber input; the channel rows (`fiber_tx::resolve`) give it
/// to the first TRACKED Fiber input. They agree whenever the first Fiber
/// input is tracked (a funding cell always is). They differ when an
/// untracked commitment-lock cell is spent ahead of a tracked Fiber input in
/// a transaction with a commitment output:
///
/// - ahead of a funding cell: the actions read a `commitment_revocation` of
///   the untracked cell and a `channel_close` of the funding cell; the store
///   holds that channel `ForceClosed`, C its commitment;
/// - ahead of a tracked commitment cell: the actions read a
///   `commitment_revocation` of the untracked cell and a `settlement` of the
///   tracked one; the store rotates that channel to C.
///
/// The channel row is the store's reading, and the channel page states it.
/// Neither reading is the chain's own for that shape (which input's lock
/// validated C is in the witnesses' unlock paths, which neither reads), and
/// only someone who can unlock both cells can write it. Tests hold both
/// shapes: `the_first_fiber_input_owns_the_commitment_output_whether_tracked_or_not`
/// here, `rollback_property::every_fiber_shape_is_indexed_alike_by_both_sync_paths`
/// and the API's `an_untracked_commitment_spent_ahead_reads_as_each_rule_says`.
///
/// Every transaction shape on mainnet today has one Fiber cell of one role,
/// so it gets the one action and the fields it always had; the out-point
/// fields are new.
pub(crate) fn fiber_shape_actions(shape: &FiberTxShape<'_>) -> Vec<ProtocolAction> {
    let first_output = shape.commitment_outputs.first();
    let output_point =
        |output: &CommitmentOutput<'_>| hex(&FiberOutPoint::new(shape.tx_hash, output.index).key());
    let mut actions = Vec::new();
    for (position, input) in shape.inputs.iter().enumerate() {
        // The output belongs to the first Fiber input only.
        let owned_output = first_output.filter(|_| position == 0);
        let mut meta = serde_json::Map::new();
        let action = match (input, owned_output) {
            (FiberInput::Funding { cell, args }, owned_output) => {
                meta.insert("channelOutpoint".into(), hex(&cell.out_point.key()));
                meta.insert(
                    "capacity".into(),
                    serde_json::json!(cell.capacity.to_string()),
                );
                meta.insert("fundingLockArgs".into(), hex(args.pubkey_hash));
                match owned_output {
                    Some(output) => {
                        meta.insert("commitmentLockArgs".into(), hex(output.lock_args));
                        meta.insert(
                            "commitmentOutputIndex".into(),
                            serde_json::json!(output.index),
                        );
                        meta.insert("commitmentOutpoint".into(), output_point(output));
                        "force_close"
                    }
                    None => "channel_close",
                }
            }
            (FiberInput::Commitment { cell, .. }, Some(output)) => {
                meta.insert("oldCommitmentLockArgs".into(), hex(cell.lock_args));
                meta.insert("newCommitmentLockArgs".into(), hex(output.lock_args));
                meta.insert(
                    "newCommitmentOutputIndex".into(),
                    serde_json::json!(output.index),
                );
                meta.insert("oldCommitmentOutpoint".into(), hex(&cell.out_point.key()));
                meta.insert("newCommitmentOutpoint".into(), output_point(output));
                "commitment_revocation"
            }
            (FiberInput::Commitment { cell, .. }, None) => {
                meta.insert(
                    "capacity".into(),
                    serde_json::json!(cell.capacity.to_string()),
                );
                meta.insert("commitmentLockArgs".into(), hex(cell.lock_args));
                meta.insert("commitmentOutpoint".into(), hex(&cell.out_point.key()));
                "settlement"
            }
        };
        meta.insert("event".into(), serde_json::json!(action));
        actions.push(ProtocolAction::new(
            PROTOCOL,
            action,
            serde_json::Value::Object(meta),
        ));
    }
    for funding in &shape.funding_outputs {
        let mut meta = serde_json::Map::new();
        meta.insert("event".into(), serde_json::json!("channel_open"));
        meta.insert(
            "channelOutpoint".into(),
            hex(&FiberOutPoint::new(shape.tx_hash, funding.index).key()),
        );
        meta.insert(
            "capacity".into(),
            serde_json::json!(funding.capacity.to_string()),
        );
        meta.insert("fundingLockArgs".into(), hex(funding.args.pubkey_hash));
        // UDT-funded channels carry the funding output's type script hash
        // and token amount; CKB-only channels carry neither key.
        if let Some(udt) = &funding.udt {
            meta.insert("udtTypeHash".into(), hex(&udt.type_script_hash));
            meta.insert(
                "udtAmount".into(),
                serde_json::json!(udt.amount.to_string()),
            );
        }
        // The transaction's locks with no Fiber role, sorted: the same set
        // the channel row records (plan rvom R2).
        meta.insert(
            "participants".into(),
            serde_json::Value::Array(shape.participants.iter().map(|p| hex(p)).collect()),
        );
        actions.push(ProtocolAction::new(
            PROTOCOL,
            "channel_open",
            serde_json::Value::Object(meta),
        ));
    }
    actions
}

/// The protocol id of this detector's actions (`docs/metadata/protocols.toml`).
const PROTOCOL: &str = "fiber";

impl ProtocolDetector for FiberDetector {
    fn protocol(&self) -> &'static str {
        PROTOCOL
    }

    fn might_apply_batch(
        &self,
        lock_code_hashes: &std::collections::HashSet<[u8; 32]>,
        _type_code_hashes: &std::collections::HashSet<[u8; 32]>,
    ) -> bool {
        lock_code_hashes.iter().any(|h| {
            crate::parser::registry::HASH_TYPES
                .iter()
                .any(|&ht| classify_lock(self.network, h, ht) != FiberLockType::Other)
        })
    }

    fn might_apply(&self, tx: &TxView<'_>) -> bool {
        tx.inputs.iter().any(|input| {
            classify_lock(self.network, input.lock_code_hash, input.lock_hash_type)
                != FiberLockType::Other
        }) || tx.outputs.iter().any(|output| {
            classify_lock(self.network, output.lock_code_hash, output.lock_hash_type)
                != FiberLockType::Other
        })
    }

    /// Fiber channel lifecycle actions are properties of the TRANSACTION, not
    /// of any single owner: a force close is a funding-lock input becoming a
    /// commitment-lock output, and in the normal case those fiber locks are
    /// the tx's ONLY owners. Emitting per-owner and skipping fiber-lock owners
    /// therefore dropped the action entirely for exactly the shapes that
    /// matter.
    ///
    /// The actions are emitted for every owner instead, carrying
    /// owner-independent metadata; `dedup_protocol_actions` collapses the
    /// identical copies into the transaction's actions. Channel participants
    /// are named inside the metadata (the non-fiber owners), so the fiber
    /// locks never become participants of the channel they implement.
    fn detect(
        &self,
        tx: &TxView<'_>,
        _owner_lock_hash: &[u8],
        _accum: &OwnerAccum<'_>,
        _item_deltas: &[ckbadger_store::types::ItemDelta],
        _type_calls: &[ckbadger_store::types::TypeCallEntry],
        _lock_calls: &[ckbadger_store::types::LockCallEntry],
    ) -> Result<Vec<ProtocolAction>> {
        Ok(match FiberTxShape::from_tx_view(self.network, tx)? {
            Some(shape) => fiber_shape_actions(&shape),
            None => Vec::new(),
        })
    }
}

#[cfg(test)]
#[allow(clippy::useless_vec)]
mod tests {
    use super::*;
    use ckbadger_store::keys;

    /// `channelOutpoint` as the detector writes it: `0x` + the 36-byte out
    /// point.
    fn encode_channel_outpoint(tx_hash: &[u8], output_index: u32) -> anyhow::Result<String> {
        Ok(format!(
            "0x{}",
            hex::encode(keys::encode_fiber_outpoint(tx_hash, output_index))
        ))
    }
    use crate::db::writer::activities::{build_tx_actions_for_block, OutputCellView, TxView};
    use crate::parser::fiber::{
        COMMITMENT_LOCK_CODE_HASH_MAINNET, FUNDING_LOCK_CODE_HASH_MAINNET,
        FUNDING_LOCK_CODE_HASH_TESTNET,
    };
    use crate::rpc::parse_hex_to_bytes;
    use ckbadger_store::types::TAG_PROTOCOL;

    struct OwnedInput {
        previous_tx_hash: Vec<u8>,
        previous_output_index: u32,
        lock_script_hash: Vec<u8>,
        lock_code_hash: Vec<u8>,
        lock_args: Vec<u8>,
        type_code_hash: Option<Vec<u8>>,
        type_args: Option<Vec<u8>>,
        capacity: i64,
        data: Vec<u8>,
    }

    impl OwnedInput {
        fn view(&self) -> crate::db::writer::activities::InputCellView<'_> {
            let network = crate::parser::registry::Network::Mainnet;
            crate::db::writer::activities::InputCellView {
                previous_tx_hash: &self.previous_tx_hash,
                previous_output_index: self.previous_output_index,
                lock_script_hash: &self.lock_script_hash,
                lock_code_hash: &self.lock_code_hash,
                lock_hash_type: 1,
                lock_args: &self.lock_args,
                capacity: self.capacity,
                occupied_capacity: 61_00000000,
                type_code_hash: self.type_code_hash.as_deref(),
                type_hash_type: Some(1),
                type_script_hash: None,
                type_args: self.type_args.as_deref(),
                // What a consumed cell brings on every path: for a cell of a
                // UDT pair, the amount recorded when it was created, which is
                // the amount rule's reading of its data (the fixture holds
                // the data; the paths hold the recorded amount). The builder
                // stops at a UDT cell of 16 bytes or more that brings none.
                udt_amount: self
                    .type_code_hash
                    .as_deref()
                    .and_then(|code_hash| {
                        crate::parser::UdtParser::is_udt_code_hash_bytes(network, code_hash, 1)
                    })
                    .and_then(|_| crate::parser::UdtParser::parse_amount(&self.data)),
                item_id: None,
                dotcell: None,
                data_size: self.data.len() as i32,
                data: &self.data,
                is_dao_withdraw_request: false,
                dao_compensation: None,
            }
        }
    }

    fn make_input_with_lock(
        lock_hash_byte: u8,
        lock_code_hash: Vec<u8>,
        lock_args: Vec<u8>,
        capacity: i64,
        type_code_hash: Option<Vec<u8>>,
        type_args: Option<Vec<u8>>,
    ) -> OwnedInput {
        OwnedInput {
            previous_tx_hash: vec![lock_hash_byte; 32],
            previous_output_index: 0,
            lock_script_hash: vec![lock_hash_byte; 32],
            lock_code_hash,
            lock_args,
            capacity,
            type_code_hash,
            type_args,
            data: vec![],
        }
    }

    struct OwnedOutput {
        lock_script_hash: Vec<u8>,
        lock_code_hash: Vec<u8>,
        lock_args: Vec<u8>,
        type_code_hash: Option<Vec<u8>>,
        type_args: Option<Vec<u8>>,
        type_script_hash: Option<Vec<u8>>,
        capacity: i64,
        data: Vec<u8>,
    }

    impl OwnedOutput {
        fn view(&self) -> OutputCellView<'_> {
            OutputCellView {
                capacity: self.capacity,
                lock_code_hash: &self.lock_code_hash,
                lock_hash_type: 1,
                lock_args: &self.lock_args,
                lock_script_hash: &self.lock_script_hash,
                type_code_hash: self.type_code_hash.as_deref(),
                type_hash_type: Some(1),
                type_args: self.type_args.as_deref(),
                type_script_hash: self.type_script_hash.as_deref(),
                data_hash: &[],
                data_size: self.data.len() as i32,
                data: &self.data,
                item: None,
            }
        }
    }

    fn make_output_with_lock(
        lock_hash_byte: u8,
        lock_code_hash: Vec<u8>,
        lock_args: Vec<u8>,
        capacity: i64,
        type_code_hash: Option<Vec<u8>>,
        type_args: Option<Vec<u8>>,
    ) -> OwnedOutput {
        let type_script_hash = type_code_hash.as_ref().map(|code_hash| {
            crate::parser::script::ScriptParser::compute_script_hash_raw(
                code_hash,
                1,
                type_args.as_deref().unwrap_or(&[]),
            )
        });
        OwnedOutput {
            lock_script_hash: vec![lock_hash_byte; 32],
            lock_code_hash,
            lock_args,
            capacity,
            type_code_hash,
            type_args,
            type_script_hash,
            data: vec![],
        }
    }

    #[test]
    fn test_channel_open() {
        let network = crate::parser::registry::Network::Mainnet;
        // Funding-lock output, no funding-lock input -> channel_open
        let funding_code_hash = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        let standard_lock = vec![0x11; 32];

        let funding_owner: u8 = 0xF0; // funding lock owner (should NOT get action)
        let participant: u8 = 0xAA; // regular participant (SHOULD get action)

        let funding_args = vec![0xBB; 20]; // pubkey_hash

        // participant sends CKB, funding-lock output created
        let input = make_input_with_lock(
            participant,
            standard_lock.clone(),
            vec![0x22; 20],
            200_00000000,
            None,
            None,
        );

        let outputs = vec![
            make_output_with_lock(
                funding_owner,
                funding_code_hash.clone(),
                funding_args.clone(),
                145_00000000,
                None,
                None,
            ),
            make_output_with_lock(
                participant,
                standard_lock,
                vec![0x22; 20],
                55_00000000,
                None,
                None,
            ),
        ];

        let tx_hash = [0x40; 32];
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &tx_hash,
            block_hash: &[0xC0; 32],
            tx_index: 1,
            block_number: 5000,
            timestamp: 1_700_200_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> =
            vec![Box::new(FiberDetector::new(Network::Mainnet))];
        let actions_list = build_tx_actions_for_block(network, &[tx], &detectors).unwrap();

        assert_eq!(actions_list.len(), 1);
        let actions = &actions_list[0];

        // Protocol actions are TX-level — check for channel_open
        let open_action = actions
            .protocol_actions
            .iter()
            .find(|a| a.protocol == "fiber" && a.action == "channel_open")
            .expect("should have fiber channel_open action");

        // Participant should have TAG_PROTOCOL
        let participant_p = actions
            .participants
            .iter()
            .find(|p| p.id == ckbadger_store::types::ParticipantId::Lock([participant; 32]))
            .expect("participant should be present");
        assert!(participant_p.tags & TAG_PROTOCOL != 0);

        // Verify metadata
        let meta = open_action.metadata_value().unwrap();
        assert_eq!(meta["event"], "channel_open");
        assert!(meta["channelOutpoint"].as_str().unwrap().starts_with("0x"));
        assert_eq!(meta["capacity"], "14500000000");
        assert_eq!(
            meta["fundingLockArgs"],
            format!("0x{}", hex::encode(&funding_args))
        );

        // Verify outpoint encoding: tx_hash + output_index(0) as LE u32
        let expected_outpoint = {
            let mut buf = Vec::with_capacity(36);
            buf.extend_from_slice(&tx_hash);
            buf.extend_from_slice(&0u32.to_le_bytes());
            format!("0x{}", hex::encode(&buf))
        };
        assert_eq!(meta["channelOutpoint"], expected_outpoint);

        // Funding lock owner should still be a participant (but protocol_actions are TX-level)
        assert!(actions
            .participants
            .iter()
            .any(|p| p.id == ckbadger_store::types::ParticipantId::Lock([funding_owner; 32])));
    }

    #[test]
    fn test_channel_close() {
        let network = crate::parser::registry::Network::Mainnet;
        // Funding-lock input consumed, no commitment-lock output -> channel_close
        let funding_code_hash = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        let standard_lock = vec![0x11; 32];

        let funding_owner: u8 = 0xF0;
        let participant: u8 = 0xAA;

        let funding_args = vec![0xBB; 20];

        // funding-lock input consumed
        let input = make_input_with_lock(
            funding_owner,
            funding_code_hash.clone(),
            funding_args.clone(),
            145_00000000,
            None,
            None,
        );

        // output goes to participant (standard lock, no commitment lock)
        let outputs = vec![make_output_with_lock(
            participant,
            standard_lock,
            vec![0x22; 20],
            145_00000000,
            None,
            None,
        )];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x41; 32],
            block_hash: &[0xC1; 32],
            tx_index: 1,
            block_number: 5001,
            timestamp: 1_700_200_010,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> =
            vec![Box::new(FiberDetector::new(Network::Mainnet))];
        let actions_list = build_tx_actions_for_block(network, &[tx], &detectors).unwrap();

        assert_eq!(actions_list.len(), 1);
        let actions = &actions_list[0];

        let close_action = actions
            .protocol_actions
            .iter()
            .find(|a| a.protocol == "fiber" && a.action == "channel_close")
            .expect("should have fiber channel_close action");
        let meta = close_action.metadata_value().unwrap();
        assert_eq!(meta["event"], "channel_close");
        assert_eq!(
            meta["channelOutpoint"],
            encode_channel_outpoint(&[funding_owner; 32], 0).unwrap()
        );
        assert_eq!(meta["capacity"], "14500000000");
        assert_eq!(
            meta["fundingLockArgs"],
            format!("0x{}", hex::encode(&funding_args))
        );

        // Funding lock owner should still be a participant
        assert!(actions
            .participants
            .iter()
            .any(|p| p.id == ckbadger_store::types::ParticipantId::Lock([funding_owner; 32])));
    }

    #[test]
    fn test_force_close() {
        let network = crate::parser::registry::Network::Mainnet;
        // Funding-lock input consumed + commitment-lock output -> force_close
        let funding_code_hash = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        let commitment_code_hash = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_MAINNET);
        let standard_lock = vec![0x11; 32];

        let funding_owner: u8 = 0xF0;
        let commitment_owner: u8 = 0xF1;
        let participant: u8 = 0xAA;

        let funding_args = vec![0xBB; 20];
        // commitment lock args: 20B pubkey_hash + 8B delay_epoch + 8B version + 20B settlement_hash + 1B flag = 57B
        let mut commitment_args = vec![0xCC; 20]; // pubkey_hash
        commitment_args.extend_from_slice(&100u64.to_le_bytes()); // delay_epoch
        commitment_args.extend_from_slice(&1u64.to_be_bytes()); // version
        commitment_args.extend_from_slice(&[0xDD; 20]); // settlement_hash
        commitment_args.push(0x01); // settlement_flag

        // funding-lock input consumed
        let input = make_input_with_lock(
            funding_owner,
            funding_code_hash,
            funding_args.clone(),
            145_00000000,
            None,
            None,
        );

        // commitment-lock output created + some CKB back to participant
        let outputs = vec![
            make_output_with_lock(
                commitment_owner,
                commitment_code_hash,
                commitment_args.clone(),
                100_00000000,
                None,
                None,
            ),
            make_output_with_lock(
                participant,
                standard_lock,
                vec![0x22; 20],
                45_00000000,
                None,
                None,
            ),
        ];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x42; 32],
            block_hash: &[0xC2; 32],
            tx_index: 1,
            block_number: 5002,
            timestamp: 1_700_200_020,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> =
            vec![Box::new(FiberDetector::new(Network::Mainnet))];
        let actions_list = build_tx_actions_for_block(network, &[tx], &detectors).unwrap();

        assert_eq!(actions_list.len(), 1);
        let actions = &actions_list[0];

        let force_action = actions
            .protocol_actions
            .iter()
            .find(|a| a.protocol == "fiber" && a.action == "force_close")
            .expect("should have fiber force_close action");
        let meta = force_action.metadata_value().unwrap();
        assert_eq!(meta["event"], "force_close");
        assert_eq!(
            meta["channelOutpoint"],
            encode_channel_outpoint(&[funding_owner; 32], 0).unwrap()
        );
        assert_eq!(meta["capacity"], "14500000000");
        assert_eq!(
            meta["fundingLockArgs"],
            format!("0x{}", hex::encode(&funding_args))
        );
        assert_eq!(
            meta["commitmentLockArgs"],
            format!("0x{}", hex::encode(&commitment_args))
        );

        // All participants should be present
        assert!(actions
            .participants
            .iter()
            .any(|p| p.id == ckbadger_store::types::ParticipantId::Lock([funding_owner; 32])));
        assert!(actions
            .participants
            .iter()
            .any(|p| p.id == ckbadger_store::types::ParticipantId::Lock([commitment_owner; 32])));
    }

    /// resync/protocol-pairs: the funding and commitment locks are Fiber locks
    /// by their registered pairs only. A channel's funding output, or a
    /// commitment input, under the lock's code hash by `data` (a pair anyone
    /// can lock a cell with; no such binary runs) writes no Fiber action and
    /// stays a called lock.
    #[test]
    fn fiber_locks_act_only_by_their_registered_pairs() {
        let detectors: Vec<Box<dyn ProtocolDetector>> =
            vec![Box::new(FiberDetector::new(Network::Mainnet))];
        let funding_code_hash = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        let input = make_input_with_lock(
            0xAA,
            vec![0x11; 32],
            vec![0x22; 20],
            200_00000000,
            None,
            None,
        );
        let outputs = [
            make_output_with_lock(
                0xF0,
                funding_code_hash.clone(),
                vec![0xBB; 20],
                145_00000000,
                None,
                None,
            ),
            make_output_with_lock(
                0xAA,
                vec![0x11; 32],
                vec![0x22; 20],
                55_00000000,
                None,
                None,
            ),
        ];
        let open = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x40; 32],
            block_hash: &[0xC0; 32],
            tx_index: 1,
            block_number: 5000,
            timestamp: 1_700_200_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };
        crate::db::writer::activities::assert_protocol_runs_only_its_pair(
            &open,
            &detectors,
            &[&funding_code_hash],
            "fiber",
        );

        let commitment_code_hash = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_MAINNET);
        let mut commitment_args = vec![0xCC; 20];
        commitment_args.extend_from_slice(&100u64.to_le_bytes());
        commitment_args.extend_from_slice(&1u64.to_be_bytes());
        commitment_args.extend_from_slice(&[0xDD; 20]);
        commitment_args.push(0x01);
        let input = make_input_with_lock(
            0xF1,
            commitment_code_hash.clone(),
            commitment_args,
            100_00000000,
            None,
            None,
        );
        let outputs = [make_output_with_lock(
            0xAA,
            vec![0x11; 32],
            vec![0x22; 20],
            100_00000000,
            None,
            None,
        )];
        let settle = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x43; 32],
            block_hash: &[0xC3; 32],
            tx_index: 1,
            block_number: 5003,
            timestamp: 1_700_200_030,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };
        crate::db::writer::activities::assert_protocol_runs_only_its_pair(
            &settle,
            &detectors,
            &[&commitment_code_hash],
            "fiber",
        );
    }

    #[test]
    fn test_settlement() {
        let network = crate::parser::registry::Network::Mainnet;
        // Commitment-lock input consumed -> settlement
        let commitment_code_hash = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_MAINNET);
        let standard_lock = vec![0x11; 32];

        let commitment_owner: u8 = 0xF1;
        let participant: u8 = 0xAA;

        let mut commitment_args = vec![0xCC; 20]; // pubkey_hash
        commitment_args.extend_from_slice(&100u64.to_le_bytes());
        commitment_args.extend_from_slice(&1u64.to_be_bytes());
        commitment_args.extend_from_slice(&[0xDD; 20]);
        commitment_args.push(0x01);

        // commitment-lock input consumed
        let input = make_input_with_lock(
            commitment_owner,
            commitment_code_hash,
            commitment_args.clone(),
            100_00000000,
            None,
            None,
        );

        // output goes to participant
        let outputs = vec![make_output_with_lock(
            participant,
            standard_lock,
            vec![0x22; 20],
            100_00000000,
            None,
            None,
        )];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x43; 32],
            block_hash: &[0xC3; 32],
            tx_index: 1,
            block_number: 5003,
            timestamp: 1_700_200_030,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> =
            vec![Box::new(FiberDetector::new(Network::Mainnet))];
        let actions_list = build_tx_actions_for_block(network, &[tx], &detectors).unwrap();

        assert_eq!(actions_list.len(), 1);
        let actions = &actions_list[0];

        let settle_action = actions
            .protocol_actions
            .iter()
            .find(|a| a.protocol == "fiber" && a.action == "settlement")
            .expect("should have fiber settlement action");
        let meta = settle_action.metadata_value().unwrap();
        assert_eq!(meta["event"], "settlement");
        assert_eq!(meta["capacity"], "10000000000");
        assert_eq!(
            meta["commitmentLockArgs"],
            format!("0x{}", hex::encode(&commitment_args))
        );

        // Commitment lock owner should still be a participant
        assert!(actions
            .participants
            .iter()
            .any(|p| p.id == ckbadger_store::types::ParticipantId::Lock([commitment_owner; 32])));
    }

    /// Splice shape: one tx CONSUMES a funding-lock cell and CREATES a new one
    /// — a real Fiber operation, not malformed data.
    ///
    /// Plan D1 (replaces `test_splice_classifies_as_close_and_new_funding_spend_fails_fast`,
    /// whose new funding cell was never tracked, so its later spend halted both
    /// sync paths): the splice closes the old channel and opens the new one, and
    /// the new funding cell's spend closes the new channel.
    #[test]
    fn test_splice_closes_the_old_channel_and_opens_the_new_one() {
        let network = crate::parser::registry::Network::Mainnet;
        use crate::db::writer::fiber::apply_fiber_tx_view;
        use ckbadger_store::batch::StoreBatch;
        use ckbadger_store::types::FiberChannelState;
        use ckbadger_store::CkbadgerStore;

        let funding_code_hash = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        let standard_lock = vec![0x11; 32];
        let old_funding_owner: u8 = 0xF0;
        let new_funding_owner: u8 = 0xF2;
        let participant: u8 = 0xAA;
        let funding_args = vec![0xBB; 20];

        // The old channel's open: its funding cell is [old_funding_owner; 32]:0.
        let open_inputs = vec![make_input_with_lock(
            participant,
            standard_lock.clone(),
            vec![0x22; 20],
            300_00000000,
            None,
            None,
        )];
        let open_outputs = vec![make_output_with_lock(
            old_funding_owner,
            funding_code_hash.clone(),
            funding_args.clone(),
            145_00000000,
            None,
            None,
        )];
        let open = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[old_funding_owner; 32],
            block_hash: &[0xC6; 32],
            tx_index: 1,
            block_number: 5006,
            timestamp: 1_700_200_060,
            is_cellbase: false,
            dotbit_action: None,
            inputs: open_inputs.iter().map(|i| i.view()).collect(),
            outputs: open_outputs.iter().map(|o| o.view()).collect(),
        };

        // Funding-lock input (old channel) + funding-lock output (new channel),
        // plus the participant topping the channel up — a splice.
        let inputs = vec![
            make_input_with_lock(
                old_funding_owner,
                funding_code_hash.clone(),
                funding_args.clone(),
                145_00000000,
                None,
                None,
            ),
            make_input_with_lock(
                participant,
                standard_lock.clone(),
                vec![0x22; 20],
                100_00000000,
                None,
                None,
            ),
        ];
        let outputs = vec![
            make_output_with_lock(
                new_funding_owner,
                funding_code_hash.clone(),
                funding_args.clone(),
                200_00000000,
                None,
                None,
            ),
            make_output_with_lock(
                participant,
                standard_lock.clone(),
                vec![0x22; 20],
                45_00000000,
                None,
                None,
            ),
        ];

        let splice_tx_hash = [0x47; 32];
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &splice_tx_hash,
            block_hash: &[0xC7; 32],
            tx_index: 1,
            block_number: 5007,
            timestamp: 1_700_200_070,
            is_cellbase: false,
            dotbit_action: None,
            inputs: inputs.iter().map(|i| i.view()).collect(),
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> =
            vec![Box::new(FiberDetector::new(Network::Mainnet))];
        let actions_list =
            build_tx_actions_for_block(network, std::slice::from_ref(&tx), &detectors).unwrap();
        assert_eq!(actions_list.len(), 1);
        let actions = &actions_list[0];

        // One action per Fiber cell: a channel_close on the OLD out point and
        // a channel_open on the NEW one (old: the channel_close only).
        let fiber_actions: Vec<_> = actions
            .protocol_actions
            .iter()
            .filter(|a| a.protocol == "fiber")
            .collect();
        assert_eq!(fiber_actions.len(), 2);
        assert_eq!(fiber_actions[0].action, "channel_close");
        assert_eq!(
            fiber_actions[0].metadata_value().unwrap()["channelOutpoint"],
            encode_channel_outpoint(&[old_funding_owner; 32], 0).unwrap()
        );
        assert_eq!(fiber_actions[1].action, "channel_open");
        assert_eq!(
            fiber_actions[1].metadata_value().unwrap()["channelOutpoint"],
            encode_channel_outpoint(&splice_tx_hash, 0).unwrap()
        );

        // The new funding cell is spent later: [0x47; 32]:0.
        let spend_inputs = vec![make_input_with_lock(
            0x47,
            funding_code_hash,
            funding_args,
            200_00000000,
            None,
            None,
        )];
        let spend_outputs = vec![make_output_with_lock(
            participant,
            standard_lock,
            vec![0x22; 20],
            199_00000000,
            None,
            None,
        )];
        let spend = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x48; 32],
            block_hash: &[0xC8; 32],
            tx_index: 1,
            block_number: 5008,
            timestamp: 1_700_200_080,
            is_cellbase: false,
            dotbit_action: None,
            inputs: spend_inputs.iter().map(|i| i.view()).collect(),
            outputs: spend_outputs.iter().map(|o| o.view()).collect(),
        };

        let dir = tempfile::TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        for view in [&open, &tx, &spend] {
            let mut batch = StoreBatch::new(&store);
            apply_fiber_tx_view(&mut batch, Network::Mainnet, view).unwrap();
            batch.commit().unwrap();
        }

        let old = store
            .get_fiber_channel(&keys::encode_fiber_channel_id(&[old_funding_owner; 32], 0))
            .unwrap()
            .unwrap();
        assert_eq!(old.state, FiberChannelState::CooperativelyClosed);
        assert_eq!(old.close_tx_hash, Some(splice_tx_hash.to_vec()));
        let new = store
            .get_fiber_channel(&keys::encode_fiber_channel_id(&splice_tx_hash, 0))
            .unwrap()
            .unwrap();
        assert_eq!(new.open_block, 5007);
        assert_eq!(new.capacity, 200_00000000);
        assert_eq!(new.participants, vec![vec![participant; 32]]);
        assert_eq!(new.state, FiberChannelState::CooperativelyClosed);
        assert_eq!(new.close_tx_hash, Some(vec![0x48; 32]));
        assert_eq!(new.close_block, Some(5008));
    }

    #[test]
    fn test_no_fiber_action_for_standard_locks_only() {
        let network = crate::parser::registry::Network::Mainnet;
        // No fiber locks in tx -> no fiber protocol actions
        let standard_lock = vec![0x11; 32];
        let alice: u8 = 0xAA;
        let bob: u8 = 0xBB;

        let input = make_input_with_lock(
            alice,
            standard_lock.clone(),
            vec![0x22; 20],
            200_00000000,
            None,
            None,
        );

        let outputs = vec![make_output_with_lock(
            bob,
            standard_lock,
            vec![0x33; 20],
            200_00000000,
            None,
            None,
        )];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x44; 32],
            block_hash: &[0xC4; 32],
            tx_index: 1,
            block_number: 5004,
            timestamp: 1_700_200_040,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> =
            vec![Box::new(FiberDetector::new(Network::Mainnet))];
        let actions_list = build_tx_actions_for_block(network, &[tx], &detectors).unwrap();

        assert_eq!(actions_list.len(), 1);
        assert!(
            actions_list[0].protocol_actions.is_empty(),
            "no fiber actions expected for standard-only tx"
        );
    }

    #[test]
    fn test_channel_open_outpoint_encoding() {
        let network = crate::parser::registry::Network::Mainnet;
        // Verify the outpoint is tx_hash + LE u32 output_index
        let funding_code_hash = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        let standard_lock = vec![0x11; 32];

        let funding_owner: u8 = 0xF0;
        let participant: u8 = 0xAA;
        let funding_args = vec![0xBB; 20];

        let input = make_input_with_lock(
            participant,
            standard_lock.clone(),
            vec![0x22; 20],
            200_00000000,
            None,
            None,
        );

        // Put funding output at index 1 (after a change output)
        let outputs = vec![
            make_output_with_lock(
                participant,
                standard_lock,
                vec![0x22; 20],
                55_00000000,
                None,
                None,
            ),
            make_output_with_lock(
                funding_owner,
                funding_code_hash,
                funding_args,
                145_00000000,
                None,
                None,
            ),
        ];

        let tx_hash = [0x50; 32];
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &tx_hash,
            block_hash: &[0xD0; 32],
            tx_index: 1,
            block_number: 6000,
            timestamp: 1_700_300_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> =
            vec![Box::new(FiberDetector::new(Network::Mainnet))];
        let actions_list = build_tx_actions_for_block(network, &[tx], &detectors).unwrap();

        let actions = &actions_list[0];
        let open_action = actions
            .protocol_actions
            .iter()
            .find(|a| a.protocol == "fiber" && a.action == "channel_open")
            .expect("should have fiber channel_open action");
        let meta = open_action.metadata_value().unwrap();
        // output_index = 1 as LE u32 -> [0x01, 0x00, 0x00, 0x00]
        let expected_outpoint = {
            let mut buf = Vec::with_capacity(36);
            buf.extend_from_slice(&tx_hash);
            buf.extend_from_slice(&1u32.to_le_bytes());
            format!("0x{}", hex::encode(&buf))
        };
        assert_eq!(meta["channelOutpoint"], expected_outpoint);
    }

    /// Funding input + funding output (a splice) and funding input +
    /// commitment output, through the shape description. Plan D1 (the splice
    /// row): the splice is a `channel_close` AND a `channel_open` (old: the
    /// one-event classifier gave `ChannelClose` only); the force close is
    /// unchanged.
    #[test]
    fn test_classify_event_priority() {
        let funding = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        let commitment = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_MAINNET);
        let names = |actions: Vec<(String, serde_json::Value)>| {
            actions.into_iter().map(|(a, _)| a).collect::<Vec<_>>()
        };

        // funding input consumed + funding output, no commitment output
        let splice = detect_fiber(
            [0x67; 32],
            &[make_input_with_lock(
                0xF0,
                funding.clone(),
                vec![0xBB; 20],
                500_00000000,
                None,
                None,
            )],
            &[make_output_with_lock(
                0xF1,
                funding.clone(),
                vec![0xBB; 20],
                499_00000000,
                None,
                None,
            )],
        );
        assert_eq!(names(splice), vec!["channel_close", "channel_open"]);

        let force = detect_fiber(
            [0x68; 32],
            &[make_input_with_lock(
                0xF0,
                funding,
                vec![0xBB; 20],
                500_00000000,
                None,
                None,
            )],
            &[make_output_with_lock(
                0xC1,
                commitment,
                commitment57(1),
                499_00000000,
                None,
                None,
            )],
        );
        assert_eq!(names(force), vec!["force_close"]);
    }

    #[test]
    fn test_commitment_revocation() {
        let network = crate::parser::registry::Network::Mainnet;
        // Commitment-lock input consumed + commitment-lock output -> commitment_revocation
        let commitment_code_hash = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_MAINNET);
        let standard_lock = vec![0x11; 32];

        let commitment_owner_in: u8 = 0xF1;
        let commitment_owner_out: u8 = 0xF2;
        let participant: u8 = 0xAA;

        let mut old_commitment_args = vec![0xCC; 20];
        old_commitment_args.extend_from_slice(&100u64.to_le_bytes());
        old_commitment_args.extend_from_slice(&1u64.to_be_bytes());
        old_commitment_args.extend_from_slice(&[0xDD; 20]);
        old_commitment_args.push(0x01);

        let mut new_commitment_args = vec![0xCC; 20];
        new_commitment_args.extend_from_slice(&100u64.to_le_bytes());
        new_commitment_args.extend_from_slice(&1u64.to_be_bytes());
        new_commitment_args.extend_from_slice(&[0xEE; 20]); // different settlement_hash
        new_commitment_args.push(0x01);

        // commitment-lock input consumed (old commitment)
        let input_commitment = make_input_with_lock(
            commitment_owner_in,
            commitment_code_hash.clone(),
            old_commitment_args.clone(),
            100_00000000,
            None,
            None,
        );
        // fee input from participant
        let input_fee = make_input_with_lock(
            participant,
            standard_lock.clone(),
            vec![0x22; 20],
            10_00000000,
            None,
            None,
        );

        // commitment-lock output created (new commitment) + change
        let outputs = vec![
            make_output_with_lock(
                commitment_owner_out,
                commitment_code_hash,
                new_commitment_args.clone(),
                100_00000000,
                None,
                None,
            ),
            make_output_with_lock(
                participant,
                standard_lock,
                vec![0x22; 20],
                9_00000000,
                None,
                None,
            ),
        ];

        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &[0x45; 32],
            block_hash: &[0xC5; 32],
            tx_index: 1,
            block_number: 5005,
            timestamp: 1_700_200_050,
            is_cellbase: false,
            dotbit_action: None,
            inputs: vec![input_commitment.view(), input_fee.view()],
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> =
            vec![Box::new(FiberDetector::new(Network::Mainnet))];
        let actions_list = build_tx_actions_for_block(network, &[tx], &detectors).unwrap();

        assert_eq!(actions_list.len(), 1);
        let actions = &actions_list[0];

        let revoke_action = actions
            .protocol_actions
            .iter()
            .find(|a| a.protocol == "fiber" && a.action == "commitment_revocation")
            .expect("should have fiber commitment_revocation action");
        let meta = revoke_action.metadata_value().unwrap();
        assert_eq!(meta["event"], "commitment_revocation");
        assert_eq!(
            meta["oldCommitmentLockArgs"],
            format!("0x{}", hex::encode(&old_commitment_args))
        );
        assert_eq!(
            meta["newCommitmentLockArgs"],
            format!("0x{}", hex::encode(&new_commitment_args))
        );
    }

    // ═══════════════════════════════════════════════════════════════════
    // Real captured chain vectors (fetched from local mainnet/testnet CKB
    // nodes on 2026-08-03; hermetic constants, no network in tests).
    // All lock/type scripts in these vectors use hash_type "type" (= 1).
    // ═══════════════════════════════════════════════════════════════════

    const SECP_CODE_HASH: &str =
        "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";

    /// Build an input fixture from a real captured cell, computing the lock
    /// script hash the same way the cell parser does.
    #[allow(clippy::too_many_arguments)]
    fn real_input(
        prev_tx_hash: &str,
        prev_index: u32,
        capacity: i64,
        lock_code_hash: &str,
        lock_args: &str,
        type_script: Option<(&str, &str)>,
        data: &str,
    ) -> OwnedInput {
        let lock_code_hash = parse_hex_to_bytes(lock_code_hash);
        let lock_args = parse_hex_to_bytes(lock_args);
        let lock_script_hash = crate::parser::script::ScriptParser::compute_script_hash_raw(
            &lock_code_hash,
            1,
            &lock_args,
        );
        let (type_code_hash, type_args) = match type_script {
            Some((code_hash, args)) => (
                Some(parse_hex_to_bytes(code_hash)),
                Some(parse_hex_to_bytes(args)),
            ),
            None => (None, None),
        };
        OwnedInput {
            previous_tx_hash: parse_hex_to_bytes(prev_tx_hash),
            previous_output_index: prev_index,
            lock_script_hash,
            lock_code_hash,
            lock_args,
            capacity,
            type_code_hash,
            type_args,
            data: parse_hex_to_bytes(data),
        }
    }

    /// Build an output fixture from a real captured cell, computing lock and
    /// type script hashes the same way the cell parser does.
    fn real_output(
        capacity: i64,
        lock_code_hash: &str,
        lock_args: &str,
        type_script: Option<(&str, &str)>,
        data: &str,
    ) -> OwnedOutput {
        let lock_code_hash = parse_hex_to_bytes(lock_code_hash);
        let lock_args = parse_hex_to_bytes(lock_args);
        let lock_script_hash = crate::parser::script::ScriptParser::compute_script_hash_raw(
            &lock_code_hash,
            1,
            &lock_args,
        );
        let (type_code_hash, type_args, type_script_hash) = match type_script {
            Some((code_hash, args)) => {
                let code_hash = parse_hex_to_bytes(code_hash);
                let args = parse_hex_to_bytes(args);
                let hash = crate::parser::script::ScriptParser::compute_script_hash_raw(
                    &code_hash, 1, &args,
                );
                (Some(code_hash), Some(args), Some(hash))
            }
            None => (None, None, None),
        };
        OwnedOutput {
            lock_script_hash,
            lock_code_hash,
            lock_args,
            type_code_hash,
            type_args,
            type_script_hash,
            capacity,
            data: parse_hex_to_bytes(data),
        }
    }

    fn fiber_detect_mainnet(tx: TxView<'_>) -> ckbadger_store::types::TxActions {
        let network = crate::parser::registry::Network::Mainnet;
        let detectors: Vec<Box<dyn ProtocolDetector>> =
            vec![Box::new(FiberDetector::new(Network::Mainnet))];
        let mut list = build_tx_actions_for_block(network, &[tx], &detectors).unwrap();
        assert_eq!(list.len(), 1);
        list.remove(0)
    }

    fn find_fiber_action<'a>(
        actions: &'a ckbadger_store::types::TxActions,
        action: &str,
    ) -> &'a ProtocolAction {
        actions
            .protocol_actions
            .iter()
            .find(|a| a.protocol == "fiber" && a.action == action)
            .unwrap_or_else(|| {
                panic!(
                    "expected fiber {action} action, got {:?}",
                    actions.protocol_actions
                )
            })
    }

    /// Bug 1 red test (audit B2): USDI-funded channel open, testnet tx
    /// 0x4d49307f8d0572947e53bfbf35b06ce9c56a4affa43eef1a3ded311b67e28e4c
    /// (block 20565583, tx_index 1). The funding output carries the USDI type
    /// script and a 16-byte LE amount; the emitted channel_open metadata must
    /// carry the funding output's type script hash and amount — and must NOT
    /// pick up the USDI change output (index 1) that also carries the type.
    #[test]
    fn test_channel_open_udt_funded_real_vector_carries_udt_metadata() {
        let network = crate::parser::registry::Network::Mainnet;
        const OPEN_TX_HASH: &str =
            "0x4d49307f8d0572947e53bfbf35b06ce9c56a4affa43eef1a3ded311b67e28e4c";
        const USDI_CODE_HASH: &str =
            "0xcc9dc33ef234e14bc788c43a4848556a5fb16401a04662fc55db9bb201987037";
        const USDI_ARGS: &str =
            "0x71fd1985b2971a9903e4d8ed0d59e6710166985217ca0681437883837b86162f";
        // blake2b-256(molecule(Script{USDI_CODE_HASH, type, USDI_ARGS})), ckb personalization.
        const USDI_TYPE_SCRIPT_HASH: &str =
            "0x07ac97b5ff3df4b49f59a59f4d80d33d22c1263a57467c512c93b9c29b7a0de3";

        // Cross-check the pinned hash against the standard computation.
        assert_eq!(
            crate::parser::script::ScriptParser::compute_script_hash_raw(
                &parse_hex_to_bytes(USDI_CODE_HASH),
                1,
                &parse_hex_to_bytes(USDI_ARGS),
            ),
            parse_hex_to_bytes(USDI_TYPE_SCRIPT_HASH)
        );

        let usdi = Some((USDI_CODE_HASH, USDI_ARGS));
        let inputs = vec![
            real_input(
                "0x7f76488c606aadf8f9cae974336c9c81a97829618b7fccb14d4097bf4ca4a3c5",
                1,
                14_200_000_000,
                SECP_CODE_HASH,
                "0xd2c9b058568578c884e108e3a82ee111af6a9f4b",
                usdi,
                "0xcec99a3b000000000000000000000000",
            ),
            real_input(
                "0x7f76488c606aadf8f9cae974336c9c81a97829618b7fccb14d4097bf4ca4a3c5",
                2,
                9_981_999_999_031,
                SECP_CODE_HASH,
                "0xd2c9b058568578c884e108e3a82ee111af6a9f4b",
                None,
                "0x",
            ),
            real_input(
                "0x45533ceb6acc9f9845b3c749a5882ea72e934460e9f1c459cd80c76573fac338",
                0,
                14_200_000_000,
                SECP_CODE_HASH,
                "0x2c71fb9e1c558782f6ca013fd7e8612d98990177",
                usdi,
                "0x00ca9a3b000000000000000000000000",
            ),
            real_input(
                "0x6ac8f0ad3c2408d63e2bbe756bd058c21f725f4970a6350a3d191ffb1215b6e1",
                0,
                10_000_000_000_000,
                SECP_CODE_HASH,
                "0x2c71fb9e1c558782f6ca013fd7e8612d98990177",
                None,
                "0x",
            ),
        ];
        let outputs = vec![
            // Funding output: USDI-typed, amount 1_000_000_050 (LE u128).
            real_output(
                36_000_000_000,
                FUNDING_LOCK_CODE_HASH_TESTNET,
                "0x00510ea5249c2b102ab35607ee04418ae47cb83b",
                usdi,
                "0x32ca9a3b000000000000000000000000",
            ),
            // USDI change output — must NOT be mistaken for the funding UDT.
            real_output(
                14_200_000_000,
                SECP_CODE_HASH,
                "0xd2c9b058568578c884e108e3a82ee111af6a9f4b",
                usdi,
                "0x9cc99a3b000000000000000000000000",
            ),
            real_output(
                9_963_999_998_062,
                SECP_CODE_HASH,
                "0xd2c9b058568578c884e108e3a82ee111af6a9f4b",
                None,
                "0x",
            ),
            real_output(
                9_996_199_999_787,
                SECP_CODE_HASH,
                "0x2c71fb9e1c558782f6ca013fd7e8612d98990177",
                None,
                "0x",
            ),
        ];

        let tx_hash = parse_hex_to_bytes(OPEN_TX_HASH);
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &tx_hash,
            block_hash: &[0xF1; 32],
            tx_index: 1,
            block_number: 20565583,
            timestamp: 1_774_580_273_479,
            is_cellbase: false,
            dotbit_action: None,
            inputs: inputs.iter().map(|i| i.view()).collect(),
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> =
            vec![Box::new(FiberDetector::new(Network::Testnet))];
        let mut list = build_tx_actions_for_block(network, &[tx], &detectors).unwrap();
        let actions = list.remove(0);
        let open = find_fiber_action(&actions, "channel_open");
        let meta = open.metadata_value().unwrap();

        assert_eq!(meta["capacity"], "36000000000");
        assert_eq!(meta["udtTypeHash"], USDI_TYPE_SCRIPT_HASH);
        assert_eq!(meta["udtAmount"], "1000000050");
        assert_eq!(
            meta["fundingLockArgs"],
            "0x00510ea5249c2b102ab35607ee04418ae47cb83b"
        );

        // Channel participants: the non-fiber owners, sorted — the funding
        // lock's own script hash must be excluded (bulk reducer semantics).
        let expected_participants = serde_json::json!([
            "0x82d8b56da3115bcf8e7f4ebb05415e271967d14a2326d285d32bff3290f5b34f",
            "0xe121dad700de2ac100e79d7bdbc505e4b63760aed7718c4170f0a46a2afb13cb",
        ]);
        assert_eq!(meta["participants"], expected_participants);
    }

    /// Bug 1 contrast + regression: CKB-only channel open (mainnet tx
    /// 0x4867bd9201a29591c2359cedd6cee74bee7448eb3b23b942aabf3b19b7ea7c32,
    /// block 18906109, tx_index 1) keeps emitting channel_open and carries no
    /// UDT metadata. Participants must equal the two secp owners recorded by
    /// the bulk reducer for this very channel (DB evidence, channel
    /// 0x0248a680…).
    #[test]
    fn test_channel_open_ckb_only_real_vector_has_no_udt_metadata() {
        let inputs = vec![
            real_input(
                "0x1823261b6b521ec5a06131cf73f29d70ce4b0c1b93d8c63a259079b12f15b9a6",
                1,
                29_899_849_299,
                SECP_CODE_HASH,
                "0x7f0a30a2da9ee266d6f901daa52605d855c04449",
                None,
                "0x",
            ),
            real_input(
                "0xbeef1f91e3242cf5e7d0f129496759f93d2467ff9ead8a621d5994162da70f96",
                0,
                49_999_999_456,
                SECP_CODE_HASH,
                "0x7f0a30a2da9ee266d6f901daa52605d855c04449",
                None,
                "0x",
            ),
            real_input(
                "0xdb6391f04b3cf1aabfc9012b9224cac7ec403c35988658118f96df2fc58403d3",
                12,
                10_000_000_000,
                SECP_CODE_HASH,
                "0xb2811a989616fdd2c5a676a798c6f9aa64eb6338",
                None,
                "0x",
            ),
            real_input(
                "0xdb6391f04b3cf1aabfc9012b9224cac7ec403c35988658118f96df2fc58403d3",
                13,
                10_000_000_000,
                SECP_CODE_HASH,
                "0xb2811a989616fdd2c5a676a798c6f9aa64eb6338",
                None,
                "0x",
            ),
            real_input(
                "0xdb6391f04b3cf1aabfc9012b9224cac7ec403c35988658118f96df2fc58403d3",
                11,
                10_000_000_000,
                SECP_CODE_HASH,
                "0xb2811a989616fdd2c5a676a798c6f9aa64eb6338",
                None,
                "0x",
            ),
            real_input(
                "0xdb6391f04b3cf1aabfc9012b9224cac7ec403c35988658118f96df2fc58403d3",
                14,
                10_000_000_000,
                SECP_CODE_HASH,
                "0xb2811a989616fdd2c5a676a798c6f9aa64eb6338",
                None,
                "0x",
            ),
        ];
        let outputs = vec![
            real_output(
                75_000_000_000,
                FUNDING_LOCK_CODE_HASH_MAINNET,
                "0x8547e600b96d479693916e4c6e056fe264f2a991",
                None,
                "0x",
            ),
            real_output(
                29_899_848_134,
                SECP_CODE_HASH,
                "0x7f0a30a2da9ee266d6f901daa52605d855c04449",
                None,
                "0x",
            ),
            real_output(
                14_999_999_493,
                SECP_CODE_HASH,
                "0xb2811a989616fdd2c5a676a798c6f9aa64eb6338",
                None,
                "0x",
            ),
        ];

        let tx_hash = parse_hex_to_bytes(
            "0x4867bd9201a29591c2359cedd6cee74bee7448eb3b23b942aabf3b19b7ea7c32",
        );
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &tx_hash,
            block_hash: &[0xF2; 32],
            tx_index: 1,
            block_number: 18906109,
            timestamp: 1_774_231_914_818,
            is_cellbase: false,
            dotbit_action: None,
            inputs: inputs.iter().map(|i| i.view()).collect(),
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions = fiber_detect_mainnet(tx);
        let open = find_fiber_action(&actions, "channel_open");
        let meta = open.metadata_value().unwrap();

        assert_eq!(meta["capacity"], "75000000000");
        assert_eq!(
            meta["fundingLockArgs"],
            "0x8547e600b96d479693916e4c6e056fe264f2a991"
        );
        assert!(
            meta.get("udtTypeHash").is_none(),
            "CKB-only channel must not carry udtTypeHash"
        );
        assert!(
            meta.get("udtAmount").is_none(),
            "CKB-only channel must not carry udtAmount"
        );
        // DB evidence cross-check: bulk reducer recorded exactly these two
        // participants for channel 0x0248a680… (sorted lock script hashes).
        let expected_participants = serde_json::json!([
            "0x8ac9f88b828e21113b4966a3b4608a53bdf8e3ec6ddf9a397379925a899af68b",
            "0x9a040b1fa0257fb0abe427dcec79441e4dc277a6eed602a290b75acaa2d059e2",
        ]);
        assert_eq!(meta["participants"], expected_participants);
    }

    /// Review 45fd N1 (plan D9; was `test_channel_open_udt_funding_output_with_short_data_fails`,
    /// which required the whole build to fail): a funding output that carries
    /// a type script whose data cannot hold the 16-byte LE UDT amount is not a
    /// channel funding cell. No channel event; its lock is an ordinary owner.
    #[test]
    fn test_channel_open_udt_funding_output_with_short_data_is_an_ordinary_cell() {
        let network = crate::parser::registry::Network::Mainnet;
        let inputs = vec![real_input(
            "0x7f76488c606aadf8f9cae974336c9c81a97829618b7fccb14d4097bf4ca4a3c5",
            2,
            9_981_999_999_031,
            SECP_CODE_HASH,
            "0xd2c9b058568578c884e108e3a82ee111af6a9f4b",
            None,
            "0x",
        )];
        let outputs = vec![real_output(
            36_000_000_000,
            FUNDING_LOCK_CODE_HASH_TESTNET,
            "0x00510ea5249c2b102ab35607ee04418ae47cb83b",
            Some((
                "0xcc9dc33ef234e14bc788c43a4848556a5fb16401a04662fc55db9bb201987037",
                "0x71fd1985b2971a9903e4d8ed0d59e6710166985217ca0681437883837b86162f",
            )),
            "0x0102", // 2 bytes: cannot hold a u128 LE amount
        )];

        let tx_hash = [0x77; 32];
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &tx_hash,
            block_hash: &[0xF3; 32],
            tx_index: 1,
            block_number: 20565584,
            timestamp: 1_774_580_280_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: inputs.iter().map(|i| i.view()).collect(),
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let detectors: Vec<Box<dyn ProtocolDetector>> =
            vec![Box::new(FiberDetector::new(Network::Testnet))];
        let actions = build_tx_actions_for_block(network, &[tx], &detectors)
            .expect("a typed funding-lock cell with short data must not fail the build");
        assert_eq!(actions.len(), 1);
        assert!(
            !actions[0]
                .protocol_actions
                .iter()
                .any(|a| a.protocol == "fiber"),
            "no channel event for a cell that is not a channel cell: {:?}",
            actions[0].protocol_actions
        );
    }

    /// Bug 2 red test (audit agent D): a real mainnet force close whose only
    /// owners are the fiber locks themselves. Mainnet tx
    /// 0x2bce4f4cdd42a23386325ae204bbebfb94dba267dedbe80569e1553c2fedcc7f
    /// (block 15676315, tx_index 14): funding-lock input
    /// 0x18e21924…:0 → commitment-lock output 0, no other cells.
    /// The tx-level fiber force_close action must be emitted even though every
    /// owner is a fiber lock.
    #[test]
    fn test_force_close_all_fiber_owners_emits_action() {
        const FUNDING_TX_HASH: &str =
            "0x18e21924d3590e865473aa6e16be7a1d45c2b990d5519c03b82d371467783789";
        // 36-byte short-format commitment args captured from the chain:
        // pubkey_hash ac47cad1… + delay_epoch LE 06000000000100a0 + version 0.
        const COMMITMENT_ARGS: &str =
            "0xac47cad13bef8a2b025abb8726b72bc59d6ffdef06000000000100a00000000000000000";

        let inputs = vec![real_input(
            FUNDING_TX_HASH,
            0,
            106_200_000_000,
            FUNDING_LOCK_CODE_HASH_MAINNET,
            "0xac47cad13bef8a2b025abb8726b72bc59d6ffdef",
            None,
            "0x",
        )];
        let outputs = vec![real_output(
            106_199_999_545,
            COMMITMENT_LOCK_CODE_HASH_MAINNET,
            COMMITMENT_ARGS,
            None,
            "0x",
        )];

        let tx_hash = parse_hex_to_bytes(
            "0x2bce4f4cdd42a23386325ae204bbebfb94dba267dedbe80569e1553c2fedcc7f",
        );
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &tx_hash,
            block_hash: &[0xF4; 32],
            tx_index: 14,
            block_number: 15676315,
            timestamp: 1_742_365_295_267,
            is_cellbase: false,
            dotbit_action: None,
            inputs: inputs.iter().map(|i| i.view()).collect(),
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions = fiber_detect_mainnet(tx);
        let force_close = find_fiber_action(&actions, "force_close");
        let meta = force_close.metadata_value().unwrap();

        assert_eq!(
            meta["channelOutpoint"],
            encode_channel_outpoint(&parse_hex_to_bytes(FUNDING_TX_HASH), 0).unwrap()
        );
        assert_eq!(meta["capacity"], "106200000000");
        assert_eq!(meta["commitmentLockArgs"], COMMITMENT_ARGS);
        assert_eq!(meta["commitmentOutputIndex"], 0);
        assert_eq!(
            meta["fundingLockArgs"],
            "0xac47cad13bef8a2b025abb8726b72bc59d6ffdef"
        );
        // Both fiber-lock owners stay participants of the activity row.
        assert_eq!(actions.participants.len(), 2);
        assert!(actions
            .participants
            .iter()
            .all(|p| p.tags & TAG_PROTOCOL != 0));
        // Emitting per-owner must still yield ONE tx-level action: the metadata
        // is owner-independent, so dedup collapses the two identical copies.
        assert_eq!(
            actions
                .protocol_actions
                .iter()
                .filter(|a| a.protocol == "fiber")
                .count(),
            1,
            "per-owner emission must dedup to a single tx-level fiber action"
        );
        // A force close names no channel participants of its own — the channel
        // row keeps the participants recorded at open time.
        assert!(meta.get("participants").is_none());
    }

    /// Bug 2 breadth: a commitment revocation whose owners are all commitment
    /// locks (commitment input + commitment output, nothing else) must also
    /// emit its tx-level event. Uses the real mainnet commitment lock with
    /// synthetic-but-well-formed args (no revocation has occurred on mainnet).
    #[test]
    fn test_commitment_revocation_all_fiber_owners_emits_action() {
        let mut old_args = vec![0xCC; 20];
        old_args.extend_from_slice(&100u64.to_le_bytes());
        old_args.extend_from_slice(&1u64.to_be_bytes());
        let mut new_args = vec![0xCC; 20];
        new_args.extend_from_slice(&100u64.to_le_bytes());
        new_args.extend_from_slice(&2u64.to_be_bytes());

        let inputs = vec![real_input(
            "0x2bce4f4cdd42a23386325ae204bbebfb94dba267dedbe80569e1553c2fedcc7f",
            0,
            106_199_999_545,
            COMMITMENT_LOCK_CODE_HASH_MAINNET,
            &format!("0x{}", hex::encode(&old_args)),
            None,
            "0x",
        )];
        let outputs = vec![real_output(
            106_199_999_000,
            COMMITMENT_LOCK_CODE_HASH_MAINNET,
            &format!("0x{}", hex::encode(&new_args)),
            None,
            "0x",
        )];

        let tx_hash = [0x66; 32];
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &tx_hash,
            block_hash: &[0xF5; 32],
            tx_index: 1,
            block_number: 15676999,
            timestamp: 1_742_366_000_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: inputs.iter().map(|i| i.view()).collect(),
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions = fiber_detect_mainnet(tx);
        let revocation = find_fiber_action(&actions, "commitment_revocation");
        let meta = revocation.metadata_value().unwrap();
        assert_eq!(
            meta["oldCommitmentLockArgs"],
            format!("0x{}", hex::encode(&old_args))
        );
        assert_eq!(
            meta["newCommitmentLockArgs"],
            format!("0x{}", hex::encode(&new_args))
        );
        assert_eq!(meta["newCommitmentOutputIndex"], 0);
    }

    /// Regression (must stay working): cooperative close with a non-fiber
    /// owner. Mainnet tx 0xd1c4d645… (block 18906128, tx_index 2) spends
    /// funding cell 0x4867bd92…:0 into two secp outputs.
    #[test]
    fn test_channel_close_real_vector_still_emits() {
        const FUNDING_TX_HASH: &str =
            "0x4867bd9201a29591c2359cedd6cee74bee7448eb3b23b942aabf3b19b7ea7c32";
        let inputs = vec![real_input(
            FUNDING_TX_HASH,
            0,
            75_000_000_000,
            FUNDING_LOCK_CODE_HASH_MAINNET,
            "0x8547e600b96d479693916e4c6e056fe264f2a991",
            None,
            "0x",
        )];
        let outputs = vec![
            real_output(
                49_999_999_456,
                SECP_CODE_HASH,
                "0x7f0a30a2da9ee266d6f901daa52605d855c04449",
                None,
                "0x",
            ),
            real_output(
                25_000_000_006,
                SECP_CODE_HASH,
                "0xb2811a989616fdd2c5a676a798c6f9aa64eb6338",
                None,
                "0x",
            ),
        ];

        let tx_hash = parse_hex_to_bytes(
            "0xd1c4d6458fc57488752fd493c53c6111ec015030b43acc546f491bb780a14b7a",
        );
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &tx_hash,
            block_hash: &[0xF6; 32],
            tx_index: 2,
            block_number: 18906128,
            timestamp: 1_774_232_059_719,
            is_cellbase: false,
            dotbit_action: None,
            inputs: inputs.iter().map(|i| i.view()).collect(),
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions = fiber_detect_mainnet(tx);
        let close = find_fiber_action(&actions, "channel_close");
        let meta = close.metadata_value().unwrap();
        assert_eq!(
            meta["channelOutpoint"],
            encode_channel_outpoint(&parse_hex_to_bytes(FUNDING_TX_HASH), 0).unwrap()
        );
        assert_eq!(meta["capacity"], "75000000000");
    }

    /// Regression (must stay working): settlement with non-fiber owners.
    /// Mainnet tx 0x648c489a… (block 15684947, tx_index 5) sweeps commitment
    /// cell 0x2bce4f4c…:0 plus a secp fee cell into three secp outputs.
    #[test]
    fn test_settlement_real_vector_still_emits() {
        const COMMITMENT_ARGS: &str =
            "0xac47cad13bef8a2b025abb8726b72bc59d6ffdef06000000000100a00000000000000000";
        let inputs = vec![
            real_input(
                "0x2bce4f4cdd42a23386325ae204bbebfb94dba267dedbe80569e1553c2fedcc7f",
                0,
                106_199_999_545,
                COMMITMENT_LOCK_CODE_HASH_MAINNET,
                COMMITMENT_ARGS,
                None,
                "0x",
            ),
            real_input(
                "0x18e21924d3590e865473aa6e16be7a1d45c2b990d5519c03b82d371467783789",
                1,
                39_999_997_543,
                SECP_CODE_HASH,
                "0xa9631ecab784e46aba801e4871c57a092929a6fa",
                None,
                "0x",
            ),
        ];
        let outputs = vec![
            real_output(
                6_199_999_545,
                SECP_CODE_HASH,
                "0x9c636e7c3f711fc3b6784b073eac7777742c3d8f",
                None,
                "0x",
            ),
            real_output(
                99_999_999_545,
                SECP_CODE_HASH,
                "0xa9631ecab784e46aba801e4871c57a092929a6fa",
                None,
                "0x",
            ),
            real_output(
                39_999_996_731,
                SECP_CODE_HASH,
                "0xa9631ecab784e46aba801e4871c57a092929a6fa",
                None,
                "0x",
            ),
        ];

        let tx_hash = parse_hex_to_bytes(
            "0x648c489a392b17e8345644f1612b8f112c6a1d680eff92034988b42946abceac",
        );
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &tx_hash,
            block_hash: &[0xF7; 32],
            tx_index: 5,
            block_number: 15684947,
            timestamp: 1_742_450_994_140,
            is_cellbase: false,
            dotbit_action: None,
            inputs: inputs.iter().map(|i| i.view()).collect(),
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };

        let actions = fiber_detect_mainnet(tx);
        let settlement = find_fiber_action(&actions, "settlement");
        let meta = settlement.metadata_value().unwrap();
        assert_eq!(meta["commitmentLockArgs"], COMMITMENT_ARGS);
        assert_eq!(meta["capacity"], "106199999545");
    }

    /// Through the shape description. Commitment input + commitment output →
    /// revocation; commitment input only → settlement (both unchanged). A
    /// funding input + commitment input + commitment output is a
    /// `force_close` as before, and plan D1 also describes the commitment
    /// input, which the one-event classifier dropped: it is not the first
    /// Fiber input, so it does not own the output (plan rvom R1) — a
    /// `settlement`.
    #[test]
    fn test_classify_commitment_revocation_vs_settlement() {
        let funding = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        let commitment = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_MAINNET);
        let standard = vec![0x11; 32];
        let names = |actions: Vec<(String, serde_json::Value)>| {
            actions.into_iter().map(|(a, _)| a).collect::<Vec<_>>()
        };

        let revocation = detect_fiber(
            [0x69; 32],
            &[make_input_with_lock(
                0xC1,
                commitment.clone(),
                commitment57(1),
                500_00000000,
                None,
                None,
            )],
            &[make_output_with_lock(
                0xC2,
                commitment.clone(),
                commitment57(2),
                499_00000000,
                None,
                None,
            )],
        );
        assert_eq!(names(revocation), vec!["commitment_revocation"]);

        let settlement = detect_fiber(
            [0x6a; 32],
            &[make_input_with_lock(
                0xC1,
                commitment.clone(),
                commitment57(1),
                500_00000000,
                None,
                None,
            )],
            &[make_output_with_lock(
                0xAA,
                standard,
                vec![0x22; 20],
                499_00000000,
                None,
                None,
            )],
        );
        assert_eq!(names(settlement), vec!["settlement"]);

        let force = detect_fiber(
            [0x6b; 32],
            &[
                make_input_with_lock(0xF0, funding, vec![0xBB; 20], 500_00000000, None, None),
                make_input_with_lock(
                    0xC1,
                    commitment.clone(),
                    commitment57(1),
                    500_00000000,
                    None,
                    None,
                ),
            ],
            &[make_output_with_lock(
                0xC2,
                commitment,
                commitment57(2),
                999_00000000,
                None,
                None,
            )],
        );
        assert_eq!(names(force), vec!["force_close", "settlement"]);
    }

    // ── Plan D1 / §2.1: the stateless per-cell description ────────────

    /// 57-byte commitment args with settlement-hash byte `seed`.
    fn commitment57(seed: u8) -> Vec<u8> {
        let mut args = vec![0xCC; 20];
        args.extend_from_slice(&100u64.to_le_bytes());
        args.extend_from_slice(&1u64.to_be_bytes());
        args.extend_from_slice(&[seed; 20]);
        args.push(0x01);
        args
    }

    fn detect_fiber(
        tx_hash: [u8; 32],
        inputs: &[OwnedInput],
        outputs: &[OwnedOutput],
    ) -> Vec<(String, serde_json::Value)> {
        let tx = TxView {
            unread_item_type_scripts: Vec::new(),
            rereads: Vec::new(),
            tx_hash: &tx_hash,
            block_hash: &[0xD1; 32],
            tx_index: 1,
            block_number: 7000,
            timestamp: 1_700_400_000,
            is_cellbase: false,
            dotbit_action: None,
            inputs: inputs.iter().map(|i| i.view()).collect(),
            outputs: outputs.iter().map(|o| o.view()).collect(),
        };
        fiber_detect_mainnet(tx)
            .protocol_actions
            .iter()
            .filter(|a| a.protocol == "fiber")
            .map(|a| (a.action.clone(), a.metadata_value().unwrap()))
            .collect()
    }

    fn out_point_hex(tx_hash: [u8; 32], index: u32) -> String {
        encode_channel_outpoint(&tx_hash, index).unwrap()
    }

    /// Every action names the out points of the Fiber cells it describes, so
    /// the API can resolve its channel through the out-point index; the
    /// fields actions always carried are unchanged.
    #[test]
    fn fiber_actions_carry_the_out_points_of_their_cells() {
        let funding = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        let commitment = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_MAINNET);
        let standard = vec![0x11; 32];

        // Force close: funding [0xF0; 32]:0 → commitment output 0.
        let force = detect_fiber(
            [0x61; 32],
            &[make_input_with_lock(
                0xF0,
                funding.clone(),
                vec![0xBB; 20],
                500_00000000,
                None,
                None,
            )],
            &[make_output_with_lock(
                0xF1,
                commitment.clone(),
                commitment57(1),
                499_00000000,
                None,
                None,
            )],
        );
        assert_eq!(force.len(), 1);
        let (action, meta) = &force[0];
        assert_eq!(action, "force_close");
        assert_eq!(meta["channelOutpoint"], out_point_hex([0xF0; 32], 0));
        assert_eq!(meta["commitmentOutputIndex"], 0);
        assert_eq!(meta["commitmentOutpoint"], out_point_hex([0x61; 32], 0));

        // Rotation: commitment [0xF1; 32]:0 → commitment output 1.
        let rotation = detect_fiber(
            [0x62; 32],
            &[make_input_with_lock(
                0xF1,
                commitment.clone(),
                commitment57(1),
                499_00000000,
                None,
                None,
            )],
            &[
                make_output_with_lock(0xAA, standard.clone(), vec![0x22; 20], 1, None, None),
                make_output_with_lock(
                    0xF2,
                    commitment.clone(),
                    commitment57(2),
                    498_00000000,
                    None,
                    None,
                ),
            ],
        );
        assert_eq!(rotation.len(), 1);
        let (action, meta) = &rotation[0];
        assert_eq!(action, "commitment_revocation");
        assert_eq!(meta["oldCommitmentOutpoint"], out_point_hex([0xF1; 32], 0));
        assert_eq!(meta["newCommitmentOutputIndex"], 1);
        assert_eq!(meta["newCommitmentOutpoint"], out_point_hex([0x62; 32], 1));

        // Settlement: commitment [0xF2; 32]:0 → payouts.
        let settlement = detect_fiber(
            [0x63; 32],
            &[make_input_with_lock(
                0xF2,
                commitment,
                commitment57(2),
                498_00000000,
                None,
                None,
            )],
            &[make_output_with_lock(
                0xAA,
                standard,
                vec![0x22; 20],
                497_00000000,
                None,
                None,
            )],
        );
        assert_eq!(settlement.len(), 1);
        let (action, meta) = &settlement[0];
        assert_eq!(action, "settlement");
        assert_eq!(meta["commitmentOutpoint"], out_point_hex([0xF2; 32], 0));
        assert_eq!(meta["capacity"], "49800000000");
    }

    /// Re-sync round B, round 2 (R1): the detector's rule is kept as it is —
    /// the transaction's first commitment output belongs to its FIRST Fiber
    /// input, tracked or not (the detector reads no state). An untracked
    /// commitment cell spent ahead of a funding cell reads a revocation of
    /// that cell and a close of the funding cell; ahead of another commitment
    /// cell, a revocation of the first and a settlement of the second. The
    /// store's rule (the first TRACKED input) reads the same transactions as
    /// the funding cell's force close and the tracked cell's rotation
    /// (`rollback_property::every_fiber_shape_is_indexed_alike_by_both_sync_paths`).
    #[test]
    fn the_first_fiber_input_owns_the_commitment_output_whether_tracked_or_not() {
        let funding = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        let commitment = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_MAINNET);
        let reading = |actions: Vec<(String, serde_json::Value)>| {
            actions
                .into_iter()
                .map(|(action, meta)| {
                    let cell = match action.as_str() {
                        "commitment_revocation" => meta["oldCommitmentOutpoint"].clone(),
                        "settlement" => meta["commitmentOutpoint"].clone(),
                        _ => meta["channelOutpoint"].clone(),
                    };
                    (action, cell, meta["newCommitmentOutpoint"].clone())
                })
                .collect::<Vec<_>>()
        };
        let none = serde_json::Value::Null;
        let output = || {
            make_output_with_lock(
                0xE9,
                commitment.clone(),
                commitment57(9),
                799_00000000,
                None,
                None,
            )
        };

        // Ahead of a funding cell.
        let ahead_of_funding = detect_fiber(
            [0x71; 32],
            &[
                make_input_with_lock(
                    0xE1,
                    commitment.clone(),
                    commitment57(1),
                    300_00000000,
                    None,
                    None,
                ),
                make_input_with_lock(0xE2, funding, vec![0xBB; 20], 500_00000000, None, None),
            ],
            &[output()],
        );
        assert_eq!(
            reading(ahead_of_funding),
            vec![
                (
                    "commitment_revocation".to_string(),
                    serde_json::json!(out_point_hex([0xE1; 32], 0)),
                    serde_json::json!(out_point_hex([0x71; 32], 0)),
                ),
                (
                    "channel_close".to_string(),
                    serde_json::json!(out_point_hex([0xE2; 32], 0)),
                    none.clone(),
                ),
            ]
        );

        // Ahead of another commitment cell.
        let ahead_of_commitment = detect_fiber(
            [0x72; 32],
            &[
                make_input_with_lock(
                    0xE3,
                    commitment.clone(),
                    commitment57(3),
                    300_00000000,
                    None,
                    None,
                ),
                make_input_with_lock(
                    0xE4,
                    commitment.clone(),
                    commitment57(4),
                    499_00000000,
                    None,
                    None,
                ),
            ],
            &[output()],
        );
        assert_eq!(
            reading(ahead_of_commitment),
            vec![
                (
                    "commitment_revocation".to_string(),
                    serde_json::json!(out_point_hex([0xE3; 32], 0)),
                    serde_json::json!(out_point_hex([0x72; 32], 0)),
                ),
                (
                    "settlement".to_string(),
                    serde_json::json!(out_point_hex([0xE4; 32], 0)),
                    none,
                ),
            ]
        );
    }

    /// Shapes the one-event model dropped get one action per Fiber cell:
    /// every funding output opens, a commitment input beside a funding output
    /// is described, and so is one beside a funding input.
    #[test]
    fn every_fiber_cell_of_a_transaction_is_described() {
        let funding = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        let commitment = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_MAINNET);
        let standard = vec![0x11; 32];
        let names = |actions: &[(String, serde_json::Value)]| {
            actions.iter().map(|(a, _)| a.clone()).collect::<Vec<_>>()
        };

        let two_opens = detect_fiber(
            [0x64; 32],
            &[make_input_with_lock(
                0xAA,
                standard.clone(),
                vec![0x22; 20],
                1000_00000000,
                None,
                None,
            )],
            &[
                make_output_with_lock(
                    0xF0,
                    funding.clone(),
                    vec![0xBB; 20],
                    300_00000000,
                    None,
                    None,
                ),
                make_output_with_lock(
                    0xF1,
                    funding.clone(),
                    vec![0xBC; 20],
                    300_00000000,
                    None,
                    None,
                ),
            ],
        );
        assert_eq!(names(&two_opens), vec!["channel_open", "channel_open"]);
        assert_eq!(
            two_opens[1].1["channelOutpoint"],
            out_point_hex([0x64; 32], 1)
        );

        let settle_and_open = detect_fiber(
            [0x65; 32],
            &[make_input_with_lock(
                0xC1,
                commitment.clone(),
                commitment57(3),
                500_00000000,
                None,
                None,
            )],
            &[make_output_with_lock(
                0xF0,
                funding.clone(),
                vec![0xBB; 20],
                499_00000000,
                None,
                None,
            )],
        );
        assert_eq!(names(&settle_and_open), vec!["settlement", "channel_open"]);

        let force_and_revoke = detect_fiber(
            [0x66; 32],
            &[
                make_input_with_lock(0xF0, funding, vec![0xBB; 20], 500_00000000, None, None),
                make_input_with_lock(
                    0xC1,
                    commitment.clone(),
                    commitment57(3),
                    500_00000000,
                    None,
                    None,
                ),
            ],
            &[make_output_with_lock(
                0xC2,
                commitment,
                commitment57(4),
                999_00000000,
                None,
                None,
            )],
        );
        // Plan rvom R1: only the first Fiber input owns the commitment output.
        assert_eq!(names(&force_and_revoke), vec!["force_close", "settlement"]);
    }

    /// Plan rvom R1: the commitment output belongs to the transaction's FIRST
    /// Fiber input. A later funding input is a `channel_close`, a later
    /// commitment input a `settlement`, and neither names the output.
    #[test]
    fn only_the_first_fiber_input_names_the_commitment_output() {
        let funding = parse_hex_to_bytes(FUNDING_LOCK_CODE_HASH_MAINNET);
        let commitment = parse_hex_to_bytes(COMMITMENT_LOCK_CODE_HASH_MAINNET);

        let two_fundings = detect_fiber(
            [0x6c; 32],
            &[
                make_input_with_lock(
                    0xF0,
                    funding.clone(),
                    vec![0xBB; 20],
                    500_00000000,
                    None,
                    None,
                ),
                make_input_with_lock(0xF1, funding, vec![0xBC; 20], 500_00000000, None, None),
            ],
            &[make_output_with_lock(
                0xC1,
                commitment.clone(),
                commitment57(1),
                999_00000000,
                None,
                None,
            )],
        );
        let names: Vec<_> = two_fundings.iter().map(|(a, _)| a.as_str()).collect();
        assert_eq!(names, vec!["force_close", "channel_close"]);
        assert_eq!(
            two_fundings[1].1["channelOutpoint"],
            out_point_hex([0xF1; 32], 0)
        );
        assert!(two_fundings[1].1.get("commitmentOutpoint").is_none());

        let two_commitments = detect_fiber(
            [0x6d; 32],
            &[
                make_input_with_lock(
                    0xC1,
                    commitment.clone(),
                    commitment57(1),
                    500_00000000,
                    None,
                    None,
                ),
                make_input_with_lock(
                    0xC2,
                    commitment.clone(),
                    commitment57(2),
                    500_00000000,
                    None,
                    None,
                ),
            ],
            &[make_output_with_lock(
                0xC3,
                commitment,
                commitment57(3),
                999_00000000,
                None,
                None,
            )],
        );
        let names: Vec<_> = two_commitments.iter().map(|(a, _)| a.as_str()).collect();
        assert_eq!(names, vec!["commitment_revocation", "settlement"]);
        assert_eq!(
            two_commitments[1].1["commitmentOutpoint"],
            out_point_hex([0xC2; 32], 0)
        );
    }
}
