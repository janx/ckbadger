//! Lane "the `.bit` collection row says what its items' cells did" (store
//! layout 14): a `.bit` collection activity row says what the feed says of
//! the same transaction.
//!
//! A `.bit` collection activity row (`/assets/identities/dotbit/activities`)
//! held its transaction's DAS action name's action (and, for a sub-account
//! action or none, "the same account id on both sides is a Transfer"), while
//! the feed (`/assets/identities/dotbit/activity-feed`, `collectionContext`)
//! reads each touched AccountCell's own action, recorded on its out point:
//! the two contradicted each other on transfer against update in 12,134 of
//! 635,208 mainnet rows. Now the row's actions ARE its AccountCells'
//! actions, so mapped through the one collection vocabulary
//! (`AssetAction::collection_change`) they are what the row's
//! `collectionContext` counts, over a store either sync path wrote.

use crate::api_identity_one_id::{app_over, Written};
use crate::api_layout_pins::{molecule_bytes, molecule_table, plain, typed, Chain, FUND};
use crate::common::*;
use ckbadger_indexer::rpc::{BlockResponseWithCycles, CellOutput, Script, TransactionView};
use ckbadger_store::{AssetAction, CollectionChange};
use std::collections::{BTreeMap, BTreeSet};

/// The genesis cellbase (eight funding outputs of `FUND`).
const GENESIS: u16 = crate::api_layout_pins::GENESIS_CELLBASE;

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
/// output index), carrying the DAS action `action`.
fn das_tx(
    c: &mut Chain,
    tag: u16,
    inputs: &[(u16, u32)],
    outputs: Vec<(CellOutput, String)>,
    action: &str,
) -> TransactionView {
    let inputs: Vec<_> = inputs
        .iter()
        .map(|&(from, index)| c.input(from, index))
        .collect();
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
            witnesses: vec![das_action(action)],
        },
    )
}

/// The lane's cases: block 1 registers eight accounts (`confirm_proposal`);
/// block 2 rewrites A under its lock (`create_sub_account`), B under its
/// lock (`transfer_account`) and moves C to another lock (`edit_manager`);
/// block 3 registers G beside D, rewrites E alone (`confirm_proposal`),
/// removes F and rewrites H (`recycle_expired_account`), and rewrites I
/// under a DAS action no catalogue names.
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
    let registration = das_tx(
        &mut c,
        0x0101,
        &[(GENESIS, 0)],
        registered,
        "confirm_proposal",
    );
    let b1 = c.block(1, 0, vec![registration]);
    let b2_txs = vec![
        das_tx(
            &mut c,
            0x0201,
            &[(0x0101, 0)],
            vec![account(999, 0x91, 0x01)],
            "create_sub_account",
        ),
        das_tx(
            &mut c,
            0x0202,
            &[(0x0101, 1)],
            vec![account(999, 0x92, 0x02)],
            "transfer_account",
        ),
        das_tx(
            &mut c,
            0x0203,
            &[(0x0101, 2)],
            vec![account(999, 0x93, 0x13)],
            "edit_manager",
        ),
    ];
    let b2 = c.block(2, 0, b2_txs);
    let b3_txs = vec![
        das_tx(
            &mut c,
            0x0301,
            &[(0x0101, 3), (GENESIS, 1)],
            vec![
                account(999, 0x94, 0x04),
                account(1_000, 0x99, 0x09),
                plain(FUND - 1_000, 0x21),
            ],
            "confirm_proposal",
        ),
        das_tx(
            &mut c,
            0x0302,
            &[(0x0101, 4)],
            vec![account(999, 0x95, 0x05)],
            "confirm_proposal",
        ),
        das_tx(
            &mut c,
            0x0303,
            &[(0x0101, 5), (0x0101, 6)],
            vec![account(999, 0x97, 0x07), plain(999, 0x06)],
            "recycle_expired_account",
        ),
        das_tx(
            &mut c,
            0x0304,
            &[(0x0101, 7)],
            vec![account(999, 0x98, 0x08)],
            "invented_future_action",
        ),
    ];
    let b3 = c.block(3, 0, b3_txs);
    (c, vec![genesis, b1, b2, b3])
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

/// Every row of the `.bit` collection's activity list holds the actions
/// that, mapped through the one collection vocabulary, are the changes the
/// row's `collectionContext` counts on the feed (minted, burned, transferred,
/// updated each present or absent alike), over a store the bulk sync wrote
/// and one the live path wrote; and the two lists hold the same eight
/// transactions. Before the lane: case 1 and 2 said transfer where the feed
/// said updated, case 3 update where it said transferred, case 4's
/// registration mint where it said minted and updated, its lone rewrite and
/// case 6 had no row, case 5 said recycle alone where it said burned and
/// updated.
#[tokio::test]
async fn a_dotbit_collection_rows_actions_are_what_its_feed_row_says_over_either_sync_path() {
    let mut wrong = Vec::new();
    for written in [Written::Bulk, Written::Live] {
        let app = app_over(written, fixture(), 3).await;
        let (status, rows) =
            get_json(&app.app, "/assets/identities/dotbit/activities?limit=50").await;
        assert_eq!(status, StatusCode::OK, "{written:?}: {rows}");
        let (status, feed) =
            get_json(&app.app, "/assets/identities/dotbit/activity-feed?limit=50").await;
        assert_eq!(status, StatusCode::OK, "{written:?}: {feed}");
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
        assert_eq!(listed.len(), 8, "{written:?}: {rows}");
        if listed != contexts {
            wrong.push(format!(
                "{written:?}: the rows' actions say {listed:?}, the feed says {contexts:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
