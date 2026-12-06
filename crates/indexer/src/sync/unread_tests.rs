//! An item whose successor the read cannot read is not gone (store layout 15,
//! lane "protocol drift", T): the real transaction that made the case, on
//! both sync paths.
//!
//! Testnet tx `0x13a8b53a…e671` (`dotcell_fixtures::T10_EDIT_INTO_LAYOUT_4`)
//! rewrote the `.cell` name `up1127consent` from data layout 3 into layout
//! 4, which the read then refused. Before layout 15 both sync paths recorded
//! the name as recycled: a `dotcell:recycle` action, the identity row not
//! live, its owner index row gone, `-1` for its owner. The chain says none of
//! that.
//!
//! The read knows layout 4 now (lane "protocol drift", V), so the freeze and
//! the way back are driven here by the same transaction with ONE byte changed,
//! stated where it is: its output 0's first byte 0x04 → 0x05, a first byte the
//! read does not know. The real bytes, unchanged, are two `edit_records` of
//! the name (the real-shape tests, `dotcell_real_shapes`).

use std::sync::Arc;

use ckbadger_store::types::{
    AssetAction, IdentityExtra, IdentityStandard, ItemKind, ParticipantId,
    DOTCELL_SENTINEL_COLLECTION,
};
use ckbadger_store::CkbadgerStore;

use crate::parser::registry::Network;
use crate::parser::test_helpers::real_dotcell as fixture;
use crate::rpc::{
    parse_hex_to_bytes, BlockResponseWithCycles, BlockView, CellInput, CellOutput, HeaderView,
    OutPoint, Script, TransactionView,
};

const GENESIS_C: u64 = 3_360_000_000_000_000_000;
const SECONDARY_EPOCH_REWARD: u64 = 61_369_863_013_698;
const AR_BASE: u64 = 10_000_000_000_000_000;
const EPOCH_LENGTH: u64 = 1800;
const SECP_CODE_HASH: &str = "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";
/// 2026-11-28 10:00 UTC+8, before every fixture name's expiry.
pub(super) const T0: u64 = 1_795_831_200_000;
pub(super) const MINUTE: u64 = 60_000;
/// One CKB in shannons.
pub(super) const CKB: u64 = 100_000_000;

fn hex32(bytes: [u8; 32]) -> String {
    format!("0x{}", hex::encode(bytes))
}

fn block_hash(number: u64) -> [u8; 32] {
    let mut hash = [0x5bu8; 32];
    hash[0..8].copy_from_slice(&number.to_le_bytes());
    hash
}

pub(super) fn header(number: u64, timestamp_ms: u64) -> HeaderView {
    let mut dao = [0u8; 32];
    dao[0..8].copy_from_slice(&GENESIS_C.to_le_bytes());
    dao[8..16].copy_from_slice(&(AR_BASE + number * 1_000_000_000).to_le_bytes());
    dao[16..24].copy_from_slice(&10_000_000_000u64.to_le_bytes());
    dao[24..32].copy_from_slice(&100_000_000_000_000u64.to_le_bytes());
    let epoch = (EPOCH_LENGTH << 40) | (number << 24);
    HeaderView {
        version: "0x0".to_string(),
        compact_target: "0x1a08a97e".to_string(),
        timestamp: format!("0x{timestamp_ms:x}"),
        number: format!("0x{number:x}"),
        epoch: format!("0x{epoch:x}"),
        parent_hash: if number == 0 {
            hex32([0; 32])
        } else {
            hex32(block_hash(number - 1))
        },
        transactions_root: hex32([0x22; 32]),
        proposals_hash: hex32([0x33; 32]),
        extra_hash: hex32([0x44; 32]),
        dao: format!("0x{}", hex::encode(dao)),
        nonce: "0x1".to_string(),
        hash: hex32(block_hash(number)),
    }
}

pub(super) fn plain_output(capacity: u64, owner: u8) -> CellOutput {
    CellOutput {
        capacity: format!("0x{capacity:x}"),
        lock: Script {
            code_hash: SECP_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: format!("0x{}", hex::encode([owner; 20])),
        },
        type_: None,
    }
}

pub(super) fn cellbase(number: u64, outputs: Vec<CellOutput>) -> TransactionView {
    let mut hash = [0xc0u8; 32];
    hash[0..8].copy_from_slice(&number.to_le_bytes());
    let outputs_data = vec!["0x".to_string(); outputs.len()];
    TransactionView {
        hash: hex32(hash),
        version: "0x0".to_string(),
        cell_deps: vec![],
        header_deps: vec![],
        inputs: vec![CellInput {
            since: format!("0x{number:x}"),
            previous_output: OutPoint {
                tx_hash: hex32([0; 32]),
                index: "0xffffffff".to_string(),
            },
        }],
        outputs,
        outputs_data,
        witnesses: vec![crate::sync::TEST_CELLBASE_WITNESS.to_string()],
    }
}

pub(super) fn input(tx_hash: &str, index: u32) -> CellInput {
    CellInput {
        since: "0x0".to_string(),
        previous_output: OutPoint {
            tx_hash: tx_hash.to_string(),
            index: format!("0x{index:x}"),
        },
    }
}

fn block(number: u64, txs: Vec<TransactionView>) -> BlockResponseWithCycles {
    let mut transactions = vec![cellbase(
        number,
        if number == 0 {
            // The genesis cellbase funds the two transactions whose outputs
            // the real one spends.
            vec![
                plain_output(1_000_000 * CKB, 0x01),
                plain_output(1_000_000 * CKB, 0x02),
            ]
        } else {
            vec![plain_output(1_000 * CKB, 0xc0)]
        },
    )];
    transactions.extend(txs);
    BlockResponseWithCycles {
        block: BlockView {
            header: header(number, T0 + number * 10 * MINUTE),
            uncles: vec![],
            transactions,
            proposals: vec![],
        },
        cycles: None,
    }
}

fn genesis_cellbase_hash() -> String {
    cellbase(0, vec![]).hash
}

/// T10 with ONE byte changed (lane "protocol drift", V): output 0's first
/// byte, the name in layout 4 (0x04), becomes 0x05, a first byte the read
/// does not know, so the read refuses that cell (reason: its first byte) and
/// the name freezes as it did when the read knew layout 3 alone. Every other
/// byte is the transaction's own, and its hash stays.
pub(crate) fn t10_with_an_unknown_first_byte() -> TransactionView {
    let mut tx = fixture::T10_EDIT_INTO_LAYOUT_4.transaction();
    assert!(
        tx.outputs_data[0].starts_with("0x04"),
        "T10's output 0 is the name in layout 4"
    );
    tx.outputs_data[0] = format!("0x05{}", &tx.outputs_data[0][4..]);
    tx
}

/// The chain of the real case: block 1 creates the name `up1127consent` in
/// layout 3 at the out point the real transaction spends (output 1 of
/// `0x4318938d…`, with that transaction's witness 1, which carries its
/// records); block 2 creates the plain cell it spends (output 2 of
/// `0x5465972d…`); block 3 is the transaction (`third`: the real one, or T10
/// with its output's first byte changed). The first two carry the real
/// transactions' hashes, the cells the real transaction spends, and inputs
/// from the genesis funding (the seams take a transaction's hash as given).
fn real_case_chain(third: TransactionView) -> Vec<BlockResponseWithCycles> {
    let tx = &fixture::T10_EDIT_INTO_LAYOUT_4;
    let (name_creator, name_index) = tx.input_outpoints[0];
    let (plain_creator, plain_index) = tx.input_outpoints[1];
    assert_eq!((name_index, plain_index), (1, 2));
    let create_name = TransactionView {
        hash: name_creator.to_string(),
        version: "0x0".to_string(),
        cell_deps: vec![],
        header_deps: vec![],
        inputs: vec![input(&genesis_cellbase_hash(), 0)],
        outputs: vec![plain_output(500_000 * CKB, 0x11), tx.inputs[0].output()],
        outputs_data: vec!["0x".to_string(), tx.inputs[0].data.to_string()],
        witnesses: vec![
            "0x".to_string(),
            fixture::T10_INPUT0_CREATION_WITNESS.to_string(),
        ],
    };
    let create_plain = TransactionView {
        hash: plain_creator.to_string(),
        version: "0x0".to_string(),
        cell_deps: vec![],
        header_deps: vec![],
        inputs: vec![input(&genesis_cellbase_hash(), 1)],
        outputs: vec![
            plain_output(100 * CKB, 0x12),
            plain_output(100 * CKB, 0x13),
            tx.inputs[1].output(),
        ],
        outputs_data: vec!["0x".to_string(); 3],
        witnesses: vec!["0x".to_string()],
    };
    vec![
        block(0, vec![]),
        block(1, vec![create_name]),
        block(2, vec![create_plain]),
        block(3, vec![third]),
    ]
}

pub(super) struct Stores {
    pub(super) domain: Arc<CkbadgerStore>,
    _append: Arc<CkbadgerStore>,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

fn open_stores() -> Stores {
    let domain_dir = tempfile::tempdir().unwrap();
    let append_dir = tempfile::tempdir().unwrap();
    let domain = Arc::new(CkbadgerStore::open_domain(domain_dir.path()).unwrap());
    let append = Arc::new(CkbadgerStore::open_append_only(append_dir.path()).unwrap());
    domain
        .set_genesis_baseline(&ckbadger_store::GenesisBaseline {
            total_issuance: i128::from(GENESIS_C),
            burnt: 0,
            virtual_occupied: 0,
        })
        .unwrap();
    domain
        .set_secondary_epoch_reward(SECONDARY_EPOCH_REWARD)
        .unwrap();
    Stores {
        domain,
        _append: append,
        _dirs: (domain_dir, append_dir),
    }
}

/// The chain as the bulk sync builds it on testnet.
pub(super) fn bulk_store(chain: &[BlockResponseWithCycles]) -> Stores {
    let stores = open_stores();
    crate::sync::bulk_build_into_stores_on_network_for_test(
        &stores.domain,
        &stores._append,
        chain,
        Network::Testnet,
    )
    .unwrap_or_else(|error| panic!("the bulk sync stopped: {error:#}"));
    stores
}

/// The chain as the live path writes it on testnet, a block a batch.
pub(super) async fn live_store(chain: &[BlockResponseWithCycles]) -> Stores {
    let stores = open_stores();
    stores.domain.enforce_journal_discipline();
    let indexer = crate::sync::live_test_support::indexer_with_stores(
        stores.domain.clone(),
        stores._append.clone(),
        "testnet",
        -1,
        None,
    );
    for block in chain {
        crate::sync::live_test_support::write_live_batch(&indexer, vec![block.clone()])
            .await
            .unwrap_or_else(|error| panic!("the live path stopped: {error:#}"));
    }
    stores
}

fn up1127consent_id() -> [u8; 20] {
    ckbadger_store::types::derive_dotcell_id("up1127consent")
}

/// The name's owner in layout 3: the 20-byte owner of T10's input 0.
fn up1127consent_owner20() -> [u8; 20] {
    let data = parse_hex_to_bytes(fixture::T10_EDIT_INTO_LAYOUT_4.inputs[0].data);
    data[58..78].try_into().unwrap()
}

/// The name's owner in layout 4: the whole lock hash of T11's output 0.
fn up1127consent_owner32() -> [u8; 32] {
    let data = parse_hex_to_bytes(fixture::T11_EDIT_AFTER_LAYOUT_4.outputs[0].data);
    data[58..90].try_into().unwrap()
}

/// What the store says the real transaction did to `up1127consent`.
fn assert_the_name_is_not_recorded_as_gone(path: &str, store: &CkbadgerStore) {
    let tx = &fixture::T10_EDIT_INTO_LAYOUT_4;
    let id = up1127consent_id();
    let owner20 = up1127consent_owner20();
    let tx_hash = parse_hex_to_bytes(tx.tx_hash);

    // Layer 3: no recycle.
    let (block, tx_index) = store
        .get_tx_location(&tx_hash)
        .unwrap()
        .expect("the real transaction is indexed");
    let actions = store
        .get_tx_actions(block, tx_index, &tx_hash)
        .unwrap()
        .expect("its activity row");
    let dotcell_actions: Vec<&str> = actions
        .protocol_actions
        .iter()
        .filter(|action| action.protocol == "dotcell")
        .map(|action| action.action.as_str())
        .collect();
    assert!(
        !dotcell_actions.contains(&"recycle"),
        "{path}: the name is recorded as recycled: {dotcell_actions:?}"
    );
    // Layer 2: nobody lost the name.
    for participant in &actions.participants {
        for delta in &participant.item_deltas {
            assert!(
                !(delta.negative
                    && delta.kind == ItemKind::Identity(IdentityStandard::DotCell)
                    && delta.item_id == id),
                "{path}: {:?} recorded as losing up1127consent",
                participant.id
            );
        }
    }
    assert!(
        !actions.participants.iter().any(|participant| participant.id
            == ParticipantId::LockPrefix(owner20)
            && participant
                .item_deltas
                .iter()
                .any(|delta| delta.item_id == id)),
        "{path}: the owner's position in the name moved"
    );

    // The item row: live, and its owner as before.
    let row = store
        .get_identity(IdentityStandard::DotCell, &id)
        .unwrap()
        .expect("the name's row");
    assert!(row.is_live, "{path}: the name's row is not live");
    match &row.extra {
        IdentityExtra::DotCell { owner, .. } => {
            assert_eq!(
                *owner,
                ParticipantId::LockPrefix(owner20),
                "{path}: the owner changed"
            )
        }
        other => panic!("{path}: {other:?}"),
    }
    // The owner index and the owner's count.
    assert!(
        store
            .list_dotcell_names_by_owner20(&owner20, None, 10)
            .unwrap()
            .contains(&id),
        "{path}: the owner index lost the name"
    );
    assert_eq!(
        store
            .get_dotcell_owner20_count(&DOTCELL_SENTINEL_COLLECTION, &owner20)
            .unwrap(),
        1,
        "{path}: the owner's count of names"
    );
    // The row carries the unread mark: the transaction (block 3, position
    // 1) and the frozen cell's capacity and occupied capacity (8 + a 33-byte
    // lock + a 53-byte type script + 111 bytes of data).
    assert_eq!(
        row.unread.map(|mark| (
            mark.block_number,
            mark.tx_index,
            mark.capacity,
            mark.occupied_capacity
        )),
        Some((3, 1, 0x59682f000, 205 * CKB)),
        "{path}: the unread mark"
    );
    // The new cell is an ordinary cell whose marker names the protocol and
    // the reason: a `.cell` name whose first byte (0x05) is no layout the
    // read knows.
    assert_eq!(
        store.get_unreadable_protocol_outpoint(&tx_hash, 0).unwrap(),
        Some(ckbadger_store::UnreadableProtocolMarker {
            protocol: ckbadger_store::unread::protocol_code::DOTCELL_NAME,
            reason: ckbadger_store::unread::reason_code::DOTCELL_UNSUPPORTED_LAYOUT,
            detail: 0x05,
        }),
        "{path}: the marker"
    );
    assert_eq!(
        dotcell_actions,
        vec![crate::db::writer::dotcell_detector::DOTCELL_UNREAD_ACTION],
        "{path}: the transaction's one .cell action says the name passed out of the read"
    );
    // The collection: both names still live, and its feed holds no recycle.
    let agg = store
        .get_identity_collection_aggregate(&DOTCELL_SENTINEL_COLLECTION)
        .unwrap()
        .expect("the .cell collection aggregate");
    assert_eq!(agg.live_count, 1, "{path}: the collection's live names");
    assert_eq!(agg.unread_count, 1, "{path}: the collection's unread names");
    for (_, _, entry) in store
        .list_identity_collection_activities(&DOTCELL_SENTINEL_COLLECTION, 10, None, None)
        .unwrap()
    {
        assert!(
            !entry.actions.contains(&AssetAction::Recycle),
            "{path}: the .cell feed holds a recycle: {:?}",
            entry.actions
        );
    }
}

/// T-0: the real transaction, on both sync paths. Red on store layout 14
/// (both paths recorded `dotcell:recycle`, the row not live, the owner
/// index row gone, `-1` for the owner). Re-pointed (lane "protocol drift",
/// V; it was `the_real_edit_into_layout_4_leaves_the_name_held_on_both_sync_paths`):
/// the read knows layout 4 now, so the successor the read cannot read is T10's
/// output 0 with its first byte changed to 0x05 ([`t10_with_an_unknown_first_byte`]);
/// every assertion stands, the marker's detail is that byte.
#[tokio::test]
async fn an_edit_into_a_first_byte_the_read_does_not_know_leaves_the_name_held_on_both_sync_paths()
{
    let _guard = crate::db::writer::activities::test_detector_override::without_extra_detectors();
    let chain = real_case_chain(t10_with_an_unknown_first_byte());
    // The read refuses the new cell for its first byte, and reads the spent
    // one.
    let output = &chain[3].block.transactions[1].outputs_data[0];
    assert_eq!(parse_hex_to_bytes(output)[0], 0x05);
    let bulk = bulk_store(&chain);
    assert_the_name_is_not_recorded_as_gone("bulk", &bulk.domain);
    let live = live_store(&chain).await;
    assert_the_name_is_not_recorded_as_gone("live", &live.domain);
}

/// T, step 5, the real shape: T10 (its output's first byte changed to 0x05,
/// [`t10_with_an_unknown_first_byte`]) froze `up1127consent`; the next real
/// transaction of the name, T11 (`dotcell_fixtures::T11_EDIT_AFTER_LAYOUT_4`,
/// its REAL bytes: its output 0 is the name in layout 4, which the read
/// reads), spends that unreadable cell and is an `edit_records` of the frozen
/// name (its records hash changed, its owner did not), on both sync paths:
/// no register, no recycle, no unread, nobody gains or loses the name, the
/// row live and held by the same owner (now stored whole, layout 4's
/// width), its mark cleared, the collection's unread count back to 0.
/// Re-pointed (lane "protocol drift", V): T11 took one synthetic step (its
/// output re-encoded in layout 3) while the read knew layout 3 alone; it
/// takes none now, and the freeze it reads back from is T10's with one byte
/// changed.
#[tokio::test]
async fn the_real_way_back_of_up1127consent_is_an_edit_not_a_register() {
    let _guard = crate::db::writer::activities::test_detector_override::without_extra_detectors();
    let mut chain = real_case_chain(t10_with_an_unknown_first_byte());
    chain.push(block(
        4,
        vec![fixture::T11_EDIT_AFTER_LAYOUT_4.transaction()],
    ));
    let tx_hash = parse_hex_to_bytes(fixture::T11_EDIT_AFTER_LAYOUT_4.tx_hash);
    let id = up1127consent_id();
    let owner20 = up1127consent_owner20();
    let owner32 = up1127consent_owner32();
    for (path, stores) in [
        ("bulk", bulk_store(&chain)),
        ("live", live_store(&chain).await),
    ] {
        let store = &stores.domain;
        let (block, tx_index) = store
            .get_tx_location(&tx_hash)
            .unwrap()
            .expect("T11 is indexed");
        let actions = store
            .get_tx_actions(block, tx_index, &tx_hash)
            .unwrap()
            .expect("its activity row");
        let dotcell_actions: Vec<&str> = actions
            .protocol_actions
            .iter()
            .filter(|action| action.protocol == "dotcell")
            .map(|action| action.action.as_str())
            .collect();
        assert_eq!(
            dotcell_actions,
            vec!["edit_records"],
            "{path}: the name read again is an edit of the frozen name"
        );
        assert!(
            actions.participants.iter().all(|participant| participant
                .item_deltas
                .iter()
                .all(|delta| delta.item_id != id)),
            "{path}: nobody gains or loses the name: {:?}",
            actions.participants
        );
        let row = store
            .get_identity(IdentityStandard::DotCell, &id)
            .unwrap()
            .expect("the name's row");
        assert!(row.is_live, "{path}: the name's row is live");
        assert_eq!(row.unread, None, "{path}: the unread mark is cleared");
        match &row.extra {
            IdentityExtra::DotCell { owner, .. } => {
                assert_eq!(*owner, ParticipantId::Lock(owner32), "{path}: the owner");
                assert!(
                    owner.is_same_party(&ParticipantId::LockPrefix(owner20)),
                    "{path}: the same owner as the frozen layout 3 name's"
                );
            }
            other => panic!("{path}: {other:?}"),
        }
        assert_eq!(
            store
                .get_dotcell_owner20_count(&DOTCELL_SENTINEL_COLLECTION, &owner20)
                .unwrap(),
            1,
            "{path}: the owner holds the one name"
        );
        let agg = store
            .get_identity_collection_aggregate(&DOTCELL_SENTINEL_COLLECTION)
            .unwrap()
            .expect("the .cell collection aggregate");
        assert_eq!(agg.live_count, 1, "{path}: the collection's live names");
        assert_eq!(agg.unread_count, 0, "{path}: no name unread");
        // The feed: the registration at block 1, the name passing out of
        // the read at block 3 (an update) and its edit at block 4 (an
        // update); no recycle, no second registration.
        let feed: Vec<(i64, Vec<AssetAction>)> = store
            .list_identity_collection_activities(&DOTCELL_SENTINEL_COLLECTION, 10, None, None)
            .unwrap()
            .into_iter()
            .map(|(block, _, entry)| (block, entry.actions))
            .collect();
        assert_eq!(
            feed,
            vec![
                (4, vec![AssetAction::Update]),
                (3, vec![AssetAction::Update]),
                (1, vec![AssetAction::Mint]),
            ],
            "{path}: the .cell feed"
        );
    }
}
