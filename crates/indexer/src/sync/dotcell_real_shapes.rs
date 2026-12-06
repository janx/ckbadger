//! The real shapes of `.cell` data layouts 3 and 4 (store layout 15, lane
//! "protocol drift", V): one real testnet transaction for each row of the
//! review's `facts/V4-FACTS.md` section 3 that names an example, and the layout
//! 4 Sale Lock listing, cancel and buy of its section 5
//! (`dotcell_fixtures::T10` … `T33`), each read by both sync paths: its
//! `dotcell` actions and their changes, who gains and who loses a name, and
//! the name's row after it (the first byte as the chain has it, the owner at
//! the width its layout stores). The two paths' `.cell` rows are compared
//! whole.

use std::collections::BTreeMap;

use ckbadger_store::types::{IdentityExtra, IdentityStandard, ParticipantId};
use ckbadger_store::CkbadgerStore;

use crate::parser::dotcell_fixtures::{self as fixture, TxFixture};
use crate::rpc::{parse_hex_to_bytes, BlockResponseWithCycles, BlockView, TransactionView};

use super::unread_tests::{
    bulk_store, cellbase, header, input, live_store, plain_output, CKB, MINUTE, T0,
};

/// One real transaction and, per input, the witness at the input's index in
/// its creating transaction when the input is a name cell (its records).
#[derive(Clone, Copy)]
struct Real {
    tx: &'static TxFixture,
    creation_witnesses: &'static [Option<&'static str>],
}

macro_rules! real {
    ($tx:ident, $witnesses:ident) => {
        Real {
            tx: &fixture::$tx,
            creation_witnesses: fixture::$witnesses,
        }
    };
}

/// T10 and T11 carry their name inputs' creation witnesses as constants of
/// their own (T11's input 0 is T10's output 0, whose records are T10's
/// witness 0).
const T10_CREATION: &[Option<&str>] = &[Some(fixture::T10_INPUT0_CREATION_WITNESS), None];
const T11_CREATION: &[Option<&str>] = &[Some(fixture::T10_EDIT_INTO_LAYOUT_4.witnesses[0]), None];

/// The chain of `sequence`, real transactions in order: block 0 funds one
/// creator per transaction whose outputs the sequence spends and does not
/// create itself; block 1 holds those creators, each under the real
/// transaction's hash and with, at the real output indices, the cells the
/// sequence spends (a name cell with its creation witness), a plain cell at
/// every other index; blocks 2 … hold the sequence, one a block. The seams
/// take a transaction's hash as given, as the chain gave it.
fn real_chain(sequence: &[Real]) -> Vec<BlockResponseWithCycles> {
    let made_here: Vec<&str> = sequence.iter().map(|real| real.tx.tx_hash).collect();
    // creator hash → output index → (cell, data, creation witness)
    #[allow(clippy::type_complexity)]
    let mut creators: BTreeMap<
        &str,
        BTreeMap<u32, (crate::rpc::CellOutput, &str, Option<&str>)>,
    > = BTreeMap::new();
    for real in sequence {
        for (i, (hash, index)) in real.tx.input_outpoints.iter().enumerate() {
            if made_here.contains(hash) {
                continue;
            }
            let cell = &real.tx.inputs[i];
            creators.entry(hash).or_default().insert(
                *index,
                (cell.output(), cell.data, real.creation_witnesses[i]),
            );
        }
    }
    let genesis_outputs = vec![plain_output(10_000_000 * CKB, 0x01); creators.len()];
    let genesis_hash = cellbase(0, genesis_outputs.clone()).hash;
    let mut creator_txs = Vec::new();
    for (k, (hash, outputs)) in creators.iter().enumerate() {
        let last = *outputs
            .keys()
            .last()
            .expect("a creator creates a spent cell");
        let mut tx_outputs = Vec::new();
        let mut outputs_data = Vec::new();
        let mut witnesses = Vec::new();
        for index in 0..=last {
            match outputs.get(&index) {
                Some((cell, data, witness)) => {
                    tx_outputs.push(cell.clone());
                    outputs_data.push(data.to_string());
                    witnesses.push(witness.unwrap_or("0x").to_string());
                }
                None => {
                    tx_outputs.push(plain_output(100 * CKB, 0xee));
                    outputs_data.push("0x".to_string());
                    witnesses.push("0x".to_string());
                }
            }
        }
        creator_txs.push(TransactionView {
            hash: hash.to_string(),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs: vec![input(&genesis_hash, k as u32)],
            outputs: tx_outputs,
            outputs_data,
            witnesses,
        });
    }
    let block = |number: u64, txs: Vec<TransactionView>, outputs| {
        let mut transactions = vec![cellbase(number, outputs)];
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
    };
    let mut chain = vec![
        block(0, vec![], genesis_outputs),
        block(1, creator_txs, vec![plain_output(1_000 * CKB, 0xc0)]),
    ];
    for (offset, real) in sequence.iter().enumerate() {
        chain.push(block(
            2 + offset as u64,
            vec![real.tx.transaction()],
            vec![plain_output(1_000 * CKB, 0xc0)],
        ));
    }
    chain
}

fn whole(hex: &str) -> [u8; 32] {
    parse_hex_to_bytes(hex).try_into().expect("32 bytes")
}

fn lock(hex: &str) -> ParticipantId {
    ParticipantId::Lock(whole(hex))
}

fn prefix(hex: &str) -> ParticipantId {
    ParticipantId::LockPrefix(parse_hex_to_bytes(hex).try_into().expect("20 bytes"))
}

const LOCK_58E6: &str = "0x58e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc42";
const LOCK_9D60: &str = "0x9d602bfc26415da790c79526703cbbc1e9267cbe4be38f8f98b769ad0a90e1a1";
const LOCK_4E81: &str = "0x4e813aeb336972e900d0891e08a7bde68cbd7b6007f90156a9d3e12888286ffd";
const LOCK_CB73: &str = "0xcb736f437a28b77ecb038cc147c2171ed83fc3719203b71e81a93a49ec4ee60d";
const LOCK_AE88: &str = "0xae8808dce50b40efd0386440adbd8707dc32504d3db1e1726ebb6e3e743b6c38";
const LOCK_F1AD: &str = "0xf1ad7e94ec1030a0d4ed80c6afd29322bd81e6288113e2954a6254cbd8bc0b53";

/// What one real transaction must be on both paths.
struct Expected {
    /// The `dotcell` actions and their changes, in order.
    actions: Vec<(&'static str, Vec<&'static str>)>,
    /// Who gains (`false`) and loses (`true`) which name.
    moves: Vec<(ParticipantId, &'static str, bool)>,
    /// A name's row after: its first byte and its owner.
    rows: Vec<(&'static str, u8, ParticipantId)>,
}

fn dotcell_actions(store: &CkbadgerStore, tx_hash: &str) -> Vec<(String, Vec<String>)> {
    let hash = parse_hex_to_bytes(tx_hash);
    let (block, tx_index) = store
        .get_tx_location(&hash)
        .unwrap()
        .unwrap_or_else(|| panic!("{tx_hash} is indexed"));
    store
        .get_tx_actions(block, tx_index, &hash)
        .unwrap()
        .expect("its activity row")
        .protocol_actions
        .iter()
        .filter(|action| action.protocol == "dotcell")
        .map(|action| {
            let changes = action.metadata_value().unwrap()["changes"]
                .as_array()
                .expect("changes")
                .iter()
                .map(|change| change.as_str().unwrap().to_string())
                .collect();
            (action.action.clone(), changes)
        })
        .collect()
}

fn name_moves(
    store: &CkbadgerStore,
    tx_hash: &str,
    labels: &[&'static str],
) -> Vec<(ParticipantId, &'static str, bool)> {
    let hash = parse_hex_to_bytes(tx_hash);
    let (block, tx_index) = store.get_tx_location(&hash).unwrap().unwrap();
    let actions = store
        .get_tx_actions(block, tx_index, &hash)
        .unwrap()
        .expect("its activity row");
    let mut moves = Vec::new();
    for participant in &actions.participants {
        for delta in &participant.item_deltas {
            if let Some(label) = labels.iter().find(|label| {
                crate::parser::DotCellParser::derive_id(label).as_slice() == delta.item_id
            }) {
                moves.push((participant.id, *label, delta.negative));
            }
        }
    }
    moves.sort();
    moves
}

/// One real transaction's actions and moves, and, when it is the last of its
/// chain (`rows`), the rows it leaves.
fn assert_real(path: &str, store: &CkbadgerStore, tx: &TxFixture, expected: &Expected, rows: bool) {
    let actions: Vec<(String, Vec<String>)> = expected
        .actions
        .iter()
        .map(|(a, c)| (a.to_string(), c.iter().map(|c| c.to_string()).collect()))
        .collect();
    assert_eq!(
        dotcell_actions(store, tx.tx_hash),
        actions,
        "{path}: {}: actions",
        tx.label
    );
    let labels: Vec<&'static str> = expected
        .moves
        .iter()
        .map(|(_, label, _)| *label)
        .chain(expected.rows.iter().map(|(label, _, _)| *label))
        .collect();
    let mut moves = expected.moves.clone();
    moves.sort();
    assert_eq!(
        name_moves(store, tx.tx_hash, &labels),
        moves,
        "{path}: {}: who gains and loses a name",
        tx.label
    );
    for (label, first_byte, owner) in expected.rows.iter().filter(|_| rows) {
        let id = crate::parser::DotCellParser::derive_id(label);
        let row = store
            .get_identity(IdentityStandard::DotCell, &id)
            .unwrap()
            .unwrap_or_else(|| panic!("{path}: {}: {label}'s row", tx.label));
        assert!(row.is_live, "{path}: {}: {label} is live", tx.label);
        assert_eq!(row.unread, None, "{path}: {}: {label} is read", tx.label);
        match &row.extra {
            IdentityExtra::DotCell {
                first_byte: stored,
                owner: stored_owner,
                ..
            } => {
                assert_eq!(
                    *stored, *first_byte,
                    "{path}: {}: {label}'s first byte",
                    tx.label
                );
                assert_eq!(stored_owner, owner, "{path}: {}: {label}'s owner", tx.label);
                assert_eq!(
                    row.owner_lock_hash,
                    match owner {
                        ParticipantId::Lock(hash) => Some(hash.to_vec()),
                        ParticipantId::LockPrefix(_) => None,
                    },
                    "{path}: {}: {label}'s owner_lock_hash",
                    tx.label
                );
            }
            other => panic!("{path}: {other:?}"),
        }
    }
}

async fn check(sequence: &[Real], expected: &[Expected]) {
    let _guard = crate::db::writer::activities::test_detector_override::without_extra_detectors();
    let chain = real_chain(sequence);
    let bulk = bulk_store(&chain);
    let live = live_store(&chain).await;
    for (step, (real, expected)) in sequence.iter().zip(expected).enumerate() {
        let last = step + 1 == sequence.len();
        assert_real("bulk", &bulk.domain, real.tx, expected, last);
        assert_real("live", &live.domain, real.tx, expected, last);
    }
    let bulk_rows = crate::sync::bulk_build::collect_dotcell_artifacts(&bulk.domain).unwrap();
    let live_rows = crate::sync::bulk_build::collect_dotcell_artifacts(&live.domain).unwrap();
    assert_eq!(
        bulk_rows.identity_data, live_rows.identity_data,
        "identity rows"
    );
    assert_eq!(
        bulk_rows.identity_agg, live_rows.identity_agg,
        "the .cell aggregate"
    );
    assert_eq!(
        bulk_rows.stats_identity, live_rows.stats_identity,
        "holder counts"
    );
    assert_eq!(
        bulk_rows.name_by_owner, live_rows.name_by_owner,
        "the owner index"
    );
    assert_eq!(
        bulk_rows.collection_activities, live_rows.collection_activities,
        "the .cell collection feed"
    );
}

fn edit(
    changes: Vec<&'static str>,
    label: &'static str,
    first_byte: u8,
    owner: ParticipantId,
) -> Expected {
    Expected {
        actions: vec![("edit_records", changes)],
        moves: vec![],
        rows: vec![(label, first_byte, owner)],
    }
}

/// The incident and its next transaction, real, chained: `up1127consent`
/// rewritten from layout 3 into layout 4 by its owner is an `edit_records`
/// with a layout change and the same owner, nobody gains or loses it and
/// nothing freezes; the next real transaction is another `edit_records`.
#[tokio::test]
async fn the_incident_and_its_next_transaction_are_two_edits_on_both_sync_paths() {
    check(
        &[
            Real {
                tx: &fixture::T10_EDIT_INTO_LAYOUT_4,
                creation_witnesses: T10_CREATION,
            },
            Real {
                tx: &fixture::T11_EDIT_AFTER_LAYOUT_4,
                creation_witnesses: T11_CREATION,
            },
        ],
        &[
            edit(
                vec!["records", "layout"],
                "up1127consent",
                0x04,
                lock(LOCK_58E6),
            ),
            edit(vec!["records"], "up1127consent", 0x04, lock(LOCK_58E6)),
        ],
    )
    .await;
}

/// The real way back that exists on testnet (`v3-first-name`: frozen at
/// block 23,217,233 by the build that read layout 3 alone, read again at
/// 23,217,236): with the read that knows the first byte's high bit, neither
/// transaction freezes or reads back anything. The first (0x03 → 0x83, by the
/// manager alone) is an `edit_records`, the second (0x83 → 0x03) a `renew`.
#[tokio::test]
async fn v3_first_names_freeze_and_way_back_are_an_edit_and_a_renew_on_both_sync_paths() {
    let owner = prefix("0xd5026c2c742a379b0c422271a4e1f59b211a6c31");
    check(
        &[
            real!(
                T22_EDIT_RECORDS_BY_MANAGER_03_TO_83,
                T22_EDIT_RECORDS_BY_MANAGER_03_TO_83_INPUT_CREATION_WITNESSES
            ),
            real!(
                T19_RENEW_83_TO_03,
                T19_RENEW_83_TO_03_INPUT_CREATION_WITNESSES
            ),
        ],
        &[
            edit(vec!["records", "high_bit"], "v3-first-name", 0x83, owner),
            Expected {
                actions: vec![("renew", vec!["expiry", "high_bit"])],
                moves: vec![],
                rows: vec![("v3-first-name", 0x03, owner)],
            },
        ],
    )
    .await;
}

/// Every other real shape, one transaction a chain.
#[tokio::test]
async fn every_real_layout_shape_reads_alike_on_both_sync_paths() {
    let cases: Vec<(Real, Expected)> = vec![
        (
            real!(
                T12_REGISTER_NEW_03,
                T12_REGISTER_NEW_03_INPUT_CREATION_WITNESSES
            ),
            Expected {
                actions: vec![("register", vec!["created"])],
                // The new name's owner is named by its prefix, and the lock
                // it begins holds cells here: that holder, by its whole hash.
                moves: vec![(lock(LOCK_58E6), "up1127consent", false)],
                rows: vec![
                    (
                        "up1127consent",
                        0x03,
                        prefix("0x58e6c6f873af57732daae458be3c56c2c847b141"),
                    ),
                    (
                        "cartaoprova3695",
                        0x03,
                        prefix("0xddf31f6ebabf83b3e83a2f5c02067bdb74e03445"),
                    ),
                ],
            },
        ),
        (
            real!(
                T13_REGISTER_NEW_04,
                T13_REGISTER_NEW_04_INPUT_CREATION_WITNESSES
            ),
            Expected {
                actions: vec![("register", vec!["created"])],
                moves: vec![(lock(LOCK_58E6), "v4ctl1128a", false)],
                rows: vec![
                    ("v4ctl1128a", 0x04, lock(LOCK_58E6)),
                    (
                        "spentchange8f5a1d6f",
                        0x03,
                        prefix("0x58e6c6f873af57732daae458be3c56c2c847b141"),
                    ),
                ],
            },
        ),
        (
            real!(
                T14_REGISTER_RELINK_04_TO_04,
                T14_REGISTER_RELINK_04_TO_04_INPUT_CREATION_WITNESSES
            ),
            Expected {
                actions: vec![("register_subname", vec!["created"])],
                moves: vec![(lock(LOCK_58E6), "shop.p23qq6hn", false)],
                rows: vec![
                    ("shop.p23qq6hn", 0x04, lock(LOCK_58E6)),
                    ("p23qq6hn", 0x04, lock(LOCK_58E6)),
                ],
            },
        ),
        (
            real!(
                T15_REGISTER_RELINK_84_TO_04,
                T15_REGISTER_RELINK_84_TO_04_INPUT_CREATION_WITNESSES
            ),
            Expected {
                actions: vec![("register", vec!["created"])],
                moves: vec![(lock(LOCK_58E6), "ref3okmxw", false)],
                rows: vec![
                    ("ref3okmxw", 0x04, lock(LOCK_58E6)),
                    ("zzproxychk1342", 0x04, lock(LOCK_9D60)),
                ],
            },
        ),
        (
            real!(
                T16_RENEW_03_TO_03,
                T16_RENEW_03_TO_03_INPUT_CREATION_WITNESSES
            ),
            Expected {
                actions: vec![("renew", vec!["expiry"])],
                moves: vec![],
                rows: vec![(
                    "paydata20261105",
                    0x03,
                    prefix("0x58e6c6f873af57732daae458be3c56c2c847b141"),
                )],
            },
        ),
        (
            real!(
                T17_RENEW_04_TO_04,
                T17_RENEW_04_TO_04_INPUT_CREATION_WITNESSES
            ),
            Expected {
                actions: vec![("renew", vec!["expiry"])],
                moves: vec![],
                rows: vec![("up1127consent", 0x04, lock(LOCK_58E6))],
            },
        ),
        (
            real!(
                T18_RENEW_84_TO_04,
                T18_RENEW_84_TO_04_INPUT_CREATION_WITNESSES
            ),
            Expected {
                actions: vec![("renew", vec!["expiry", "high_bit"])],
                moves: vec![],
                rows: vec![("deedctl1128", 0x04, lock(LOCK_9D60))],
            },
        ),
        (
            real!(
                T20_EDIT_RECORDS_03_TO_84,
                T20_EDIT_RECORDS_03_TO_84_INPUT_CREATION_WITNESSES
            ),
            edit(
                vec!["records", "layout", "high_bit"],
                "a1.p232lb41",
                0x84,
                lock(LOCK_58E6),
            ),
        ),
        (
            real!(
                T21_EDIT_RECORDS_04_TO_84,
                T21_EDIT_RECORDS_04_TO_84_INPUT_CREATION_WITNESSES
            ),
            edit(
                vec!["records", "high_bit"],
                "deedctl1128",
                0x84,
                lock(LOCK_9D60),
            ),
        ),
        (
            real!(
                T22_EDIT_RECORDS_BY_MANAGER_03_TO_83,
                T22_EDIT_RECORDS_BY_MANAGER_03_TO_83_INPUT_CREATION_WITNESSES
            ),
            edit(
                vec!["records", "high_bit"],
                "v3-first-name",
                0x83,
                prefix("0xd5026c2c742a379b0c422271a4e1f59b211a6c31"),
            ),
        ),
        (
            real!(
                T23_EDIT_RECORDS_BY_MANAGER_04,
                T23_EDIT_RECORDS_BY_MANAGER_04_INPUT_CREATION_WITNESSES
            ),
            edit(vec!["records"], "deedctl1128", 0x04, lock(LOCK_F1AD)),
        ),
        (
            real!(
                T24_EDIT_MANAGER_04_TO_04,
                T24_EDIT_MANAGER_04_TO_04_INPUT_CREATION_WITNESSES
            ),
            Expected {
                actions: vec![("edit_manager", vec!["manager"])],
                moves: vec![],
                rows: vec![("deedctl1128", 0x04, lock(LOCK_F1AD))],
            },
        ),
        (
            real!(
                T25_EDIT_MANAGER_04_TO_84,
                T25_EDIT_MANAGER_04_TO_84_INPUT_CREATION_WITNESSES
            ),
            Expected {
                actions: vec![("edit_manager", vec!["manager", "high_bit"])],
                moves: vec![],
                rows: vec![("a1.p232lb41", 0x84, lock(LOCK_58E6))],
            },
        ),
        (
            // A layout 3 listing: both parties hold a cell here, so each is
            // that cell's whole lock hash.
            real!(
                T26_TRANSFER_03_TO_03,
                T26_TRANSFER_03_TO_03_INPUT_CREATION_WITNESSES
            ),
            Expected {
                actions: vec![("list", vec!["owner", "manager"])],
                moves: vec![
                    (lock(LOCK_9D60), "wallet", true),
                    (lock(LOCK_CB73), "wallet", false),
                ],
                rows: vec![(
                    "wallet",
                    0x03,
                    prefix("0xcb736f437a28b77ecb038cc147c2171ed83fc371"),
                )],
            },
        ),
        (
            real!(
                T27_TRANSFER_03_TO_04,
                T27_TRANSFER_03_TO_04_INPUT_CREATION_WITNESSES
            ),
            Expected {
                actions: vec![("list", vec!["owner", "manager", "layout"])],
                moves: vec![
                    (lock(LOCK_9D60), "shopcheck20260927", true),
                    (lock(LOCK_CB73), "shopcheck20260927", false),
                ],
                rows: vec![("shopcheck20260927", 0x04, lock(LOCK_CB73))],
            },
        ),
        (
            real!(
                T28_TRANSFER_03_TO_84,
                T28_TRANSFER_03_TO_84_INPUT_CREATION_WITNESSES
            ),
            Expected {
                actions: vec![("list", vec!["owner", "manager", "layout", "high_bit"])],
                moves: vec![
                    (lock(LOCK_9D60), "app", true),
                    (lock(LOCK_CB73), "app", false),
                ],
                rows: vec![("app", 0x84, lock(LOCK_CB73))],
            },
        ),
        (
            // A plain layout 4 transfer: the recipient holds a cell here.
            real!(
                T29_TRANSFER_04_TO_04,
                T29_TRANSFER_04_TO_04_INPUT_CREATION_WITNESSES
            ),
            Expected {
                actions: vec![("transfer", vec!["owner", "manager"])],
                moves: vec![
                    (lock(LOCK_58E6), "v4ctl1128a", true),
                    (lock(LOCK_AE88), "v4ctl1128a", false),
                ],
                rows: vec![("v4ctl1128a", 0x04, lock(LOCK_AE88))],
            },
        ),
        (
            real!(
                T30_TRANSFER_04_TO_84,
                T30_TRANSFER_04_TO_84_INPUT_CREATION_WITNESSES
            ),
            Expected {
                actions: vec![("list", vec!["owner", "manager"])],
                moves: vec![
                    (lock(LOCK_58E6), "sdk3qtz63", true),
                    (lock(LOCK_4E81), "sdk3qtz63", false),
                ],
                rows: vec![("sdk3qtz63", 0x84, lock(LOCK_4E81))],
            },
        ),
        (
            real!(T31_LIST_04, T31_LIST_04_INPUT_CREATION_WITNESSES),
            Expected {
                actions: vec![("list", vec!["owner", "manager"])],
                moves: vec![
                    (lock(LOCK_58E6), "sdkdmko0l", true),
                    (lock(LOCK_4E81), "sdkdmko0l", false),
                ],
                rows: vec![("sdkdmko0l", 0x04, lock(LOCK_4E81))],
            },
        ),
        (
            real!(
                T32_CANCEL_SALE_04,
                T32_CANCEL_SALE_04_INPUT_CREATION_WITNESSES
            ),
            Expected {
                actions: vec![("cancel_sale", vec!["owner", "manager"])],
                moves: vec![
                    (lock(LOCK_4E81), "sdkdmko0l", true),
                    (lock(LOCK_58E6), "sdkdmko0l", false),
                ],
                rows: vec![("sdkdmko0l", 0x04, lock(LOCK_58E6))],
            },
        ),
        (
            real!(T33_BUY_04, T33_BUY_04_INPUT_CREATION_WITNESSES),
            Expected {
                actions: vec![("buy", vec!["owner", "manager"])],
                moves: vec![
                    (lock(LOCK_CB73), "shopcheck20260927", true),
                    (lock(LOCK_58E6), "shopcheck20260927", false),
                ],
                rows: vec![("shopcheck20260927", 0x04, lock(LOCK_58E6))],
            },
        ),
    ];
    for (real, expected) in cases {
        check(&[real], &[expected]).await;
    }
}
