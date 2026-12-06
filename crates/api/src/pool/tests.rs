//! Mirror state-machine tests.
//!
//! Every transition the design defines is asserted here against a scripted
//! [`FakePoolSource`] and a real (empty) store, because the mirror's whole job
//! is to be right about *when* a transaction appears, changes status and
//! disappears.

use std::sync::Arc;

use ckb_store_reader::{RpcCellInput, RpcCellOutput, RpcOutPoint, RpcScript, RpcTransactionView};
use ckbadger_store::batch::StoreBatch;
use ckbadger_store::types::TxIndexEntry;
use ckbadger_store::CkbadgerStore;

use super::fake::FakePoolSource;
use super::mirror::{PoolMirror, PoolRefresher, PoolRefresherConfig};
use super::resolve::{resolve_pool_tx, ResolvedCell};
use super::snapshot::{Interpretation, PartialReason, PoolStatus};
use super::source::{NodeHeader, NodeTxStatus, PoolEntryMeta, PoolTxLookup, RawTxPool, TxPoolInfo};

/// secp256k1-blake160, a standard lock: the activity builder records no
/// lock_call for it, keeping fixtures focused on positions.
const SECP_LOCK_CODE_HASH: &str =
    "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";
const SUDT_CODE_HASH: &str = "0x5e7a36a77e68eecc013dfa2fe6a23f3b6c344b04005808694ae6dd45eea4cfd5";

// Mainnet `.cell` (Cells) deployment, and the two states of `abuse.cell` in
// transaction 0x53a0519e06fc4aac3eca2606e12fc19849919a226af872f687dfb3209a0470fd
// at block 20,516,391 — a transfer from the operator's secp key to its JoyID.
// Fetched 2026-09-24 from a local mainnet node.
const DOTCELL_ACCOUNT_CODE_HASH: &str =
    "0xd96cee56727a2bb9a21408c154d278df5095fb4b4dcfd50516156424479bfe54";
const DOTCELL_ACCOUNT_LOCK_CODE_HASH: &str =
    "0x9f0f0ba142b58cba2fe047546cfd8481d5b1769437cd3533e6458b21b61871ab";
const DOTCELL_NAMESPACE_ARGS: &str = "0xb4f4302965b7d6421481a520ee7eb5971a5e808c";
/// `abuse.cell` before the transfer: owner and manager `0x57d926a4…c867`.
const DOTCELL_ABUSE_BEFORE: &str = "0x0372ad09e23868d88a8e85519ebeee56f60eda6c5a564e8a369a4c9d8ea29087e20000000000000000000000000000000000000000c6c2916c0057d926a44d83fc13b21ce037b1e31f4223e3c86757d926a44d83fc13b21ce037b1e31f4223e3c8676162757365";
/// And after: owner and manager `0xac55d7da…8182`.
const DOTCELL_ABUSE_AFTER: &str = "0x0372ad09e23868d88a8e85519ebeee56f60eda6c5a564e8a369a4c9d8ea29087e20000000000000000000000000000000000000000c6c2916c00ac55d7dab2e9a4b85775a811bb4063e94cc98182ac55d7dab2e9a4b85775a811bb4063e94cc981826162757365";
const DOTCELL_ABUSE_OWNER_BEFORE: [u8; 20] = [
    0x57, 0xd9, 0x26, 0xa4, 0x4d, 0x83, 0xfc, 0x13, 0xb2, 0x1c, 0xe0, 0x37, 0xb1, 0xe3, 0x1f, 0x42,
    0x23, 0xe3, 0xc8, 0x67,
];
const DOTCELL_ABUSE_OWNER_AFTER: [u8; 20] = [
    0xac, 0x55, 0xd7, 0xda, 0xb2, 0xe9, 0xa4, 0xb8, 0x57, 0x75, 0xa8, 0x11, 0xbb, 0x40, 0x63, 0xe9,
    0x4c, 0xc9, 0x81, 0x82,
];

fn hex32(byte: u8) -> String {
    format!("0x{}", hex::encode([byte; 32]))
}

fn script(code_hash: &str, args_byte: u8) -> RpcScript {
    RpcScript {
        code_hash: code_hash.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode([args_byte; 20])),
    }
}

/// The lock hash the activity builder will key a participant by.
fn lock_hash(code_hash: &str, args_byte: u8) -> [u8; 32] {
    let code_hash_bytes = hex::decode(code_hash.trim_start_matches("0x")).unwrap();
    let hash = crate::utils::address::compute_script_hash(&code_hash_bytes, 1, &[args_byte; 20]);
    <[u8; 32]>::try_from(hash.as_slice()).unwrap()
}

struct TxBuilder {
    hash: [u8; 32],
    inputs: Vec<((String, u32), String)>,
    outputs: Vec<(u64, RpcScript, Option<RpcScript>, String)>,
    witnesses: Vec<String>,
}

impl TxBuilder {
    fn new(hash_byte: u8) -> Self {
        Self {
            hash: [hash_byte; 32],
            inputs: Vec::new(),
            outputs: Vec::new(),
            witnesses: vec!["0x".to_string()],
        }
    }

    fn witnesses(mut self, witnesses: Vec<String>) -> Self {
        self.witnesses = witnesses;
        self
    }

    /// A mainnet `.bit` AccountCell naming `account_id` (empty type args, the
    /// id at `data[32..52]`).
    fn dotbit_output(mut self, capacity: u64, lock_args: u8, account_id: [u8; 20]) -> Self {
        let mut data = vec![0u8; 32];
        data.extend_from_slice(&account_id);
        data.extend_from_slice(&[0xFF; 20]);
        data.extend_from_slice(&1_000u64.to_le_bytes());
        self.outputs.push((
            capacity,
            script(SECP_LOCK_CODE_HASH, lock_args),
            Some(RpcScript {
                code_hash: ckbadger_indexer::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID
                    .to_string(),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            }),
            format!("0x{}", hex::encode(data)),
        ));
        self
    }

    fn input(mut self, prev_tx: &str, index: u32) -> Self {
        self.inputs
            .push(((prev_tx.to_string(), index), "0x0".into()));
        self
    }

    fn output(mut self, capacity: u64, lock_args: u8) -> Self {
        self.outputs.push((
            capacity,
            script(SECP_LOCK_CODE_HASH, lock_args),
            None,
            "0x".to_string(),
        ));
        self
    }

    /// A `.cell` name cell: Cells Account Lock (empty args) + Cells Account
    /// type script with the deployment's namespace args.
    fn dotcell_output(mut self, capacity: u64, data_hex: &str) -> Self {
        self.outputs.push((
            capacity,
            RpcScript {
                code_hash: DOTCELL_ACCOUNT_LOCK_CODE_HASH.to_string(),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            },
            Some(RpcScript {
                code_hash: DOTCELL_ACCOUNT_CODE_HASH.to_string(),
                hash_type: "type".to_string(),
                args: DOTCELL_NAMESPACE_ARGS.to_string(),
            }),
            data_hex.to_string(),
        ));
        self
    }

    fn udt_output(mut self, capacity: u64, lock_args: u8, amount: u128) -> Self {
        self.outputs.push((
            capacity,
            script(SECP_LOCK_CODE_HASH, lock_args),
            Some(script(SUDT_CODE_HASH, 0x77)),
            format!("0x{}", hex::encode(amount.to_le_bytes())),
        ));
        self
    }

    fn build(&self) -> RpcTransactionView {
        RpcTransactionView {
            hash: format!("0x{}", hex::encode(self.hash)),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: self
                .inputs
                .iter()
                .map(|((tx_hash, index), since)| RpcCellInput {
                    since: since.clone(),
                    previous_output: RpcOutPoint {
                        tx_hash: tx_hash.clone(),
                        index: format!("0x{index:x}"),
                    },
                })
                .collect(),
            outputs: self
                .outputs
                .iter()
                .map(|(capacity, lock, type_, _)| RpcCellOutput {
                    capacity: format!("0x{capacity:x}"),
                    lock: lock.clone(),
                    type_: type_.clone(),
                })
                .collect(),
            outputs_data: self
                .outputs
                .iter()
                .map(|(_, _, _, data)| data.clone())
                .collect(),
            witnesses: self.witnesses.clone(),
        }
    }
}

/// A DAS `ActionData` witness: `"das"` + type 0 + `{ action: Bytes, params: Bytes }`.
fn das_action_witness(action: &str) -> String {
    let bytes = |payload: &[u8]| {
        let mut out = (payload.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(payload);
        out
    };
    let fields = [bytes(action.as_bytes()), bytes(&[])];
    let header = 4 + 4 * fields.len();
    let total = header + fields.iter().map(Vec::len).sum::<usize>();
    let mut witness = b"das\0\0\0\0".to_vec();
    witness.extend_from_slice(&(total as u32).to_le_bytes());
    let mut offset = header as u32;
    for field in &fields {
        witness.extend_from_slice(&offset.to_le_bytes());
        offset += field.len() as u32;
    }
    for field in &fields {
        witness.extend_from_slice(field);
    }
    format!("0x{}", hex::encode(witness))
}

fn entry(time_added_to_pool_ms: u64) -> PoolEntryMeta {
    PoolEntryMeta {
        fee: 1_000,
        size: 500,
        cycles: 200_000,
        ancestors_count: 0,
        time_added_to_pool_ms,
    }
}

fn pool_info(last_txs_updated_at: u64) -> TxPoolInfo {
    TxPoolInfo {
        tip_hash: [0x11; 32],
        tip_number: 1_000,
        last_txs_updated_at,
    }
}

fn lookup(tx: RpcTransactionView, status: NodeTxStatus) -> PoolTxLookup {
    PoolTxLookup {
        status,
        transaction: Some(tx),
        block_number: None,
        block_hash: None,
    }
}

fn test_store() -> Arc<CkbadgerStore> {
    Arc::new(CkbadgerStore::open_test_unified_temp().unwrap())
}

fn refresher(
    source: Arc<FakePoolSource>,
    store: Arc<CkbadgerStore>,
    mirror: Arc<PoolMirror>,
    max_tracked_txs: usize,
) -> PoolRefresher {
    PoolRefresher::new(
        source,
        store,
        mirror,
        PoolRefresherConfig {
            max_tracked_txs: std::num::NonZeroUsize::new(max_tracked_txs)
                .expect("tests track at least one transaction"),
            network: ckbadger_indexer::parser::registry::Network::Mainnet,
        },
    )
}

fn setup(max_tracked_txs: usize) -> (Arc<FakePoolSource>, Arc<PoolMirror>, PoolRefresher) {
    let source = Arc::new(FakePoolSource::new());
    let mirror = Arc::new(PoolMirror::new(true));
    let refresher = refresher(
        source.clone(),
        test_store(),
        mirror.clone(),
        max_tracked_txs,
    );
    (source, mirror, refresher)
}

#[tokio::test]
async fn test_new_pool_tx_is_indexed_by_participant_lock() {
    let (source, mirror, mut refresher) = setup(100);

    let sender = 0xAA;
    let receiver = 0xBB;
    let tx = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .output(9_900_000_000, receiver)
        .build();

    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction([0xF0; 32], committed_parent(0xF0, 10_000_000_000, sender));
    source.set_transaction([0x01; 32], lookup(tx, NodeTxStatus::Pending));

    let outcome = refresher.refresh_once().await;
    assert_eq!(outcome.error, None);
    assert_eq!(outcome.added, 1);

    let snapshot = mirror.load();
    assert!(snapshot.status.healthy);
    assert_eq!(snapshot.status.pending, 1);
    assert_eq!(snapshot.records.len(), 1);

    let receiver_rows = snapshot.records_for_lock(&lock_hash(SECP_LOCK_CODE_HASH, receiver));
    assert_eq!(
        receiver_rows.len(),
        1,
        "the receiving lock must find the pool transaction"
    );
    let record = &receiver_rows[0];
    assert_eq!(record.pool_status, PoolStatus::Pending);
    assert_eq!(record.interpretation, Interpretation::Complete);

    let actions = record
        .actions
        .as_ref()
        .expect("complete record has actions");
    let receiver_delta = actions
        .participants
        .iter()
        .find(|p| p.id.as_bytes() == lock_hash(SECP_LOCK_CODE_HASH, receiver))
        .expect("receiver is a participant");
    assert_eq!(receiver_delta.ckb_delta, 9_900_000_000);

    let sender_rows = snapshot.records_for_lock(&lock_hash(SECP_LOCK_CODE_HASH, sender));
    assert_eq!(sender_rows.len(), 1, "the sender sees it too");
    let sender_delta = actions
        .participants
        .iter()
        .find(|p| p.id.as_bytes() == lock_hash(SECP_LOCK_CODE_HASH, sender))
        .expect("sender is a participant");
    assert_eq!(sender_delta.ckb_delta, -10_000_000_000);

    // AddrTxValue comes from the same constructor the indexer uses.
    let sender_participant = record
        .participant(&lock_hash(SECP_LOCK_CODE_HASH, sender))
        .expect("sender participant");
    assert_eq!(sender_participant.addr_tx.tx_type_str(), "sent");
    assert_eq!(sender_participant.addr_tx.capacity_change, -10_000_000_000);
}

/// A pending `.bit` registration is interpreted exactly as it will be once
/// committed: the DAS ActionData action becomes a `dotbit:*` protocol action
/// naming the registered account.
#[tokio::test]
async fn pending_dotbit_registration_carries_its_das_action() {
    let (source, mirror, mut refresher) = setup(100);
    let account_id = [0x2d; 20];
    let tx = TxBuilder::new(0x02)
        .input(&hex32(0xF1), 0)
        .dotbit_output(9_900_000_000, 0xBB, account_id)
        .witnesses(vec![das_action_witness("confirm_proposal")])
        .build();

    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x02; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction([0xF1; 32], committed_parent(0xF1, 10_000_000_000, 0xAA));
    source.set_transaction([0x02; 32], lookup(tx, NodeTxStatus::Pending));
    let outcome = refresher.refresh_once().await;
    assert_eq!(outcome.error, None);

    let snapshot = mirror.load();
    let rows = snapshot.records_for_lock(&lock_hash(SECP_LOCK_CODE_HASH, 0xBB));
    assert_eq!(rows.len(), 1);
    let actions = rows[0]
        .actions
        .as_ref()
        .expect("complete record has actions");
    let dotbit: Vec<(String, serde_json::Value)> = actions
        .protocol_actions
        .iter()
        .filter(|a| a.protocol == "dotbit")
        .map(|a| (a.action.clone(), a.metadata_value().unwrap()))
        .collect();
    assert_eq!(
        dotbit,
        vec![(
            "confirm_proposal".to_string(),
            serde_json::json!({ "accountId": format!("0x{}", hex::encode(account_id)) })
        )]
    );
}

#[tokio::test]
async fn test_chained_child_resolves_its_parent_from_the_pool() {
    let (source, mirror, mut refresher) = setup(100);

    let parent = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .output(9_900_000_000, 0xBB)
        .build();
    // The child spends the parent's output: an unconfirmed chained spend.
    let child = TxBuilder::new(0x02)
        .input(&hex32(0x01), 0)
        .output(9_800_000_000, 0xCC)
        .build();

    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![
            ([0x02; 32], entry(1_700_000_002_000)),
            ([0x01; 32], entry(1_700_000_001_000)),
        ],
        proposed: vec![],
    });
    source.set_transaction([0xF0; 32], committed_parent(0xF0, 10_000_000_000, 0xAA));
    source.set_transaction([0x01; 32], lookup(parent, NodeTxStatus::Pending));
    source.set_transaction([0x02; 32], lookup(child, NodeTxStatus::Pending));

    let outcome = refresher.refresh_once().await;
    assert_eq!(outcome.error, None);

    let snapshot = mirror.load();
    let child_record = snapshot.records.get(&[0x02; 32]).expect("child tracked");
    assert_eq!(
        child_record.interpretation,
        Interpretation::Complete,
        "a chained unconfirmed spend must resolve from its pool parent"
    );
    let actions = child_record.actions.as_ref().unwrap();
    let spender = actions
        .participants
        .iter()
        .find(|p| p.id.as_bytes() == lock_hash(SECP_LOCK_CODE_HASH, 0xBB))
        .expect("the parent's receiver is the child's spender");
    assert_eq!(spender.ckb_delta, -9_900_000_000);

    // by_lock orders newest time_added_to_pool first.
    let rows = snapshot.records_for_lock(&lock_hash(SECP_LOCK_CODE_HASH, 0xBB));
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].tx_hash, [0x02; 32]);
    assert_eq!(rows[1].tx_hash, [0x01; 32]);
}

#[tokio::test]
async fn test_unresolvable_input_is_partial_and_retried_to_completion() {
    let (source, mirror, mut refresher) = setup(100);

    let tx = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .output(9_900_000_000, 0xBB)
        .build();
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction([0x01; 32], lookup(tx, NodeTxStatus::Pending));
    // The node does not know the parent yet: the input cannot be resolved.

    refresher.refresh_once().await;
    let snapshot = mirror.load();
    let record = snapshot.records.get(&[0x01; 32]).expect("tracked anyway");
    assert_eq!(
        record.interpretation,
        Interpretation::Partial {
            reasons: vec![PartialReason::UnresolvedInput {
                tx_hash: [0xF0; 32],
                index: 0
            }]
        }
    );
    assert!(
        record.actions.is_none(),
        "a position derived from a partial input set would be wrong; none is published"
    );
    assert!(
        snapshot
            .records_for_lock(&lock_hash(SECP_LOCK_CODE_HASH, 0xBB))
            .is_empty(),
        "an uninterpretable record must not be attributed to any address"
    );
    assert_eq!(snapshot.status.partial, 1);

    // The node now knows the parent: same pool, retried, completed.
    source.set_transaction([0xF0; 32], committed_parent(0xF0, 10_000_000_000, 0xAA));
    refresher.refresh_once().await;

    let snapshot = mirror.load();
    let record = snapshot.records.get(&[0x01; 32]).unwrap();
    assert_eq!(record.interpretation, Interpretation::Complete);
    assert_eq!(
        snapshot
            .records_for_lock(&lock_hash(SECP_LOCK_CODE_HASH, 0xBB))
            .len(),
        1
    );
    assert_eq!(snapshot.status.partial, 0);
}

/// The committed transaction that created `hash_byte`'s output 0, owned by
/// `lock_args`. Resolver v2 reads a previous output from its creating
/// transaction, so this is how a test says "the node knows this cell".
fn committed_parent(hash_byte: u8, capacity: u64, lock_args: u8) -> PoolTxLookup {
    PoolTxLookup {
        status: NodeTxStatus::Committed,
        transaction: Some(
            TxBuilder::new(hash_byte)
                .input(&hex32(0xEE), 0)
                .output(capacity, lock_args)
                .build(),
        ),
        block_number: Some(4_000),
        block_hash: Some([0x44; 32]),
    }
}

/// A pool row names every party, including a sender whose lock appears only
/// as the output of another PENDING transaction — a lock no committed cell
/// and no `CF_LOCK_SCRIPTS` row has yet. The record carries the spent cells'
/// lock scripts, so that sender's address is encodable from the record alone.
#[tokio::test]
async fn chained_spend_from_a_never_seen_lock_exposes_its_lock_script() {
    let (source, mirror, mut refresher) = setup(100);
    let parent = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .output(9_900_000_000, 0xBB)
        .build();
    let child = TxBuilder::new(0x02)
        .input(&hex32(0x01), 0)
        .output(9_800_000_000, 0xCC)
        .build();
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![
            ([0x01; 32], entry(1_700_000_001_000)),
            ([0x02; 32], entry(1_700_000_002_000)),
        ],
        proposed: vec![],
    });
    source.set_transaction([0xF0; 32], committed_parent(0xF0, 10_000_000_000, 0xAA));
    source.set_transaction([0x01; 32], lookup(parent, NodeTxStatus::Pending));
    source.set_transaction([0x02; 32], lookup(child, NodeTxStatus::Pending));
    refresher.refresh_once().await;

    let snapshot = mirror.load();
    let child_record = snapshot.records.get(&[0x02; 32]).expect("child tracked");
    let sender = lock_hash(SECP_LOCK_CODE_HASH, 0xBB);
    assert!(
        child_record.participant(&sender).is_some(),
        "the never-seen lock is a party of the child"
    );
    let expected = super::snapshot::PoolLockScript {
        lock_hash: sender,
        code_hash: hex::decode(SECP_LOCK_CODE_HASH.trim_start_matches("0x")).unwrap(),
        hash_type: 1,
        args: vec![0xBB; 20],
    };
    assert_eq!(child_record.input_locks, vec![expected.clone()]);
    assert_eq!(child_record.lock_script(&sender), Some(expected));
    // Output locks answer through the same accessor.
    let payee = lock_hash(SECP_LOCK_CODE_HASH, 0xCC);
    assert_eq!(
        child_record.lock_script(&payee).map(|lock| lock.args),
        Some(vec![0xCC; 20])
    );
}

/// One round, three shapes of input: a chained pool spend (C spends B:0, both
/// pending), a spend of a committed parent (B spends F:0), and a transaction
/// that committed between `get_raw_tx_pool` and `get_transaction` — its input
/// (E:0) is already SPENT on chain. All three resolve in the same round;
/// nothing is left for a retry.
#[tokio::test]
async fn chained_pool_spend_and_just_committed_parent_resolve_in_one_round() {
    let (source, mirror, mut refresher) = setup(100);

    let b = TxBuilder::new(0x0B)
        .input(&hex32(0xF1), 0)
        .output(9_900_000_000, 0xBB)
        .build();
    let c = TxBuilder::new(0x0C)
        .input(&hex32(0x0B), 0)
        .output(9_800_000_000, 0xCC)
        .build();
    let d = TxBuilder::new(0x0D)
        .input(&hex32(0xE1), 0)
        .output(4_900_000_000, 0xDD)
        .build();

    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![
            ([0x0B; 32], entry(1_700_000_001_000)),
            ([0x0C; 32], entry(1_700_000_002_000)),
            ([0x0D; 32], entry(1_700_000_003_000)),
        ],
        proposed: vec![],
    });
    source.set_transaction([0xF1; 32], committed_parent(0xF1, 10_000_000_000, 0xAA));
    source.set_transaction([0xE1; 32], committed_parent(0xE1, 5_000_000_000, 0xAB));
    source.set_transaction([0x0B; 32], lookup(b, NodeTxStatus::Pending));
    source.set_transaction([0x0C; 32], lookup(c, NodeTxStatus::Pending));
    source.set_transaction(
        [0x0D; 32],
        PoolTxLookup {
            status: NodeTxStatus::Committed,
            transaction: Some(d),
            block_number: Some(4_001),
            block_hash: Some([0x45; 32]),
        },
    );

    let outcome = refresher.refresh_once().await;
    assert_eq!(outcome.error, None);
    assert_eq!(outcome.entry_errors, 0, "{outcome:?}");

    let snapshot = mirror.load();
    for hash in [[0x0B; 32], [0x0C; 32], [0x0D; 32]] {
        let record = snapshot.records.get(&hash).expect("tracked");
        assert_eq!(
            record.interpretation,
            Interpretation::Complete,
            "0x{} must resolve in this round",
            hex::encode(hash)
        );
        assert!(!record.needs_input_retry());
    }
    let d_actions = snapshot.records[&[0x0D; 32]].actions.as_ref().unwrap();
    let spender = d_actions
        .participants
        .iter()
        .find(|p| p.id.as_bytes() == lock_hash(SECP_LOCK_CODE_HASH, 0xAB))
        .expect("the spent parent output's owner is the spender");
    assert_eq!(spender.ckb_delta, -5_000_000_000);
}

#[tokio::test]
async fn test_committed_record_is_kept_until_the_store_has_indexed_it() {
    let source = Arc::new(FakePoolSource::new());
    let mirror = Arc::new(PoolMirror::new(true));
    let store = test_store();
    let mut refresher = refresher(source.clone(), store.clone(), mirror.clone(), 100);

    let tx = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .output(9_900_000_000, 0xBB)
        .build();
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction([0xF0; 32], committed_parent(0xF0, 10_000_000_000, 0xAA));
    source.set_transaction([0x01; 32], lookup(tx.clone(), NodeTxStatus::Pending));
    refresher.refresh_once().await;
    assert_eq!(mirror.load().records.len(), 1);

    // The node commits it; the local store has not indexed it yet.
    source.set_info(pool_info(2));
    source.set_raw_pool(RawTxPool::default());
    source.set_transaction(
        [0x01; 32],
        PoolTxLookup {
            status: NodeTxStatus::Committed,
            transaction: Some(tx),
            block_number: Some(4_242),
            block_hash: Some([0x33; 32]),
        },
    );
    refresher.refresh_once().await;

    let snapshot = mirror.load();
    let record = snapshot.records.get(&[0x01; 32]).expect("still tracked");
    assert_eq!(
        record.pool_status,
        PoolStatus::CommittedAwaitingIndex {
            block_number: 4_242,
            block_hash: [0x33; 32]
        },
        "a committed transaction must not vanish before the local index has it"
    );
    assert_eq!(snapshot.status.awaiting_index, 1);
    assert_eq!(
        snapshot
            .records_for_lock(&lock_hash(SECP_LOCK_CODE_HASH, 0xBB))
            .len(),
        1
    );

    // The indexer catches up: the record is dropped.
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_tx_hash_map(&[0x01; 32], 4_242, 0);
    batch.put_tx_index(
        4_242,
        0,
        &TxIndexEntry {
            tx_hash: [0x01; 32],
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: 1,
            fee: 1_000,
            tx_size: 500,
            cycles: Some(200_000),
            semantic_tags: 0,
        },
    );
    batch.commit().unwrap();

    source.set_info(pool_info(3));
    refresher.refresh_once().await;
    assert!(
        mirror.load().records.is_empty(),
        "once the store has the transaction the pool record is redundant"
    );
}

#[tokio::test]
async fn test_rejected_and_unknown_transactions_are_dropped() {
    for status in [NodeTxStatus::Rejected, NodeTxStatus::Unknown] {
        let (source, mirror, mut refresher) = setup(100);
        let tx = TxBuilder::new(0x01)
            .input(&hex32(0xF0), 0)
            .output(9_900_000_000, 0xBB)
            .build();
        source.set_info(pool_info(1));
        source.set_raw_pool(RawTxPool {
            pending: vec![([0x01; 32], entry(1_700_000_000_000))],
            proposed: vec![],
        });
        source.set_transaction([0xF0; 32], committed_parent(0xF0, 10_000_000_000, 0xAA));
        source.set_transaction([0x01; 32], lookup(tx.clone(), NodeTxStatus::Pending));
        refresher.refresh_once().await;
        assert_eq!(mirror.load().records.len(), 1);

        source.set_info(pool_info(2));
        source.set_raw_pool(RawTxPool::default());
        source.set_transaction([0x01; 32], lookup(tx.clone(), status));
        refresher.refresh_once().await;

        assert!(
            mirror.load().records.is_empty(),
            "a {status:?} transaction must be dropped, not shown as pending"
        );
    }
}

#[tokio::test]
async fn test_reorg_returns_a_committed_record_to_pending() {
    let (source, mirror, mut refresher) = setup(100);
    let tx = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .output(9_900_000_000, 0xBB)
        .build();
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction([0xF0; 32], committed_parent(0xF0, 10_000_000_000, 0xAA));
    source.set_transaction([0x01; 32], lookup(tx.clone(), NodeTxStatus::Pending));
    refresher.refresh_once().await;

    // Committed, awaiting index.
    source.set_info(pool_info(2));
    source.set_raw_pool(RawTxPool::default());
    source.set_transaction(
        [0x01; 32],
        PoolTxLookup {
            status: NodeTxStatus::Committed,
            transaction: Some(tx.clone()),
            block_number: Some(4_242),
            block_hash: Some([0x33; 32]),
        },
    );
    refresher.refresh_once().await;
    assert!(matches!(
        mirror.load().records[&[0x01; 32]].pool_status,
        PoolStatus::CommittedAwaitingIndex { .. }
    ));

    // A reorg puts it back in the pool.
    source.set_info(pool_info(3));
    source.set_transaction([0x01; 32], lookup(tx, NodeTxStatus::Pending));
    refresher.refresh_once().await;

    let snapshot = mirror.load();
    assert_eq!(
        snapshot.records[&[0x01; 32]].pool_status,
        PoolStatus::Pending
    );
    assert_eq!(snapshot.status.awaiting_index, 0);
    assert_eq!(snapshot.status.pending, 1);
}

#[tokio::test]
async fn test_pending_becomes_proposed_without_rebuilding_the_record() {
    let (source, mirror, mut refresher) = setup(100);
    let tx = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .output(9_900_000_000, 0xBB)
        .build();
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction([0xF0; 32], committed_parent(0xF0, 10_000_000_000, 0xAA));
    source.set_transaction([0x01; 32], lookup(tx, NodeTxStatus::Pending));
    refresher.refresh_once().await;
    let first_seen = mirror.load().records[&[0x01; 32]].first_seen_ms;

    source.set_info(pool_info(2));
    source.set_raw_pool(RawTxPool {
        pending: vec![],
        proposed: vec![([0x01; 32], entry(1_700_000_000_000))],
    });
    source.clear_calls();
    refresher.refresh_once().await;

    let snapshot = mirror.load();
    assert_eq!(
        snapshot.records[&[0x01; 32]].pool_status,
        PoolStatus::Proposed
    );
    assert_eq!(snapshot.status.proposed, 1);
    assert_eq!(snapshot.records[&[0x01; 32]].first_seen_ms, first_seen);
    assert!(
        !source
            .calls()
            .iter()
            .any(|call| call.starts_with("get_transaction")),
        "a status change must not re-fetch an unchanged transaction body: {:?}",
        source.calls()
    );
}

#[tokio::test]
async fn test_tracking_cap_keeps_the_newest_and_reports_truncation() {
    let (source, mirror, mut refresher) = setup(2);

    let mut pending = Vec::new();
    for index in 1u8..=3 {
        let tx = TxBuilder::new(index)
            .input(&hex32(0xF0 + index), 0)
            .output(9_900_000_000, 0xB0 + index)
            .build();
        source.set_transaction(
            [0xF0 + index; 32],
            committed_parent(0xF0 + index, 10_000_000_000, 0xA0 + index),
        );
        source.set_transaction([index; 32], lookup(tx, NodeTxStatus::Pending));
        pending.push(([index; 32], entry(1_700_000_000_000 + index as u64 * 1_000)));
    }
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending,
        proposed: vec![],
    });

    refresher.refresh_once().await;
    let snapshot = mirror.load();
    assert_eq!(snapshot.records.len(), 2);
    assert!(snapshot.status.truncated);
    assert!(
        snapshot.records.contains_key(&[3u8; 32]) && snapshot.records.contains_key(&[2u8; 32]),
        "the newest transactions by time_added_to_pool are the ones kept"
    );
}

#[tokio::test]
async fn test_unchanged_pool_costs_exactly_one_rpc() {
    let (source, _mirror, mut refresher) = setup(100);
    let tx = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .output(9_900_000_000, 0xBB)
        .build();
    source.set_info(pool_info(7));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction([0xF0; 32], committed_parent(0xF0, 10_000_000_000, 0xAA));
    source.set_transaction([0x01; 32], lookup(tx, NodeTxStatus::Pending));
    refresher.refresh_once().await;

    source.clear_calls();
    let outcome = refresher.refresh_once().await;

    assert!(outcome.skipped, "an unchanged pool needs no further work");
    assert_eq!(
        source.calls(),
        vec!["tx_pool_info".to_string()],
        "idle cost must be one cheap RPC"
    );
}

#[tokio::test]
async fn test_malformed_entry_is_reported_without_losing_other_records() {
    let (source, mirror, mut refresher) = setup(100);

    let good = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .output(9_900_000_000, 0xBB)
        .build();
    // Outputs and outputs_data disagree: the node handed us something we cannot
    // interpret.
    let mut broken = TxBuilder::new(0x02)
        .input(&hex32(0xF1), 0)
        .output(9_900_000_000, 0xCC)
        .build();
    broken.outputs_data.clear();

    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![
            ([0x01; 32], entry(1_700_000_001_000)),
            ([0x02; 32], entry(1_700_000_002_000)),
        ],
        proposed: vec![],
    });
    source.set_transaction([0xF0; 32], committed_parent(0xF0, 10_000_000_000, 0xAA));
    source.set_transaction([0xF1; 32], committed_parent(0xF1, 10_000_000_000, 0xAB));
    source.set_transaction([0x01; 32], lookup(good, NodeTxStatus::Pending));
    source.set_transaction([0x02; 32], lookup(broken, NodeTxStatus::Pending));

    let outcome = refresher.refresh_once().await;
    assert_eq!(outcome.entry_errors, 1);
    assert_eq!(outcome.error, None, "one bad entry must not fail the round");

    let snapshot = mirror.load();
    assert!(snapshot.status.healthy);
    assert_eq!(snapshot.status.entry_errors.len(), 1);
    assert_eq!(snapshot.status.entry_errors[0].tx_hash, [0x02; 32]);
    assert!(
        snapshot.records.contains_key(&[0x01; 32]),
        "the readable transaction is still mirrored"
    );
    assert!(!snapshot.records.contains_key(&[0x02; 32]));
}

#[tokio::test]
async fn test_rpc_failure_publishes_an_unhealthy_snapshot_not_an_empty_pool() {
    let (source, mirror, mut refresher) = setup(100);
    let tx = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .output(9_900_000_000, 0xBB)
        .build();
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction([0xF0; 32], committed_parent(0xF0, 10_000_000_000, 0xAA));
    source.set_transaction([0x01; 32], lookup(tx, NodeTxStatus::Pending));
    refresher.refresh_once().await;

    source.set_info_error("connection refused");
    let outcome = refresher.refresh_once().await;
    assert_eq!(outcome.error.as_deref(), Some("connection refused"));

    let snapshot = mirror.load();
    assert!(!snapshot.status.healthy);
    assert_eq!(
        snapshot.status.last_error.as_deref(),
        Some("connection refused")
    );
    assert_eq!(
        snapshot.records.len(),
        1,
        "records last observed stay visible; the response says the view is stale"
    );
}

/// A node whose TCP peer stops answering (no FIN, no RST) must not freeze the
/// mirror with its last snapshot still published as healthy. Every node call
/// is bounded: the round returns within the deadline, the snapshot says the
/// pool view is unavailable, and the records last observed are kept.
#[tokio::test(start_paused = true)]
async fn a_hung_node_marks_the_snapshot_unhealthy_within_the_deadline() {
    let (source, mirror, mut refresher) = setup(100);
    let tx = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .output(9_900_000_000, 0xBB)
        .build();
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction([0xF0; 32], committed_parent(0xF0, 10_000_000_000, 0xAA));
    source.set_transaction([0x01; 32], lookup(tx, NodeTxStatus::Pending));
    refresher.refresh_once().await;
    assert!(mirror.load().status.healthy);
    assert_eq!(mirror.load().records.len(), 1);

    source.set_hang(true);
    let started = tokio::time::Instant::now();
    let outcome =
        tokio::time::timeout(std::time::Duration::from_secs(16), refresher.refresh_once())
            .await
            .expect("a round against a hung node must return within the RPC deadline");
    assert!(started.elapsed() <= std::time::Duration::from_secs(16));

    let error = outcome.error.expect("the round failed as a whole");
    assert!(error.contains("timed out"), "{error}");
    assert_eq!(outcome.tracked, 1, "the records last observed are kept");
    let snapshot = mirror.load();
    assert!(!snapshot.status.healthy);
    assert!(
        snapshot
            .status
            .last_error
            .as_deref()
            .is_some_and(|error| error.contains("timed out")),
        "{:?}",
        snapshot.status.last_error
    );
    assert_eq!(snapshot.records.len(), 1);
}

// ---------------------------------------------------------------------------
// Round hygiene
// ---------------------------------------------------------------------------

/// A pending transaction spending `funding_byte`'s output 0, paying `payee`.
fn funded_pool_tx(source: &FakePoolSource, hash_byte: u8, funding_byte: u8, payee: u8) {
    source.set_transaction(
        [funding_byte; 32],
        committed_parent(funding_byte, 10_000_000_000, 0xAA),
    );
    source.set_transaction(
        [hash_byte; 32],
        lookup(
            TxBuilder::new(hash_byte)
                .input(&hex32(funding_byte), 0)
                .output(9_900_000_000, payee)
                .build(),
            NodeTxStatus::Pending,
        ),
    );
}

/// A pending transaction the resolver cannot read (outputs/outputs_data
/// disagree): a deterministic build failure.
fn malformed_pool_tx(source: &FakePoolSource, hash_byte: u8, funding_byte: u8) {
    source.set_transaction(
        [funding_byte; 32],
        committed_parent(funding_byte, 10_000_000_000, 0xAA),
    );
    let mut broken = TxBuilder::new(hash_byte)
        .input(&hex32(funding_byte), 0)
        .output(9_900_000_000, 0xCC)
        .build();
    broken.outputs_data.clear();
    source.set_transaction([hash_byte; 32], lookup(broken, NodeTxStatus::Pending));
}

/// An idle round (pool unchanged, nothing to retry) republishes the snapshot;
/// it must say what the last full round found, not that the mirror is
/// untruncated and error-free.
#[tokio::test]
async fn idle_round_keeps_truncated_and_entry_errors() {
    let (source, mirror, mut refresher) = setup(2);
    funded_pool_tx(&source, 0x01, 0xF1, 0xB1);
    funded_pool_tx(&source, 0x02, 0xF2, 0xB2);
    funded_pool_tx(&source, 0x03, 0xF3, 0xB3);
    malformed_pool_tx(&source, 0x04, 0xF4);
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: (1u8..=4)
            .map(|index| {
                (
                    [index; 32],
                    entry(1_700_000_000_000 + u64::from(index) * 1_000),
                )
            })
            .collect(),
        proposed: vec![],
    });

    refresher.refresh_once().await;
    let full = mirror.load();
    assert!(full.status.truncated);
    assert_eq!(full.status.entry_errors.len(), 1);

    let outcome = refresher.refresh_once().await;
    assert!(outcome.skipped, "{outcome:?}");
    let idle = mirror.load();
    assert!(idle.status.truncated, "an idle round must not untruncate");
    assert_eq!(
        idle.status.entry_errors, full.status.entry_errors,
        "an idle round must not forget the entry errors"
    );
}

/// A new pool transaction whose first build fails transiently (the node did
/// not answer for it) is retried on a backoff of 2, 4, 8, 8… rounds — even
/// while the pool itself does not change, which used to mean never.
#[tokio::test]
async fn transient_build_failure_is_retried_with_backoff() {
    let (source, mirror, mut refresher) = setup(100);
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction_error([0x01; 32], "node is busy");

    let mut fetched_in_rounds = Vec::new();
    for round in 1..=15u32 {
        let before = source.transaction_calls(&[0x01; 32]);
        refresher.refresh_once().await;
        if source.transaction_calls(&[0x01; 32]) > before {
            fetched_in_rounds.push(round);
        }
    }
    assert_eq!(fetched_in_rounds, vec![1, 3, 7, 15]);

    // The node answers again: the next due round (15 + 8) picks it up.
    funded_pool_tx(&source, 0x01, 0xF1, 0xB1);
    for _ in 16..=23 {
        refresher.refresh_once().await;
    }
    assert!(mirror.load().records.contains_key(&[0x01; 32]));
}

/// A transaction whose interpretation failed deterministically is not
/// re-fetched while it sits in the pool — including after rounds in which the
/// pool did not change but another record was being retried.
#[tokio::test]
async fn failed_memo_survives_unchanged_rounds() {
    let (source, _mirror, mut refresher) = setup(100);
    malformed_pool_tx(&source, 0x01, 0xF1);
    // A second transaction whose parent the node does not know yet: it stays
    // partial, so unchanged-pool rounds still do work.
    source.set_transaction(
        [0x02; 32],
        lookup(
            TxBuilder::new(0x02)
                .input(&hex32(0xF2), 0)
                .output(9_900_000_000, 0xBB)
                .build(),
            NodeTxStatus::Pending,
        ),
    );
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![
            ([0x01; 32], entry(1_700_000_001_000)),
            ([0x02; 32], entry(1_700_000_002_000)),
        ],
        proposed: vec![],
    });

    refresher.refresh_once().await;
    assert_eq!(source.transaction_calls(&[0x01; 32]), 1);
    // Unchanged pool, but the partial record forces a working round.
    let outcome = refresher.refresh_once().await;
    assert!(!outcome.skipped);
    // The pool changes (another round of churn elsewhere).
    source.set_info(pool_info(2));
    refresher.refresh_once().await;

    assert_eq!(
        source.transaction_calls(&[0x01; 32]),
        1,
        "a known-bad transaction must not be re-fetched while it stays in the pool"
    );
}

/// A real node answers `get_transaction` for a transaction that left the pool
/// between `get_raw_tx_pool` and the body fetch with
/// `{transaction: null, tx_status: unknown}`. That is churn, not an error.
#[tokio::test]
async fn unknown_status_without_body_is_pool_churn_not_an_error() {
    let (source, mirror, mut refresher) = setup(100);
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction(
        [0x01; 32],
        PoolTxLookup {
            status: NodeTxStatus::Unknown,
            transaction: None,
            block_number: None,
            block_hash: None,
        },
    );

    let outcome = refresher.refresh_once().await;
    assert_eq!(outcome.entry_errors, 0, "{outcome:?}");
    let snapshot = mirror.load();
    assert!(snapshot.status.entry_errors.is_empty());
    assert!(snapshot.records.is_empty());
}

/// A record whose pool status and entry did not change is carried into the
/// next snapshot as the same allocation, not deep-cloned every round.
#[tokio::test]
async fn unchanged_records_are_not_cloned() {
    let (source, mirror, mut refresher) = setup(100);
    funded_pool_tx(&source, 0x01, 0xF1, 0xB1);
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    refresher.refresh_once().await;
    let first = mirror.load().records[&[0x01; 32]].clone();

    // The pool moved (so the round does work), but this entry did not.
    source.set_info(pool_info(2));
    refresher.refresh_once().await;
    let second = mirror.load().records[&[0x01; 32]].clone();
    assert!(Arc::ptr_eq(&first, &second));
}

/// The tracking cap is applied to the pool membership BEFORE any body is
/// fetched: a transaction outside the cap is never asked for.
#[tokio::test]
async fn above_cap_txs_are_never_fetched() {
    let (source, mirror, mut refresher) = setup(2);
    for index in 1u8..=3 {
        funded_pool_tx(&source, index, 0xF0 + index, 0xB0 + index);
    }
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: (1u8..=3)
            .map(|index| {
                (
                    [index; 32],
                    entry(1_700_000_000_000 + u64::from(index) * 1_000),
                )
            })
            .collect(),
        proposed: vec![],
    });

    refresher.refresh_once().await;
    source.set_info(pool_info(2));
    refresher.refresh_once().await;

    assert_eq!(
        source.transaction_calls(&[0x01; 32]),
        0,
        "the oldest transaction is beyond the cap and must never be fetched"
    );
    let snapshot = mirror.load();
    assert!(snapshot.status.truncated);
    assert_eq!(snapshot.records.len(), 2);
}

/// Records that left the pool are resolved with bounded concurrency, not one
/// node round trip after another.
#[tokio::test(start_paused = true)]
async fn gone_records_resolve_concurrently() {
    let (source, mirror, mut refresher) = setup(100);
    for index in 1u8..=8 {
        funded_pool_tx(&source, index, 0xF0 + index, 0xB0 + index);
    }
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: (1u8..=8)
            .map(|index| ([index; 32], entry(1_700_000_000_000 + u64::from(index))))
            .collect(),
        proposed: vec![],
    });
    refresher.refresh_once().await;
    assert_eq!(mirror.load().records.len(), 8);

    // All eight are committed; none is indexed yet.
    for index in 1u8..=8 {
        let mut committed = lookup(TxBuilder::new(index).build(), NodeTxStatus::Committed);
        committed.block_number = Some(5_000);
        committed.block_hash = Some([0x55; 32]);
        source.set_transaction([index; 32], committed);
    }
    source.set_info(pool_info(2));
    source.set_raw_pool(RawTxPool::default());
    source.set_latency(std::time::Duration::from_secs(1));
    refresher.refresh_once().await;

    assert_eq!(mirror.load().status.awaiting_index, 8);
    assert!(
        source.max_in_flight() > 1,
        "gone records were resolved one at a time"
    );
}

/// Single calculation path: one transaction interpreted through the live-sync
/// `TxView` shape (input data withheld, UDT amount from the store) and through
/// the pool resolver (input data from the node) must produce the SAME
/// `TxActions`. If these ever diverge, a transaction would read one way in the
/// pool and another once committed.
#[tokio::test]
async fn test_interpretation_parity_between_live_sync_and_pool_resolution() {
    use ckbadger_indexer::db::{
        build_tx_actions_with_production_detectors, InputCellView, OutputCellView, TxView,
    };

    let amount_in: u128 = 5_000;
    let amount_out: u128 = 5_000;
    let tx = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .udt_output(14_200_000_000, 0xBB, amount_out)
        .build();

    // --- Pool path: the node hands us the input cell with its data. ---
    let input_cell = ResolvedCell::new(
        14_300_000_000,
        hex::decode(SECP_LOCK_CODE_HASH.trim_start_matches("0x")).unwrap(),
        1,
        vec![0xAA; 20],
        Some((
            hex::decode(SUDT_CODE_HASH.trim_start_matches("0x")).unwrap(),
            1,
            vec![0x77; 20],
        )),
        amount_in.to_le_bytes().to_vec(),
        ckbadger_indexer::parser::registry::Network::Mainnet,
        None,
    )
    .unwrap();
    assert_eq!(
        input_cell.udt_amount,
        Some(amount_in),
        "the resolver must read the UDT amount out of the node's cell data"
    );

    let mut previous_outputs = std::collections::HashMap::new();
    previous_outputs.insert(([0xF0; 32], 0u32), input_cell.clone());
    let resolved = resolve_pool_tx(
        &tx,
        &previous_outputs,
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap();
    let zero_block_hash = [0u8; 32];
    let pool_view = resolved
        .tx_view(&zero_block_hash, 1_700_000_000_000, &[])
        .expect("all inputs resolved");
    let pool_actions = build_tx_actions_with_production_detectors(
        &[pool_view],
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap();

    // --- Live-sync path: input built from the store's LiveCellInfo, which has
    // no data bytes and carries the UDT amount as a stored field. ---
    let output = &resolved.outputs[0];
    let live_view = TxView {
        unread_item_type_scripts: Vec::new(),
        rereads: Vec::new(),
        tx_hash: &resolved.tx_hash,
        block_hash: &zero_block_hash,
        tx_index: 0,
        block_number: 0,
        timestamp: 1_700_000_000_000,
        is_cellbase: false,
        dotbit_action: None,
        inputs: vec![InputCellView {
            previous_tx_hash: &[0xF0; 32],
            previous_output_index: 0,
            lock_script_hash: &input_cell.lock_script_hash,
            lock_code_hash: &input_cell.lock_code_hash,
            lock_hash_type: input_cell.lock_hash_type,
            lock_args: &input_cell.lock_args,
            capacity: input_cell.capacity,
            occupied_capacity: input_cell.occupied_capacity,
            type_code_hash: input_cell.type_code_hash.as_deref(),
            type_hash_type: input_cell.type_hash_type,
            type_script_hash: input_cell.type_script_hash.as_deref(),
            type_args: input_cell.type_args.as_deref(),
            udt_amount: Some(amount_in),
            item_id: None,
            dotcell: None,
            // Live sync retains no input cell data.
            data_size: 0,
            data: &[],
            is_dao_withdraw_request: false,
            dao_compensation: None,
        }],
        outputs: vec![OutputCellView {
            capacity: output.capacity,
            lock_code_hash: &output.lock_code_hash,
            lock_hash_type: output.lock_hash_type,
            lock_args: &output.lock_args,
            lock_script_hash: &output.lock_script_hash,
            type_code_hash: output.type_code_hash.as_deref(),
            type_hash_type: output.type_hash_type,
            type_args: output.type_args.as_deref(),
            type_script_hash: output.type_script_hash.as_deref(),
            data_hash: &[0u8; 32],
            data_size: output.data.len() as i32,
            data: &output.data,
            item: None,
        }],
    };
    let live_actions = build_tx_actions_with_production_detectors(
        &[live_view],
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap();

    assert_eq!(
        serde_json::to_value(&pool_actions).unwrap(),
        serde_json::to_value(&live_actions).unwrap(),
        "the pool resolver and the live-sync path must interpret the same transaction identically"
    );
}

/// The Stable++ detector is one of the production detectors, so it interprets
/// a pending transaction here as it does a committed one, and it refuses a
/// consumed asset cell whose data holds an amount and for which none was
/// resolved: such a pool entry would be a failed one. The resolver has the
/// node's copy of each consumed cell, data included: for the asset's pair the
/// amount is resolved exactly when the data is 16 bytes or more, and the view
/// hands the data's length over beside it. So a pending repay is a repay, and
/// a consumed asset cell too short for an amount holds none.
#[test]
fn test_pool_resolves_a_stablepp_asset_cells_amount_exactly_when_its_data_holds_one() {
    use ckbadger_indexer::db::build_tx_actions_with_production_detectors;
    use ckbadger_indexer::parser::stablepp::ASSET_CODE_HASH_MAINNET;

    /// The corrected Stable++ vault lock (registry-mapped), by type.
    const VAULT_LOCK: &str = "0x4ed68fcb7eaa4ff78d46a2fad88a32ce9caffd4b96a0a4bba96ff4871f018675";
    let code = |hash: &str| hex::decode(hash.trim_start_matches("0x")).unwrap();
    let asset_cell = |data: Vec<u8>| {
        ResolvedCell::new(
            14_200_000_000,
            code(SECP_LOCK_CODE_HASH),
            1,
            vec![0xAA; 20],
            Some((code(ASSET_CODE_HASH_MAINNET), 1, vec![0x77; 32])),
            data,
            ckbadger_indexer::parser::registry::Network::Mainnet,
            None,
        )
        .unwrap()
    };

    for short in [0, 8, 15] {
        assert_eq!(
            asset_cell(vec![0xD7; short]).udt_amount,
            None,
            "{short} bytes"
        );
    }
    let mut with_extension = 500u128.to_le_bytes().to_vec();
    assert_eq!(asset_cell(with_extension.clone()).udt_amount, Some(500));
    with_extension.extend_from_slice(&[0xD7; 32]);
    assert_eq!(asset_cell(with_extension).udt_amount, Some(500));

    // A vault consumed and recreated; 500 RUSD and an asset cell of 8 bytes in,
    // 200 RUSD out: a repay.
    let mut builder = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .input(&hex32(0xF1), 0)
        .input(&hex32(0xF2), 0);
    builder.outputs.push((
        57_800_000_000,
        script(VAULT_LOCK, 0x01),
        None,
        "0x".to_string(),
    ));
    builder.outputs.push((
        14_200_000_000,
        script(SECP_LOCK_CODE_HASH, 0xBB),
        Some(RpcScript {
            code_hash: ASSET_CODE_HASH_MAINNET.to_string(),
            hash_type: "type".to_string(),
            args: format!("0x{}", hex::encode([0x77; 32])),
        }),
        format!("0x{}", hex::encode(200u128.to_le_bytes())),
    ));
    let tx = builder.build();

    let mut previous_outputs = std::collections::HashMap::new();
    previous_outputs.insert(
        ([0xF0; 32], 0u32),
        ResolvedCell::new(
            57_800_000_000,
            code(VAULT_LOCK),
            1,
            vec![0x01; 20],
            None,
            vec![],
            ckbadger_indexer::parser::registry::Network::Mainnet,
            None,
        )
        .unwrap(),
    );
    previous_outputs.insert(
        ([0xF1; 32], 0u32),
        asset_cell(500u128.to_le_bytes().to_vec()),
    );
    previous_outputs.insert(([0xF2; 32], 0u32), asset_cell(vec![0xD7; 8]));
    let resolved = resolve_pool_tx(
        &tx,
        &previous_outputs,
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap();
    let zero_block_hash = [0u8; 32];
    let view = resolved
        .tx_view(&zero_block_hash, 1_700_000_000_000, &[])
        .expect("all inputs resolved");
    assert_eq!(
        view.inputs
            .iter()
            .map(|input| (input.udt_amount, input.data_size))
            .collect::<Vec<_>>(),
        vec![(None, 0), (Some(500), 16), (None, 8)]
    );

    let actions = build_tx_actions_with_production_detectors(
        &[view],
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap();
    let stablepp: Vec<(String, serde_json::Value)> = actions[0]
        .protocol_actions
        .iter()
        .filter(|action| action.protocol == "stablepp")
        .map(|action| (action.action.clone(), action.metadata_value().unwrap()))
        .collect();
    assert_eq!(stablepp.len(), 1, "{stablepp:?}");
    assert_eq!(stablepp[0].0, "repay");
    assert_eq!(stablepp[0].1["supplyDirection"], "burn");
}

/// The activity builder reads every consumed UDT cell by one rule
/// (`UdtParser::recorded_amount`): the amount recorded for it, none for data
/// shorter than an amount, and a refusal for a cell of 16 bytes or more with
/// none recorded, which on a sync path stops the block. In the pool the
/// consumed cell is the node's copy, data included: for a pair of each UDT
/// standard the resolver records the amount exactly when the data is 16 bytes
/// or more, and the view hands the data's length over beside it, so a pending
/// transaction that consumes a UDT cell of any length is interpreted. A cell
/// handed over without the amount its data holds (no resolver path builds
/// one) is refused as on a sync path; the mirror records a transaction whose
/// interpretation fails as a failed one (`build_record`).
#[test]
fn test_pool_hands_a_consumed_udt_cell_over_as_the_amount_rule_reads_it() {
    use ckbadger_indexer::db::build_tx_actions_with_production_detectors;
    use ckbadger_indexer::parser::stablepp::ASSET_CODE_HASH_MAINNET;
    use ckbadger_indexer::parser::udt::XUDT_CODE_HASH_TYPE_MAINNET;

    let code = |hash: &str| hex::decode(hash.trim_start_matches("0x")).unwrap();
    let zero_block_hash = [0u8; 32];
    // sUDT, xUDT and an xUDT-compatible deployment, each by its reference.
    for udt in [
        SUDT_CODE_HASH,
        XUDT_CODE_HASH_TYPE_MAINNET,
        ASSET_CODE_HASH_MAINNET,
    ] {
        let udt_cell = |data: Vec<u8>| {
            ResolvedCell::new(
                14_200_000_000,
                code(SECP_LOCK_CODE_HASH),
                1,
                vec![0xAA; 20],
                Some((code(udt), 1, vec![0x77; 32])),
                data,
                ckbadger_indexer::parser::registry::Network::Mainnet,
                None,
            )
            .unwrap()
        };
        let tx = TxBuilder::new(0x01)
            .input(&hex32(0xF0), 0)
            .output(14_100_000_000, 0xBB)
            .build();
        // What the view hands over of the consumed cell, and what the
        // production builder makes of the transaction.
        let interpret = |cell: ResolvedCell| {
            let mut previous_outputs = std::collections::HashMap::new();
            previous_outputs.insert(([0xF0; 32], 0u32), cell);
            let resolved = resolve_pool_tx(
                &tx,
                &previous_outputs,
                ckbadger_indexer::parser::registry::Network::Mainnet,
            )
            .unwrap();
            let view = resolved
                .tx_view(&zero_block_hash, 1_700_000_000_000, &[])
                .expect("all inputs resolved");
            let handed_over = (view.inputs[0].udt_amount, view.inputs[0].data_size);
            (
                handed_over,
                build_tx_actions_with_production_detectors(
                    &[view],
                    ckbadger_indexer::parser::registry::Network::Mainnet,
                )
                .map(|_| ()),
            )
        };

        for len in [0usize, 8, 15, 16, 17, 48] {
            let mut data = 500u128.to_le_bytes().to_vec();
            data.resize(48, 0xD7);
            data.truncate(len);
            let (handed_over, interpreted) = interpret(udt_cell(data));
            assert_eq!(
                handed_over,
                ((len >= 16).then_some(500), len as i32),
                "{udt}, {len} bytes"
            );
            interpreted.unwrap_or_else(|error| panic!("{udt}, {len} bytes: {error:#}"));
        }

        let mut lost = udt_cell(500u128.to_le_bytes().to_vec());
        lost.udt_amount = None;
        let (handed_over, interpreted) = interpret(lost);
        assert_eq!(handed_over, (None, 16), "{udt}");
        let error = match interpreted {
            Ok(()) => panic!(
                "{udt}: a consumed UDT cell handed over without the amount its data holds \
                 was interpreted"
            ),
            Err(error) => format!("{error:#}"),
        };
        for part in [
            "activity builder: consumed UDT cell",
            "the amount written when the cell was created is lost",
            &format!("prev_outpoint=0x{}:0", hex::encode([0xF0; 32])),
            "data_size=16",
        ] {
            assert!(
                error.contains(part),
                "{udt}: the error names {part}: {error}"
            );
        }
    }
}

/// Lane "amount fail fast", round 3 (1): the pool behaviour, pinned
/// unchanged. The builder's refusal of a consumed UDT cell handed over
/// without the amount its data holds is the amount rule's typed error and no
/// rebuild-required error (that class is the live sync's, for a stored
/// payload): the mirror records the pending transaction as failed, and the
/// words it keeps (`build_record`: "activity interpretation failed: {e}", the
/// error's own line) say who refused, why, and which cell.
#[test]
fn test_pool_records_the_builders_refusal_of_a_lost_amount_as_a_failed_interpretation() {
    use ckbadger_indexer::db::build_tx_actions_with_production_detectors;
    use ckbadger_indexer::parser::udt::{LostUdtAmountAt, XUDT_CODE_HASH_TYPE_MAINNET};

    let code = |hash: &str| hex::decode(hash.trim_start_matches("0x")).unwrap();
    let mut lost = ResolvedCell::new(
        14_200_000_000,
        code(SECP_LOCK_CODE_HASH),
        1,
        vec![0xAA; 20],
        Some((code(XUDT_CODE_HASH_TYPE_MAINNET), 1, vec![0x77; 32])),
        500u128.to_le_bytes().to_vec(),
        ckbadger_indexer::parser::registry::Network::Mainnet,
        None,
    )
    .unwrap();
    lost.udt_amount = None;
    let tx = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .output(14_100_000_000, 0xBB)
        .build();
    let mut previous_outputs = std::collections::HashMap::new();
    previous_outputs.insert(([0xF0; 32], 0u32), lost);
    let resolved = resolve_pool_tx(
        &tx,
        &previous_outputs,
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap();
    let view = resolved
        .tx_view(&[0u8; 32], 1_700_000_000_000, &[])
        .expect("all inputs resolved");
    let error = build_tx_actions_with_production_detectors(
        &[view],
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .expect_err("a consumed UDT cell without the amount its data holds is refused");

    let refusal = error
        .downcast_ref::<LostUdtAmountAt>()
        .unwrap_or_else(|| panic!("the refusal is the rule's typed error: {error:#}"));
    assert_eq!(refusal.out_point(), (&[0xF0; 32][..], 0));
    assert!(
        !ckbadger_indexer::lifecycle::is_rebuild_required(&error),
        "the pool mirror gets no rebuild-required error: {error:#}"
    );
    // `build_record`'s words for the failed entry.
    let recorded = format!("activity interpretation failed: {error}");
    for part in [
        "activity interpretation failed: activity builder: consumed UDT cell: no amount is \
         recorded for the cell",
        "the amount written when the cell was created is lost",
        &format!("prev_outpoint=0x{}:0", hex::encode([0xF0; 32])),
        "data_size=16",
    ] {
        assert!(
            recorded.contains(part),
            "the failed entry names {part}: {recorded}"
        );
    }
}

/// Lane "token row and delta order", round 5: a PENDING transaction whose
/// consumed cells of one token sum above u128 for one lock has its record in
/// the pool mirror. Two cells of `u128::MAX` of an sUDT whose owner is the
/// cells' own lock (the token's args are that lock's hash: owner mode, so a
/// node admits the transaction to its pool) are spent together. The mirror
/// interprets a pending transaction with the activity builder; the builder
/// refused the party's consumed side ("udt input delta overflow") and the
/// mirror recorded a failed entry. It builds now: the party's token delta is
/// − 2 × u128::MAX, exactly.
#[test]
fn test_pool_interprets_a_pending_transaction_whose_consumed_token_cells_sum_above_u128() {
    use ckbadger_indexer::db::build_tx_actions_with_production_detectors;

    let code = |hash: &str| hex::decode(hash.trim_start_matches("0x")).unwrap();
    let owner_lock_hash = ckbadger_common::script_hash(&code(SECP_LOCK_CODE_HASH), 1, &[0xAA; 20]);
    let max_cell = || {
        ResolvedCell::new(
            14_200_000_000,
            code(SECP_LOCK_CODE_HASH),
            1,
            vec![0xAA; 20],
            Some((code(SUDT_CODE_HASH), 1, owner_lock_hash.to_vec())),
            u128::MAX.to_le_bytes().to_vec(),
            ckbadger_indexer::parser::registry::Network::Mainnet,
            None,
        )
        .unwrap()
    };
    let tx = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .input(&hex32(0xF0), 1)
        .output(28_300_000_000, 0xBB)
        .build();
    let mut previous_outputs = std::collections::HashMap::new();
    previous_outputs.insert(([0xF0; 32], 0u32), max_cell());
    previous_outputs.insert(([0xF0; 32], 1u32), max_cell());
    let resolved = resolve_pool_tx(
        &tx,
        &previous_outputs,
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap();
    let view = resolved
        .tx_view(&[0u8; 32], 1_700_000_000_000, &[])
        .expect("all inputs resolved");
    let actions = build_tx_actions_with_production_detectors(
        &[view],
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap_or_else(|error| {
        panic!("the mirror would record a failed entry: activity interpretation failed: {error:#}")
    });
    let deltas: Vec<(String, bool)> = actions[0]
        .participants
        .iter()
        .flat_map(|party| &party.item_deltas)
        .map(|delta| (delta.magnitude.to_string(), delta.negative))
        .collect();
    assert_eq!(
        deltas,
        vec![("680564733841876926926749214863536422910".to_string(), true)],
        "the one token delta of the transaction: the spender's, − 2 × u128::MAX"
    );
}

/// The same transaction through the MIRROR itself, a whole refresh round:
/// the node's pool holds a pending transaction that spends two committed
/// cells of `u128::MAX` of an sUDT whose owner is the spender (the token's
/// args are the hash of the spender's lock: owner mode, so the node admitted
/// it). The mirror publishes its record, complete, with the spender's token
/// delta of − 2 × u128::MAX, and reports no entry error. With the builder's
/// refusal the round reported one entry error ("activity interpretation
/// failed: udt input delta overflow: …"), kept the transaction among its
/// failed ones and published no record of it.
#[tokio::test]
async fn a_pending_transaction_whose_token_cells_sum_above_u128_has_its_record_in_the_mirror() {
    let (source, mirror, mut refresher) = setup(100);
    let owner = 0xAA;
    let token = RpcScript {
        code_hash: SUDT_CODE_HASH.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode(lock_hash(SECP_LOCK_CODE_HASH, owner))),
    };
    let max = format!("0x{}", hex::encode(u128::MAX.to_le_bytes()));
    let mut parent = TxBuilder::new(0xF0).input(&hex32(0xEE), 0);
    for _ in 0..2 {
        parent.outputs.push((
            14_200_000_000,
            script(SECP_LOCK_CODE_HASH, owner),
            Some(token.clone()),
            max.clone(),
        ));
    }
    let spend = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .input(&hex32(0xF0), 1)
        .output(28_300_000_000, 0xBB)
        .build();

    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction(
        [0xF0; 32],
        PoolTxLookup {
            status: NodeTxStatus::Committed,
            transaction: Some(parent.build()),
            block_number: Some(4_000),
            block_hash: Some([0x44; 32]),
        },
    );
    source.set_transaction([0x01; 32], lookup(spend, NodeTxStatus::Pending));

    let outcome = refresher.refresh_once().await;
    assert_eq!(outcome.error, None);
    let snapshot = mirror.load();
    assert_eq!(
        (
            outcome.entry_errors,
            snapshot
                .status
                .entry_errors
                .iter()
                .map(|error| format!("{error:?}"))
                .collect::<Vec<_>>()
        ),
        (0, Vec::<String>::new()),
        "the pending transaction is no failed entry"
    );
    let record = snapshot
        .records
        .get(&[0x01; 32])
        .expect("the pending transaction has its record");
    assert_eq!(record.pool_status, PoolStatus::Pending);
    assert_eq!(record.interpretation, Interpretation::Complete);
    let actions = record
        .actions
        .as_ref()
        .expect("a complete record has actions");
    let deltas: Vec<(Vec<u8>, String, bool)> = actions
        .participants
        .iter()
        .flat_map(|party| {
            party.item_deltas.iter().map(|delta| {
                (
                    party.id.as_bytes().to_vec(),
                    delta.magnitude.to_string(),
                    delta.negative,
                )
            })
        })
        .collect();
    assert_eq!(
        deltas,
        vec![(
            lock_hash(SECP_LOCK_CODE_HASH, owner).to_vec(),
            "680564733841876926926749214863536422910".to_string(),
            true
        )],
        "the spender's one token delta, − 2 × u128::MAX"
    );
}

/// Round 6 (C6): the CREATED side through the mirror, a whole refresh round.
/// The node's pool holds a pending mint: the token's owner (the token's args
/// are the hash of its lock, and the transaction spends its committed plain
/// cell: owner mode, so the node admitted it) creates two cells of
/// `u128::MAX` of an sUDT for one lock. The receiver's cells of the token
/// sum above u128 on the created side. The mirror publishes the record,
/// complete, with the receiver's token delta of + 2 × u128::MAX, and reports
/// no entry error. (The consumed side is the test above; the builder refused
/// this side with "udt output delta overflow".)
#[tokio::test]
async fn a_pending_mint_of_two_cells_of_u128_max_to_one_lock_has_its_record_in_the_mirror() {
    let (source, mirror, mut refresher) = setup(100);
    let (owner, receiver) = (0xAA, 0xBB);
    let token = RpcScript {
        code_hash: SUDT_CODE_HASH.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode(lock_hash(SECP_LOCK_CODE_HASH, owner))),
    };
    let max = format!("0x{}", hex::encode(u128::MAX.to_le_bytes()));
    let mut mint = TxBuilder::new(0x01).input(&hex32(0xF0), 0);
    for _ in 0..2 {
        mint.outputs.push((
            14_200_000_000,
            script(SECP_LOCK_CODE_HASH, receiver),
            Some(token.clone()),
            max.clone(),
        ));
    }
    let mint = mint.output(71_500_000_000, owner).build();

    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction([0xF0; 32], committed_parent(0xF0, 100_000_000_000, owner));
    source.set_transaction([0x01; 32], lookup(mint, NodeTxStatus::Pending));

    let outcome = refresher.refresh_once().await;
    assert_eq!(outcome.error, None);
    let snapshot = mirror.load();
    assert_eq!(
        (
            outcome.entry_errors,
            snapshot
                .status
                .entry_errors
                .iter()
                .map(|error| format!("{error:?}"))
                .collect::<Vec<_>>()
        ),
        (0, Vec::<String>::new()),
        "the pending mint is no failed entry"
    );
    let record = snapshot
        .records
        .get(&[0x01; 32])
        .expect("the pending mint has its record");
    assert_eq!(record.pool_status, PoolStatus::Pending);
    assert_eq!(record.interpretation, Interpretation::Complete);
    let actions = record
        .actions
        .as_ref()
        .expect("a complete record has actions");
    let deltas: Vec<(Vec<u8>, String, bool)> = actions
        .participants
        .iter()
        .flat_map(|party| {
            party.item_deltas.iter().map(|delta| {
                (
                    party.id.as_bytes().to_vec(),
                    delta.magnitude.to_string(),
                    delta.negative,
                )
            })
        })
        .collect();
    assert_eq!(
        deltas,
        vec![(
            lock_hash(SECP_LOCK_CODE_HASH, receiver).to_vec(),
            "680564733841876926926749214863536422910".to_string(),
            false
        )],
        "the receiver's one token delta, + 2 × u128::MAX"
    );
    // the receiver finds the pending mint by its lock
    assert_eq!(
        snapshot
            .records_for_lock(&lock_hash(SECP_LOCK_CODE_HASH, receiver))
            .len(),
        1
    );
}

/// `WitnessArgs { lock: None, input_type: None, output_type: payload }`, hex.
fn dotcell_records_witness(payload: &[u8]) -> String {
    let total = 16 + 4 + payload.len();
    let mut witness = Vec::with_capacity(total);
    witness.extend_from_slice(&(total as u32).to_le_bytes());
    for _ in 0..3 {
        witness.extend_from_slice(&16u32.to_le_bytes());
    }
    witness.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    witness.extend_from_slice(payload);
    format!("0x{}", hex::encode(witness))
}

/// A `.cell` transfer must read the same in the pool as it does once committed.
///
/// A `.cell` name's ownership lives in the cell's DATA, and the classifier
/// learns the previous owner only from `InputCellView.dotcell`. The mirror
/// holds the node's resolved previous output — data included — so it can fill
/// that field; leaving it empty turns every touch of an existing name into a
/// brand-new `register` with no `owner_from`, which is exactly what a user
/// watching the mempool must not be told.
#[tokio::test]
async fn test_dotcell_transfer_reads_the_same_in_the_pool_as_committed() {
    use ckbadger_indexer::db::{
        build_tx_actions_with_production_detectors, InputCellView, OutputCellView, TxView,
    };
    use ckbadger_indexer::parser::DotCellParser;
    use ckbadger_store::types::ParticipantId;

    // A real `.cell` name carries, at its own output index, the WitnessArgs
    // whose `output_type` is its records payload (here the empty `00 00`,
    // whose blake2b is the records hash the data commits to): the one read
    // reads a name with its records (re-sync round C).
    let records_witness = dotcell_records_witness(&[0, 0]);
    let name_cell = ResolvedCell::new(
        24_000_000_000,
        hex::decode(DOTCELL_ACCOUNT_LOCK_CODE_HASH.trim_start_matches("0x")).unwrap(),
        1,
        Vec::new(),
        Some((
            hex::decode(DOTCELL_ACCOUNT_CODE_HASH.trim_start_matches("0x")).unwrap(),
            1,
            hex::decode(DOTCELL_NAMESPACE_ARGS.trim_start_matches("0x")).unwrap(),
        )),
        hex::decode(DOTCELL_ABUSE_BEFORE.trim_start_matches("0x")).unwrap(),
        ckbadger_indexer::parser::registry::Network::Mainnet,
        Some(&hex::decode(records_witness.trim_start_matches("0x")).unwrap()),
    )
    .unwrap();
    assert!(
        name_cell.protocol_item.is_some(),
        "the real name cell with its records witness reads as a name"
    );
    let funding_cell = ResolvedCell::new(
        8_774_800_000_000,
        hex::decode(SECP_LOCK_CODE_HASH.trim_start_matches("0x")).unwrap(),
        1,
        vec![0xAA; 20],
        None,
        Vec::new(),
        ckbadger_indexer::parser::registry::Network::Mainnet,
        None,
    )
    .unwrap();

    let tx = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .input(&hex32(0xF1), 0)
        .dotcell_output(24_000_000_000, DOTCELL_ABUSE_AFTER)
        .output(8_774_700_000_000, 0xAA)
        .witnesses(vec![records_witness.clone(), "0x".to_string()])
        .build();

    let mut previous_outputs = std::collections::HashMap::new();
    previous_outputs.insert(([0xF0; 32], 0u32), name_cell.clone());
    previous_outputs.insert(([0xF1; 32], 0u32), funding_cell.clone());
    let resolved = resolve_pool_tx(
        &tx,
        &previous_outputs,
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap();
    let zero_block_hash = [0u8; 32];
    let pool_view = resolved
        .tx_view(&zero_block_hash, 1_700_000_000_000, &[])
        .expect("all inputs resolved");
    let pool_actions = build_tx_actions_with_production_detectors(
        &[pool_view],
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap();

    // --- Committed path: the input arrives without data, and the consumed
    // name's prior state comes from the identity entry the indexer read. ---
    let previous_name =
        DotCellParser::parse_name_data(&name_cell.data).expect("the real mainnet name cell");
    let name_out = &resolved.outputs[0];
    let change_out = &resolved.outputs[1];
    let live_view = TxView {
        unread_item_type_scripts: Vec::new(),
        rereads: Vec::new(),
        tx_hash: &resolved.tx_hash,
        block_hash: &zero_block_hash,
        tx_index: 0,
        block_number: 0,
        timestamp: 1_700_000_000_000,
        is_cellbase: false,
        dotbit_action: None,
        inputs: vec![
            InputCellView {
                previous_tx_hash: &[0xF0; 32],
                previous_output_index: 0,
                lock_script_hash: &name_cell.lock_script_hash,
                lock_code_hash: &name_cell.lock_code_hash,
                lock_hash_type: name_cell.lock_hash_type,
                lock_args: &name_cell.lock_args,
                capacity: name_cell.capacity,
                occupied_capacity: name_cell.occupied_capacity,
                type_code_hash: name_cell.type_code_hash.as_deref(),
                type_hash_type: name_cell.type_hash_type,
                type_script_hash: name_cell.type_script_hash.as_deref(),
                type_args: name_cell.type_args.as_deref(),
                udt_amount: None,
                item_id: Some(&previous_name.id),
                dotcell: Some(&previous_name),
                data_size: 0,
                data: &[],
                is_dao_withdraw_request: false,
                dao_compensation: None,
            },
            InputCellView {
                previous_tx_hash: &[0xF1; 32],
                previous_output_index: 0,
                lock_script_hash: &funding_cell.lock_script_hash,
                lock_code_hash: &funding_cell.lock_code_hash,
                lock_hash_type: funding_cell.lock_hash_type,
                lock_args: &funding_cell.lock_args,
                capacity: funding_cell.capacity,
                occupied_capacity: funding_cell.occupied_capacity,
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
        ],
        outputs: vec![
            OutputCellView {
                capacity: name_out.capacity,
                lock_code_hash: &name_out.lock_code_hash,
                lock_hash_type: name_out.lock_hash_type,
                lock_args: &name_out.lock_args,
                lock_script_hash: &name_out.lock_script_hash,
                type_code_hash: name_out.type_code_hash.as_deref(),
                type_hash_type: name_out.type_hash_type,
                type_args: name_out.type_args.as_deref(),
                type_script_hash: name_out.type_script_hash.as_deref(),
                data_hash: &[0u8; 32],
                data_size: name_out.data.len() as i32,
                data: &name_out.data,
                // The live writer's one read of the output gives the same
                // facts as the mirror's.
                item: name_out.protocol_item.as_ref(),
            },
            OutputCellView {
                capacity: change_out.capacity,
                lock_code_hash: &change_out.lock_code_hash,
                lock_hash_type: change_out.lock_hash_type,
                lock_args: &change_out.lock_args,
                lock_script_hash: &change_out.lock_script_hash,
                type_code_hash: None,
                type_hash_type: None,
                type_args: None,
                type_script_hash: None,
                data_hash: &[0u8; 32],
                data_size: 0,
                data: &[],
                item: None,
            },
        ],
    };
    let live_actions = build_tx_actions_with_production_detectors(
        &[live_view],
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap();

    assert_eq!(
        serde_json::to_value(&pool_actions).unwrap(),
        serde_json::to_value(&live_actions).unwrap(),
        "a .cell transfer must interpret identically in the pool and once committed"
    );

    // And it must be a transfer, not a registration: the whole point is that
    // the previous owner is named.
    let dotcell_actions: Vec<_> = pool_actions[0]
        .protocol_actions
        .iter()
        .filter(|action| action.protocol == "dotcell")
        .collect();
    assert_eq!(dotcell_actions.len(), 1, "{dotcell_actions:?}");
    assert_eq!(dotcell_actions[0].action, "transfer");

    let from = pool_actions[0]
        .participants
        .iter()
        .find(|p| p.id == ParticipantId::LockPrefix(DOTCELL_ABUSE_OWNER_BEFORE))
        .expect("the previous owner must be named");
    assert_eq!(
        from.roles,
        ckbadger_store::types::participant_roles::OWNER_FROM
    );
    assert_eq!(from.item_deltas.len(), 1);
    assert!(from.item_deltas[0].negative);

    let to = pool_actions[0]
        .participants
        .iter()
        .find(|p| p.id == ParticipantId::LockPrefix(DOTCELL_ABUSE_OWNER_AFTER))
        .expect("the new owner must be named");
    assert_ne!(
        to.roles & ckbadger_store::types::participant_roles::OWNER_TO,
        0
    );
    assert!(!to.item_deltas[0].negative);
}

/// Lane "protocol drift", U, step 3: a pending transaction that consumes a
/// readable `.cell` name and rewrites it into a first byte the read refuses
/// (0x05; re-pointed by lane "protocol drift", V, from layout 4's 0x04, the
/// testnet case of 2026-11-29, which the read reads now) reads in the pool as it
/// will once committed: the name is not read since (`dotcell:unread`), never
/// recycled. The mirror passes the outputs the read refused as the freeze
/// rule's set, as both sync paths do (before: none, and the classifier read
/// a consumed name with no readable successor as `recycle`).
#[tokio::test]
async fn a_pending_rewrite_into_a_layout_the_read_refuses_is_unread_not_recycle() {
    use ckbadger_indexer::db::build_tx_actions_with_production_detectors;
    let records_witness = dotcell_records_witness(&[0, 0]);
    let name_cell = ResolvedCell::new(
        24_000_000_000,
        hex::decode(DOTCELL_ACCOUNT_LOCK_CODE_HASH.trim_start_matches("0x")).unwrap(),
        1,
        Vec::new(),
        Some((
            hex::decode(DOTCELL_ACCOUNT_CODE_HASH.trim_start_matches("0x")).unwrap(),
            1,
            hex::decode(DOTCELL_NAMESPACE_ARGS.trim_start_matches("0x")).unwrap(),
        )),
        hex::decode(DOTCELL_ABUSE_BEFORE.trim_start_matches("0x")).unwrap(),
        ckbadger_indexer::parser::registry::Network::Mainnet,
        Some(&hex::decode(records_witness.trim_start_matches("0x")).unwrap()),
    )
    .unwrap();
    assert!(name_cell.protocol_item.is_some() && !name_cell.unread_item_protocol);
    let funding_cell = ResolvedCell::new(
        8_774_800_000_000,
        hex::decode(SECP_LOCK_CODE_HASH.trim_start_matches("0x")).unwrap(),
        1,
        vec![0xAA; 20],
        None,
        Vec::new(),
        ckbadger_indexer::parser::registry::Network::Mainnet,
        None,
    )
    .unwrap();
    // The same name, its first byte 0x05: a layout the read does not know.
    let unknown_first_byte = format!("0x05{}", &DOTCELL_ABUSE_BEFORE[4..]);
    let tx = TxBuilder::new(0x02)
        .input(&hex32(0xF0), 0)
        .input(&hex32(0xF1), 0)
        .dotcell_output(24_000_000_000, &unknown_first_byte)
        .output(8_774_700_000_000, 0xAA)
        .witnesses(vec![records_witness, "0x".to_string()])
        .build();
    let mut previous_outputs = std::collections::HashMap::new();
    previous_outputs.insert(([0xF0; 32], 0u32), name_cell);
    previous_outputs.insert(([0xF1; 32], 0u32), funding_cell);
    let resolved = resolve_pool_tx(
        &tx,
        &previous_outputs,
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap();
    assert!(
        resolved.outputs[0].unread_item_protocol && resolved.outputs[0].protocol_item.is_none(),
        "the layout-4 output is one the read refuses"
    );
    let view = resolved
        .tx_view(&[0u8; 32], 1_700_000_000_000, &[])
        .expect("all inputs resolved");
    let passed = view.unread_item_type_scripts.clone();
    let actions = build_tx_actions_with_production_detectors(
        &[view],
        ckbadger_indexer::parser::registry::Network::Mainnet,
    )
    .unwrap();
    let dotcell: Vec<&str> = actions[0]
        .protocol_actions
        .iter()
        .filter(|action| action.protocol == "dotcell")
        .map(|action| action.action.as_str())
        .collect();
    assert_eq!(dotcell, vec!["unread"], "{:?}", actions[0].protocol_actions);
    assert_eq!(
        passed,
        vec![resolved.outputs[0].type_script_hash.as_deref().unwrap()]
    );
}

/// A pool transaction that completes a Nervos DAO withdrawal is interpreted
/// with the EXACT compensation, priced the way live sync prices it: the request
/// cell's capacity and own occupied capacity, `AR_deposit` from the block its
/// data names, `AR_withdraw` from the block that committed the request.
///
/// The numbers are the common DAO test vector
/// `compensation_uses_the_cells_actual_occupied_capacity`: a 300 CKB cell
/// occupying 142 CKB (60-byte lock args + DAO type + 8-byte data), AR
/// 10_000 → 11_000, compensation 15.8 CKB.
#[tokio::test]
async fn test_dao_withdrawal_completion_is_priced_exactly() {
    use ckbadger_indexer::parser::dao::DAO_CODE_HASH;

    let (source, mirror, mut refresher) = setup(100);
    let deposit_block: u64 = 1_000;
    let request_block_hash = [0xB1; 32];
    let dao_field = |ar: u64| {
        let mut dao = [0u8; 32];
        dao[8..16].copy_from_slice(&ar.to_le_bytes());
        dao
    };

    // The phase-1 request transaction, committed in block 2_000.
    let mut request_tx = TxBuilder::new(0xD1).input(&hex32(0xD0), 0).build();
    request_tx.outputs.push(RpcCellOutput {
        capacity: format!("0x{:x}", 300_00000000u64),
        lock: RpcScript {
            code_hash: SECP_LOCK_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: format!("0x{}", hex::encode([0xAA; 60])),
        },
        type_: Some(RpcScript {
            code_hash: DAO_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: "0x".to_string(),
        }),
    });
    request_tx
        .outputs_data
        .push(format!("0x{}", hex::encode(deposit_block.to_le_bytes())));
    source.set_transaction(
        [0xD1; 32],
        PoolTxLookup {
            status: NodeTxStatus::Committed,
            transaction: Some(request_tx),
            block_number: Some(2_000),
            block_hash: Some(request_block_hash),
        },
    );
    source.set_header(NodeHeader {
        number: deposit_block,
        hash: [0xB0; 32],
        dao: dao_field(10_000),
    });
    source.set_header(NodeHeader {
        number: 2_000,
        hash: request_block_hash,
        dao: dao_field(11_000),
    });

    // Phase 2: 300 CKB + 15.8 CKB compensation − 1_000 shannons fee.
    let withdrawal = TxBuilder::new(0x01)
        .input(&hex32(0xD1), 0)
        .output(315_80000000 - 1_000, 0xAA)
        .build();
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction([0x01; 32], lookup(withdrawal, NodeTxStatus::Pending));

    let outcome = refresher.refresh_once().await;
    assert_eq!(outcome.entry_errors, 0, "{outcome:?}");

    let snapshot = mirror.load();
    let record = snapshot.records.get(&[0x01; 32]).expect("tracked");
    assert_eq!(record.interpretation, Interpretation::Complete);
    let actions = record.actions.as_ref().expect("interpreted");
    let completes: Vec<_> = actions
        .protocol_actions
        .iter()
        .filter(|action| action.protocol == "dao" && action.action == "withdraw_complete")
        .collect();
    assert_eq!(completes.len(), 1, "{:?}", actions.protocol_actions);
    let metadata = completes[0].metadata_value().unwrap();
    assert_eq!(metadata["capacity"], 300_00000000i64);
    assert_eq!(metadata["compensation"], 15_80000000i64);
}

/// A withdraw-request cell created by a transaction still in the pool cannot
/// be withdrawn from yet; a transaction claiming to is an entry error with
/// context, never interpreted with a missing or zero compensation.
#[tokio::test]
async fn test_withdrawal_from_an_uncommitted_request_is_an_entry_error() {
    use ckbadger_indexer::parser::dao::DAO_CODE_HASH;

    let (source, mirror, mut refresher) = setup(100);
    let mut request_tx = TxBuilder::new(0xD1).input(&hex32(0xD0), 0).build();
    request_tx.outputs.push(RpcCellOutput {
        capacity: format!("0x{:x}", 300_00000000u64),
        lock: script(SECP_LOCK_CODE_HASH, 0xAA),
        type_: Some(RpcScript {
            code_hash: DAO_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: "0x".to_string(),
        }),
    });
    request_tx
        .outputs_data
        .push(format!("0x{}", hex::encode(1_000u64.to_le_bytes())));
    source.set_transaction([0xD1; 32], lookup(request_tx, NodeTxStatus::Pending));

    let withdrawal = TxBuilder::new(0x01)
        .input(&hex32(0xD1), 0)
        .output(300_00000000, 0xAA)
        .build();
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction([0x01; 32], lookup(withdrawal, NodeTxStatus::Pending));

    let outcome = refresher.refresh_once().await;
    assert_eq!(outcome.entry_errors, 1, "{outcome:?}");
    let snapshot = mirror.load();
    assert!(
        snapshot.status.entry_errors[0]
            .message
            .contains("DAO withdraw-request"),
        "{:?}",
        snapshot.status.entry_errors
    );
    assert!(!snapshot.records.contains_key(&[0x01; 32]));
}

/// Lane X7 (lane B7's case): the mirror reads a Nervos DAO cell's phase by the
/// indexer's one rule (`DaoParser::phase`). A spent Nervos DAO cell whose data
/// is not 8 bytes is in no DAO lifecycle, and the DAO script refuses to spend
/// one, so no node's pool holds such a transaction: an entry error naming the
/// out point and the length (lane B7 refused the cell by its length; the
/// mirror's copy of the rule before it took the cell for an ordinary one).
#[tokio::test]
async fn test_a_spent_dao_cell_of_7_or_9_bytes_is_an_entry_error() {
    use ckbadger_indexer::parser::dao::DAO_CODE_HASH;

    for len in [7usize, 9] {
        let (source, mirror, mut refresher) = setup(100);
        let mut parent = TxBuilder::new(0xD1).input(&hex32(0xD0), 0).build();
        parent.outputs.push(RpcCellOutput {
            capacity: format!("0x{:x}", 300_00000000u64),
            lock: script(SECP_LOCK_CODE_HASH, 0xAA),
            type_: Some(RpcScript {
                code_hash: DAO_CODE_HASH.to_string(),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            }),
        });
        parent
            .outputs_data
            .push(format!("0x{}", hex::encode(vec![0x01u8; len])));
        source.set_transaction(
            [0xD1; 32],
            PoolTxLookup {
                status: NodeTxStatus::Committed,
                transaction: Some(parent),
                block_number: Some(2_000),
                block_hash: Some([0xB1; 32]),
            },
        );

        let spend = TxBuilder::new(0x01)
            .input(&hex32(0xD1), 0)
            .output(300_00000000, 0xAA)
            .build();
        source.set_info(pool_info(1));
        source.set_raw_pool(RawTxPool {
            pending: vec![([0x01; 32], entry(1_700_000_000_000))],
            proposed: vec![],
        });
        source.set_transaction([0x01; 32], lookup(spend, NodeTxStatus::Pending));

        let outcome = refresher.refresh_once().await;
        assert_eq!(outcome.entry_errors, 1, "{len} bytes: {outcome:?}");
        let snapshot = mirror.load();
        let message = &snapshot.status.entry_errors[0].message;
        for named in [
            format!("0x{}, output 0", hex::encode([0xD1u8; 32])),
            format!("{len} bytes"),
        ] {
            assert!(
                message.contains(&named),
                "{len} bytes: {named} in {message}"
            );
        }
        assert!(!snapshot.records.contains_key(&[0x01; 32]));
    }
}

/// Lane X7 (READ-B7 B6's case, lane B7's stopped item 4): a PENDING
/// transaction that creates a Nervos DAO cell of 7 zero bytes (valid on chain:
/// a dev chain's node accepted such cells to its pool and committed them) is
/// LISTED, as main's mirror listed it before lane B7: no entry error, its
/// interpretation complete, the output read as in no DAO lifecycle and given
/// no DAO action. Lane B7 made it an entry error.
#[tokio::test]
async fn test_a_pending_transactions_own_dao_output_of_7_bytes_is_listed_as_neither_phase() {
    use ckbadger_indexer::parser::dao::{DaoPhase, DAO_CODE_HASH};

    let (source, mirror, mut refresher) = setup(100);
    let mut creating = TxBuilder::new(0x01)
        .input(&hex32(0xF0), 0)
        .output(100_00000000, 0xBB)
        .build();
    creating.outputs.push(RpcCellOutput {
        capacity: format!("0x{:x}", 200_00000000u64),
        lock: script(SECP_LOCK_CODE_HASH, 0xAA),
        type_: Some(RpcScript {
            code_hash: DAO_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: "0x".to_string(),
        }),
    });
    creating.outputs_data.push(format!("0x{}", "00".repeat(7)));
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![([0x01; 32], entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction([0xF0; 32], committed_parent(0xF0, 301_00000000, 0xAA));
    source.set_transaction([0x01; 32], lookup(creating, NodeTxStatus::Pending));

    let outcome = refresher.refresh_once().await;
    assert_eq!(outcome.entry_errors, 0, "{outcome:?}");
    let snapshot = mirror.load();
    let record = snapshot.records.get(&[0x01; 32]).expect("listed");
    assert!(!record.interpretation.is_partial());
    assert_eq!(
        record.outputs[1].dao_phase,
        Some(DaoPhase::Unspendable { data_len: 7 })
    );
    assert!(!record.outputs[1].is_dao_withdraw_request());
    assert!(record
        .actions
        .as_ref()
        .unwrap()
        .protocol_actions
        .iter()
        .all(|action| action.protocol != "dao"));
}

/// Lane B7, lane X7: a resolved cell's Nervos DAO phase is read once, by the
/// one rule (`DaoParser::phase`): 8 zero bytes a deposit (no withdrawal
/// request), any other 8 bytes a withdrawing cell naming its deposit's block
/// (a withdrawal request, as before); a cell of another type has none; a
/// Nervos DAO cell of 0, 7 or 9 data bytes is in no DAO lifecycle (no
/// withdrawal request; lane B7 refused it).
#[test]
fn a_resolved_cell_reads_its_dao_phase_by_the_one_rule() {
    use ckbadger_indexer::parser::dao::{DaoPhase, DAO_CODE_HASH};
    let cell = |type_code_hash: &str, data: Vec<u8>| {
        ResolvedCell::new(
            300_00000000,
            hex::decode(SECP_LOCK_CODE_HASH.trim_start_matches("0x")).unwrap(),
            1,
            vec![0xAA; 20],
            Some((
                hex::decode(type_code_hash.trim_start_matches("0x")).unwrap(),
                1,
                vec![],
            )),
            data,
            ckbadger_indexer::parser::registry::Network::Mainnet,
            None,
        )
    };
    let deposit = cell(DAO_CODE_HASH, vec![0u8; 8]).unwrap();
    assert_eq!(deposit.dao_phase, Some(DaoPhase::Deposit));
    assert!(!deposit.is_dao_withdraw_request());
    let request = cell(DAO_CODE_HASH, 1_000u64.to_le_bytes().to_vec()).unwrap();
    assert_eq!(
        request.dao_phase,
        Some(DaoPhase::Withdrawing {
            deposit_block: 1_000
        })
    );
    assert!(request.is_dao_withdraw_request());
    let other = cell(SUDT_CODE_HASH, 1_000u128.to_le_bytes().to_vec()).unwrap();
    assert_eq!(other.dao_phase, None);
    assert!(!other.is_dao_withdraw_request());
    for len in [0usize, 7, 9] {
        let odd = cell(DAO_CODE_HASH, vec![0u8; len]).unwrap();
        assert_eq!(
            odd.dao_phase,
            Some(DaoPhase::Unspendable { data_len: len }),
            "{len} bytes"
        );
        assert!(!odd.is_dao_withdraw_request());
    }
}

/// Pool participants come from the same row derivation committed rows use.
///
/// The mirror used to re-derive `has_input`/`has_output` from its resolved
/// cells; that was a second definition of an `addr_txs` row and could drift
/// from the indexer's. Now it calls `participant_rows::addr_tx_rows`, so a
/// protocol-named party with no cell lands as a `named` row here exactly as it
/// does in the store.
#[test]
fn pool_participants_come_from_the_shared_row_derivation() {
    use ckbadger_indexer::db::ParticipantIo;
    use ckbadger_store::types::{
        participant_roles, ParticipantDelta, ParticipantId, TxActions, TAG_IDENTITY,
    };

    let sender = lock_hash(SECP_LOCK_CODE_HASH, 0xAA);
    let named_prefix = [0x77u8; 20];
    let actions = TxActions {
        tx_hash: vec![0x01; 32],
        block_hash: vec![0u8; 32],
        block_number: 0,
        tx_index: 0,
        timestamp: 0,
        is_cellbase: false,
        protocol_actions: vec![],
        type_calls: vec![],
        lock_calls: vec![],
        recognized_type_codes: vec![],
        participants: vec![
            ParticipantDelta {
                id: ParticipantId::lock(&sender).unwrap(),
                ckb_delta: -10_000_000_000,
                used_delta: 0,
                item_deltas: vec![],
                tags: 0,
                roles: 0,
            },
            ParticipantDelta {
                id: ParticipantId::LockPrefix(named_prefix),
                ckb_delta: 0,
                used_delta: 0,
                item_deltas: vec![],
                tags: TAG_IDENTITY,
                roles: participant_roles::OWNER_TO,
            },
        ],
    };
    let io = vec![
        ParticipantIo {
            has_inputs: true,
            has_outputs: false,
        },
        ParticipantIo {
            has_inputs: false,
            has_outputs: false,
        },
    ];

    let participants = super::mirror::participants_from(&actions, &io).expect("participants");
    assert_eq!(participants.len(), 2);
    assert_eq!(participants[0].id, ParticipantId::lock(&sender).unwrap());
    assert_eq!(participants[0].addr_tx.tx_type_str(), "sent");
    assert_eq!(participants[1].id, ParticipantId::LockPrefix(named_prefix));
    assert_eq!(participants[1].addr_tx.tx_type_str(), "named");
    assert_eq!(participants[1].addr_tx.capacity_change, 0);

    let record = super::snapshot::PoolTxRecord {
        tx_hash: [0x01; 32],
        pool_status: PoolStatus::Pending,
        entry: PoolEntryMeta {
            fee: 1,
            size: 1,
            cycles: 1,
            ancestors_count: 0,
            time_added_to_pool_ms: 0,
        },
        outputs: vec![],
        input_locks: vec![],
        actions: Some(actions),
        participants,
        inputs_count: 1,
        outputs_count: 0,
        semantic_tags: 0,
        is_cellbase: false,
        interpretation: Interpretation::Complete,
        first_seen_ms: 0,
    };

    // The matcher finds a party by either identity.
    let mut named_lock = [0x77u8; 32];
    named_lock[31] = 0x01;
    assert!(record.participant(&sender).is_some());
    assert!(
        record.participant(&named_lock).is_some(),
        "a 20-byte prefix must match any lock hash starting with it"
    );
}

/// Lane X7: `json`, a transaction as a CKB node serves it, as the pool source's type.
fn rpc_transaction(json: &serde_json::Value) -> RpcTransactionView {
    let text = |value: &serde_json::Value| value.as_str().unwrap().to_string();
    let texts = |value: &serde_json::Value| value.as_array().unwrap().iter().map(text).collect();
    let out_point = |value: &serde_json::Value| RpcOutPoint {
        tx_hash: text(&value["tx_hash"]),
        index: text(&value["index"]),
    };
    let script = |value: &serde_json::Value| RpcScript {
        code_hash: text(&value["code_hash"]),
        hash_type: text(&value["hash_type"]),
        args: text(&value["args"]),
    };
    RpcTransactionView {
        hash: text(&json["hash"]),
        version: text(&json["version"]),
        cell_deps: json["cell_deps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|dep| ckb_store_reader::RpcCellDep {
                out_point: out_point(&dep["out_point"]),
                dep_type: text(&dep["dep_type"]),
            })
            .collect(),
        header_deps: texts(&json["header_deps"]),
        inputs: json["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|input| RpcCellInput {
                since: text(&input["since"]),
                previous_output: out_point(&input["previous_output"]),
            })
            .collect(),
        outputs: json["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|output| RpcCellOutput {
                capacity: text(&output["capacity"]),
                lock: script(&output["lock"]),
                type_: (!output["type"].is_null()).then(|| script(&output["type"])),
            })
            .collect(),
        outputs_data: texts(&json["outputs_data"]),
        witnesses: texts(&json["witnesses"]),
    }
}

/// Lane X7: the pending transaction of case 12, recorded from a CKB dev chain
/// (`ckb 0.210.0`) whose node accepted it to its pool: the withdrawal request
/// of a deposit (output 0) and a Nervos DAO-typed output of one zero byte at
/// output 32, which the DAO script passes over (its 32-bit mark is output 0's)
/// and the node's own rule lets through. The mirror LISTS it, as main's mirror
/// listed such a transaction before lane B7: no entry error, its
/// interpretation complete, output 32 read as neither phase (no withdrawal
/// request), and its one Nervos DAO action the request of output 0. Its two
/// parents are the recorded blocks' (the deposits of block 12, the change of
/// block 111).
#[tokio::test]
async fn test_a_pending_transactions_dao_typed_output_of_1_byte_is_listed_as_neither_phase() {
    let chain = ckbadger_indexer::sync::live_test_support::recorded_chain(include_bytes!(
        "../../../indexer/tests/fixtures/x7_dev_chain_0_111.bin"
    ))
    .unwrap();
    let pending: serde_json::Value = serde_json::from_str(include_str!(
        "../../../indexer/tests/fixtures/x7_case12_pending_tx.json"
    ))
    .unwrap();
    let hash32 = |hex: &str| -> [u8; 32] {
        hex::decode(hex.trim_start_matches("0x"))
            .unwrap()
            .try_into()
            .unwrap()
    };
    let (source, mirror, mut refresher) = setup(100);
    for (block, parent) in [
        (
            12usize,
            "0xadbf42fa114321d54f8d1aa0f428d1a0dcf44da22c7af84036fab928bc63474e",
        ),
        (
            111,
            "0xe15ca205bb3b74575ba2bac740da69de22f0856acd7b21fbe5a6fd6840e5068e",
        ),
    ] {
        let tx = chain[block]
            .block
            .transactions
            .iter()
            .find(|tx| tx.hash == parent)
            .unwrap();
        source.set_transaction(
            hash32(parent),
            PoolTxLookup {
                status: NodeTxStatus::Committed,
                transaction: Some(rpc_transaction(&serde_json::to_value(tx).unwrap())),
                block_number: Some(block as i64),
                block_hash: Some(hash32(&chain[block].block.header.hash)),
            },
        );
    }
    let hash = hash32(pending["hash"].as_str().unwrap());
    source.set_info(pool_info(1));
    source.set_raw_pool(RawTxPool {
        pending: vec![(hash, entry(1_700_000_000_000))],
        proposed: vec![],
    });
    source.set_transaction(
        hash,
        lookup(rpc_transaction(&pending), NodeTxStatus::Pending),
    );

    let outcome = refresher.refresh_once().await;
    assert_eq!(outcome.entry_errors, 0, "{outcome:?}");
    let snapshot = mirror.load();
    let record = snapshot.records.get(&hash).expect("case 12 is listed");
    assert!(
        !record.interpretation.is_partial(),
        "{:?}",
        record.interpretation
    );
    assert_eq!(record.outputs.len(), 33);
    assert!(record.outputs[0].is_dao_withdraw_request());
    assert!(!record.outputs[32].is_dao_withdraw_request());
    assert_eq!(
        format!("{:?}", record.outputs[32].dao_phase),
        "Some(Unspendable { data_len: 1 })"
    );
    let dao_actions: Vec<&str> = record
        .actions
        .as_ref()
        .expect("an interpretation")
        .protocol_actions
        .iter()
        .filter(|action| action.protocol == "dao")
        .map(|action| action.action.as_str())
        .collect();
    assert_eq!(dao_actions, ["withdraw_request"]);
}
