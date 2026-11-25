//! Lane "the `.bit` collection row says what its items' cells did" (store
//! layout 14): an identity collection activity row says what the feed says
//! of the same transaction, for every identity collection.
//!
//! An identity collection activity row (`/assets/identities/{id}/activities`)
//! held a classification of its own: a `.bit` row its transaction's DAS action
//! name's action (and, for a sub-account action or none, "the same account id
//! on both sides is a Transfer"), a did:ckb or `.bit Cell` row "created and
//! consumed is a Transfer" whatever the lock, while the feed
//! (`/assets/identities/{id}/activity-feed`, `collectionContext`) reads each
//! touched item's own action, recorded on its out point. The two
//! contradicted each other in 12,134 of 635,208 mainnet `.bit` rows (round
//! 1), 1 of 115 did:ckb and 351 of 5,981 `.bit Cell` rows (round 2). Now a
//! row's actions ARE its items' actions, so mapped through the one
//! collection vocabulary (`AssetAction::collection_change`) they are what the
//! row's `collectionContext` counts, over a store either sync path wrote.
//! Renamed in round 2 (it was `api_dotbit_collection_rows.rs`, `.bit` alone).

use crate::api_identity_one_id::{app_over, Written};
use crate::api_layout_pins::{
    lock, molecule_bytes, molecule_table, output, plain, typed, Chain, DID_CKB_CODE_HASH, FUND,
};
use crate::common::*;
use ckbadger_indexer::rpc::{BlockResponseWithCycles, CellOutput, Script, TransactionView};
use ckbadger_store::{AssetAction, CollectionChange};
use std::collections::{BTreeMap, BTreeSet};

/// The genesis cellbase (eight funding outputs of `FUND`).
const GENESIS: u16 = crate::api_layout_pins::GENESIS_CELLBASE;

/// The `.bit Cell` legacy layout ("20240507.bit"): a witness hash, the
/// expiry `1b46fc6900000000` (LE), the account.
const BIT_CELL_DATA: &str = "000000003c00000010000000240000002c000000a7d4860aaf1dc83daedf75d6022811d2c2ae250b1b46fc69000000000c00000032303234303530372e626974";

fn dotbit_type() -> Script {
    Script {
        code_hash: ckbadger_indexer::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID.to_string(),
        hash_type: "type".to_string(),
        args: "0x".to_string(),
    }
}

/// An AccountCell of the account `[id; 20]` under `owner`'s lock: the
/// account hash of no witness, the id, no next id, an expiry.
fn account(capacity_ckb: u64, id: u8, owner: u8) -> (CellOutput, String) {
    let mut data = vec![0x21u8; 32];
    data.extend_from_slice(&[id; 20]);
    data.extend_from_slice(&[0; 20]);
    data.extend_from_slice(&4_102_444_800u64.to_le_bytes());
    typed(capacity_ckb, owner, dotbit_type(), &data)
}

/// The did:ckb item (type args `[0x5d; 32]`) under `owner`'s lock.
fn did(capacity_ckb: u64, owner: u8) -> (CellOutput, String) {
    let did_type = Script {
        code_hash: DID_CKB_CODE_HASH.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode([0x5du8; 32])),
    };
    typed(capacity_ckb, owner, did_type, b"did")
}

/// The `.bit Cell` ([`BIT_CELL_DATA`]) under `owner`'s lock, its expiry's
/// fourth byte 0x69 -> 0x79 when `renewed`.
fn bit_cell(capacity_ckb: u64, owner: u8, renewed: bool) -> (CellOutput, String) {
    let data = if renewed {
        BIT_CELL_DATA.replace("1b46fc6900000000", "1b46fc7900000000")
    } else {
        BIT_CELL_DATA.to_string()
    };
    let bit_cell_type = Script {
        code_hash: ckbadger_indexer::parser::bit_cell::BIT_CELL_CODE_HASH_MAINNET.to_string(),
        hash_type: "type".to_string(),
        args: "0x".to_string(),
    };
    (
        output(capacity_ckb, lock(owner), Some(bit_cell_type)),
        format!("0x{data}"),
    )
}

/// A DAS `ActionData` witness naming `action`: `"das"` + type 0 + the table
/// `{ action, params }`, params empty.
fn das_action(action: &str) -> String {
    let mut witness = b"das".to_vec();
    witness.extend_from_slice(&[0, 0, 0, 0]);
    witness.extend_from_slice(&molecule_table(&[
        molecule_bytes(action.as_bytes()),
        molecule_bytes(&[]),
    ]));
    format!("0x{}", hex::encode(witness))
}

/// Transaction `tag` spending `inputs` (by their transaction's tag and
/// output index), carrying the DAS action `action` (else one empty witness
/// an input).
fn item_tx(
    c: &mut Chain,
    tag: u16,
    inputs: &[(u16, u32)],
    outputs: Vec<(CellOutput, String)>,
    action: Option<&str>,
) -> TransactionView {
    let inputs: Vec<_> = inputs
        .iter()
        .map(|&(from, index)| c.input(from, index))
        .collect();
    let witnesses = match action {
        Some(action) => vec![das_action(action)],
        None => vec!["0x".to_string(); inputs.len()],
    };
    let (outputs, outputs_data): (Vec<_>, Vec<_>) = outputs.into_iter().unzip();
    c.finish(
        tag,
        TransactionView {
            hash: format!("0x{}", hex::encode([0u8; 32])),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            inputs,
            outputs,
            outputs_data,
            witnesses,
        },
    )
}

/// The lane's cases. `.bit` (round 1): block 1 registers eight accounts
/// (`confirm_proposal`); block 2 rewrites A under its lock
/// (`create_sub_account`), B under its lock (`transfer_account`) and moves C
/// to another lock (`edit_manager`); block 3 registers G beside D, rewrites E
/// alone (`confirm_proposal`), removes F and rewrites H
/// (`recycle_expired_account`), and rewrites I under a DAS action no
/// catalogue names. did:ckb and `.bit Cell` (round 2): block 4 mints one of
/// each; block 5 creates each again under its lock; block 6 moves the did:ckb
/// item and renews the `.bit Cell`; block 7 burns the did:ckb item and moves
/// the `.bit Cell`; block 8 burns the `.bit Cell`.
fn fixture() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let accounts = [
        (0x91, 0x01),
        (0x92, 0x02),
        (0x93, 0x03),
        (0x94, 0x04),
        (0x95, 0x05),
        (0x96, 0x06),
        (0x97, 0x07),
        (0x98, 0x08),
    ];
    let mut registered: Vec<_> = accounts
        .iter()
        .map(|&(id, owner)| account(1_000, id, owner))
        .collect();
    registered.push(plain(FUND - 8_001, 0x20));
    let registration = item_tx(
        &mut c,
        0x0101,
        &[(GENESIS, 0)],
        registered,
        Some("confirm_proposal"),
    );
    let b1 = c.block(1, 0, vec![registration]);
    let b2_txs = vec![
        item_tx(
            &mut c,
            0x0201,
            &[(0x0101, 0)],
            vec![account(999, 0x91, 0x01)],
            Some("create_sub_account"),
        ),
        item_tx(
            &mut c,
            0x0202,
            &[(0x0101, 1)],
            vec![account(999, 0x92, 0x02)],
            Some("transfer_account"),
        ),
        item_tx(
            &mut c,
            0x0203,
            &[(0x0101, 2)],
            vec![account(999, 0x93, 0x13)],
            Some("edit_manager"),
        ),
    ];
    let b2 = c.block(2, 0, b2_txs);
    let b3_txs = vec![
        item_tx(
            &mut c,
            0x0301,
            &[(0x0101, 3), (GENESIS, 1)],
            vec![
                account(999, 0x94, 0x04),
                account(1_000, 0x99, 0x09),
                plain(FUND - 1_000, 0x21),
            ],
            Some("confirm_proposal"),
        ),
        item_tx(
            &mut c,
            0x0302,
            &[(0x0101, 4)],
            vec![account(999, 0x95, 0x05)],
            Some("confirm_proposal"),
        ),
        item_tx(
            &mut c,
            0x0303,
            &[(0x0101, 5), (0x0101, 6)],
            vec![account(999, 0x97, 0x07), plain(999, 0x06)],
            Some("recycle_expired_account"),
        ),
        item_tx(
            &mut c,
            0x0304,
            &[(0x0101, 7)],
            vec![account(999, 0x98, 0x08)],
            Some("invented_future_action"),
        ),
    ];
    let b3 = c.block(3, 0, b3_txs);
    let b4_txs = vec![item_tx(
        &mut c,
        0x0401,
        &[(GENESIS, 2)],
        vec![
            did(500, 0x31),
            bit_cell(1_000, 0x32, false),
            plain(FUND - 1_501, 0x22),
        ],
        None,
    )];
    let b4 = c.block(4, 0, b4_txs);
    let b5_txs = vec![
        item_tx(&mut c, 0x0501, &[(0x0401, 0)], vec![did(499, 0x31)], None),
        item_tx(
            &mut c,
            0x0502,
            &[(0x0401, 1)],
            vec![bit_cell(999, 0x32, false)],
            None,
        ),
    ];
    let b5 = c.block(5, 0, b5_txs);
    let b6_txs = vec![
        item_tx(&mut c, 0x0601, &[(0x0501, 0)], vec![did(498, 0x33)], None),
        item_tx(
            &mut c,
            0x0602,
            &[(0x0502, 0)],
            vec![bit_cell(998, 0x32, true)],
            None,
        ),
    ];
    let b6 = c.block(6, 0, b6_txs);
    let b7_txs = vec![
        item_tx(&mut c, 0x0701, &[(0x0601, 0)], vec![plain(497, 0x33)], None),
        item_tx(
            &mut c,
            0x0702,
            &[(0x0602, 0)],
            vec![bit_cell(997, 0x34, true)],
            None,
        ),
    ];
    let b7 = c.block(7, 0, b7_txs);
    let b8_txs = vec![item_tx(
        &mut c,
        0x0801,
        &[(0x0702, 0)],
        vec![plain(996, 0x34)],
        None,
    )];
    let b8 = c.block(8, 0, b8_txs);
    (c, vec![genesis, b1, b2, b3, b4, b5, b6, b7, b8])
}

/// A collection activity row's wire action.
fn action_of(word: &str) -> AssetAction {
    match word {
        "mint" => AssetAction::Mint,
        "transfer" => AssetAction::Transfer,
        "burn" => AssetAction::Burn,
        "recycle" => AssetAction::Recycle,
        "renew" => AssetAction::Renew,
        "update" => AssetAction::Update,
        other => panic!("a collection activity row's action {other:?}"),
    }
}

/// The collection changes a `collectionContext` counts.
fn changes_of(context: &serde_json::Value) -> BTreeSet<&'static str> {
    [
        CollectionChange::Minted,
        CollectionChange::Burned,
        CollectionChange::Transferred,
        CollectionChange::Updated,
    ]
    .into_iter()
    .filter(|change| context[change.as_str()].as_u64().unwrap() > 0)
    .map(CollectionChange::as_str)
    .collect()
}

/// Every row of each identity collection's activity list holds the actions
/// that, mapped through the one collection vocabulary, are the changes the
/// row's `collectionContext` counts on the feed (minted, burned, transferred,
/// updated each present or absent alike), over a store the bulk sync wrote
/// and one the live path wrote; and the two lists hold the same transactions
/// (`.bit` 8, did:ckb 4, `.bit Cell` 5). Before round 1: `.bit` case 1 and 2
/// said transfer where the feed said updated, case 3 update where it said
/// transferred, case 4's registration mint where it said minted and updated,
/// its lone rewrite and case 6 had no row, case 5 said recycle alone where it
/// said burned and updated. Before round 2: the did:ckb and `.bit Cell`
/// rewrites under their lock (and the renewal) said transfer where the feed
/// said updated.
#[tokio::test]
async fn an_identity_collection_rows_actions_are_what_its_feed_row_says_over_either_sync_path() {
    let mut wrong = Vec::new();
    for written in [Written::Bulk, Written::Live] {
        let app = app_over(written, fixture(), 8).await;
        for (collection, rows_expected) in [("dotbit", 8), ("did_ckb", 4), ("bit_cell", 5)] {
            let (status, rows) = get_json(
                &app.app,
                &format!("/assets/identities/{collection}/activities?limit=50"),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{written:?} {collection}: {rows}");
            let (status, feed) = get_json(
                &app.app,
                &format!("/assets/identities/{collection}/activity-feed?limit=50"),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{written:?} {collection}: {feed}");
            let contexts: BTreeMap<String, BTreeSet<&'static str>> = feed["data"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    (
                        row["txHash"].as_str().unwrap().to_string(),
                        changes_of(&row["collectionContext"]),
                    )
                })
                .collect();
            let listed: BTreeMap<String, BTreeSet<&'static str>> = rows["data"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    (
                        row["txHash"].as_str().unwrap().to_string(),
                        row["actions"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|word| {
                                action_of(word.as_str().unwrap())
                                    .collection_change()
                                    .as_str()
                            })
                            .collect(),
                    )
                })
                .collect();
            if listed.len() != rows_expected {
                wrong.push(format!(
                    "{written:?} {collection}: {} rows listed, not {rows_expected}",
                    listed.len()
                ));
            }
            if listed != contexts {
                wrong.push(format!(
                    "{written:?} {collection}: the rows' actions say {listed:?}, the feed says \
                     {contexts:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
