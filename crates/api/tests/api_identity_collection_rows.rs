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
//! touched item's own action, recorded on its out point; a `.cell` row held
//! the distinct actions of the transaction's `dotcell` actions, while the
//! feed reads each touched name, its relinked ring neighbour included. The
//! two contradicted each other in 12,134 of 635,208 mainnet `.bit` rows
//! (round 1), 1 of 115 did:ckb, 351 of 5,981 `.bit Cell` and 91 of 216
//! `.cell` rows (round 2). Now a row's actions ARE its items' actions, so
//! mapped through the one collection vocabulary
//! (`AssetAction::collection_change`) they are what the row's
//! `collectionContext` counts, over a store either sync path wrote.
//! Renamed in round 2 (it was `api_dotbit_collection_rows.rs`, `.bit` alone).

use crate::api_identity_one_id::{app_over, Written};
use crate::api_layout_pins::{
    lock, lock_hash, molecule_bytes, molecule_table, output, plain, typed, Chain,
    DID_CKB_CODE_HASH, FUND,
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
    account_expiring(capacity_ckb, id, owner, 4_102_444_800)
}

/// [`account`] expiring at `expired_at` (a renewal: a later one).
fn account_expiring(capacity_ckb: u64, id: u8, owner: u8, expired_at: u64) -> (CellOutput, String) {
    let mut data = vec![0x21u8; 32];
    data.extend_from_slice(&[id; 20]);
    data.extend_from_slice(&[0; 20]);
    data.extend_from_slice(&expired_at.to_le_bytes());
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

/// The `.cell` name `label` under the mainnet namespace (the Cells Account
/// type and lock): version 3, the records hash of the empty payload, the
/// ring `next`, an expiry, owner = manager = the first 20 bytes of `owner`'s
/// lock hash, the label. The empty label is the ring root.
fn dotcell_cell(label: &str, next: [u8; 20], owner: u8) -> (CellOutput, String) {
    let owner20 = owner20_of(owner);
    dotcell_cell_held(label, next, owner20, owner20)
}

/// The first 20 bytes of `owner`'s lock hash: a `.cell` owner.
fn owner20_of(owner: u8) -> [u8; 20] {
    hex::decode(&lock_hash(owner)[2..]).unwrap()[..20]
        .try_into()
        .unwrap()
}

/// The first 20 bytes of `script`'s hash: a `.cell` owner (a Sale Lock
/// instance holding a listed name).
fn hash20(script: &Script) -> [u8; 20] {
    ckbadger_indexer::parser::ScriptParser::compute_script_hash(script)[..20]
        .try_into()
        .unwrap()
}

/// The mainnet `.cell` Sale Lock instance of `seller` at a price: its args
/// the seller's 32 bytes `[seller; 32]` and the price (u64 LE).
fn sale_lock(seller: u8) -> Script {
    let mut args = [seller; 32].to_vec();
    args.extend(1_000_000_000_000u64.to_le_bytes());
    Script {
        code_hash: "0x086c8f4e9d4272e3dfbaca399792f730e6604591e87931ee6d67047a3c900879".to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode(args)),
    }
}

/// [`dotcell_cell`] owned by `owner20` and managed by `manager20`.
fn dotcell_cell_held(
    label: &str,
    next: [u8; 20],
    owner20: [u8; 20],
    manager20: [u8; 20],
) -> (CellOutput, String) {
    let mut data = vec![3u8];
    data.extend_from_slice(&ckbadger_indexer::parser::DotCellParser::records_hash(&[
        0, 0,
    ]));
    data.extend_from_slice(&next);
    data.extend_from_slice(&4_102_444_800u64.to_le_bytes()[..5]);
    data.extend_from_slice(&owner20);
    data.extend_from_slice(&manager20);
    data.extend_from_slice(label.as_bytes());
    (
        CellOutput {
            capacity: format!("0x{:x}", 1_000u64 * 100_000_000),
            lock: Script {
                code_hash: "0x9f0f0ba142b58cba2fe047546cfd8481d5b1769437cd3533e6458b21b61871ab"
                    .to_string(),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            },
            type_: Some(Script {
                code_hash: "0xd96cee56727a2bb9a21408c154d278df5095fb4b4dcfd50516156424479bfe54"
                    .to_string(),
                hash_type: "type".to_string(),
                args: "0xb4f4302965b7d6421481a520ee7eb5971a5e808c".to_string(),
            }),
        },
        format!("0x{}", hex::encode(data)),
    )
}

/// `WitnessArgs { output_type: [0, 0] }`: the empty records payload a `.cell`
/// name's output carries.
fn records_witness() -> String {
    let payload = [0u8, 0];
    let total = 16 + 4 + payload.len();
    let mut witness = (total as u32).to_le_bytes().to_vec();
    for _ in 0..3 {
        witness.extend_from_slice(&16u32.to_le_bytes());
    }
    witness.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    witness.extend_from_slice(&payload);
    format!("0x{}", hex::encode(witness))
}

/// A transaction of `.cell` names: witness `i` is output `i`'s records when
/// `named[i]`, else empty.
fn dotcell_tx(
    c: &mut Chain,
    tag: u16,
    inputs: &[(u16, u32)],
    outputs: Vec<(CellOutput, String)>,
    named: &[bool],
) -> TransactionView {
    let inputs: Vec<_> = inputs
        .iter()
        .map(|&(from, index)| c.input(from, index))
        .collect();
    let witnesses = named
        .iter()
        .map(|named| {
            if *named {
                records_witness()
            } else {
                "0x".to_string()
            }
        })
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
            witnesses,
        },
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
/// the `.bit Cell`; block 8 burns the `.bit Cell`. `.cell` (round 2): block 4
/// creates the ring root; block 5 registers `alpha.cell` after it; block 6
/// registers `beta.cell` after `alpha.cell`, rewriting its `next`; block 7
/// moves `beta.cell` to another owner. Round 3, U6: block 9 recycles
/// `beta.cell`, rewriting `alpha.cell`'s `next`, and renews `.bit` account A
/// under its lock (`renew_account`); block 10 rewrites `alpha.cell`'s `next`
/// alone, with no registration or recycle (an unattributed `ring_relink`);
/// block 11 lists `alpha.cell` under a Sale Lock instance; block 12 buys it
/// and lists it again under the buyer's instance, in one transaction.
fn fixture() -> (Chain, Vec<BlockResponseWithCycles>) {
    let alpha = ckbadger_store::types::derive_dotcell_id("alpha.cell");
    let beta = ckbadger_store::types::derive_dotcell_id("beta.cell");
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
    let b4_txs = vec![
        item_tx(
            &mut c,
            0x0401,
            &[(GENESIS, 2)],
            vec![
                did(500, 0x31),
                bit_cell(1_000, 0x32, false),
                plain(FUND - 1_501, 0x22),
            ],
            None,
        ),
        dotcell_tx(
            &mut c,
            0x0402,
            &[(GENESIS, 3)],
            vec![dotcell_cell("", [0; 20], 0x50), plain(FUND - 1_001, 0x23)],
            &[true, false],
        ),
    ];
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
        dotcell_tx(
            &mut c,
            0x0503,
            &[(0x0402, 0), (GENESIS, 4)],
            vec![
                dotcell_cell("", alpha, 0x50),
                dotcell_cell("alpha.cell", [0; 20], 0x55),
                plain(FUND - 1_001, 0x24),
            ],
            &[true, true, false],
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
        dotcell_tx(
            &mut c,
            0x0603,
            &[(0x0503, 1), (GENESIS, 5)],
            vec![
                dotcell_cell("alpha.cell", beta, 0x55),
                dotcell_cell("beta.cell", [0; 20], 0x56),
                plain(FUND - 1_001, 0x25),
            ],
            &[true, true, false],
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
        dotcell_tx(
            &mut c,
            0x0703,
            &[(0x0603, 1), (GENESIS, 6)],
            vec![
                dotcell_cell("beta.cell", [0; 20], 0x66),
                plain(FUND - 1, 0x26),
            ],
            &[true, false],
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
    let alpha_owner = owner20_of(0x55);
    let (sale_a, sale_b) = (sale_lock(0x55), sale_lock(0x57));
    let b9_txs = vec![
        dotcell_tx(
            &mut c,
            0x0901,
            &[(0x0603, 0), (0x0703, 0)],
            vec![dotcell_cell("alpha.cell", [0; 20], 0x55)],
            &[true],
        ),
        item_tx(
            &mut c,
            0x0902,
            &[(0x0201, 0)],
            vec![account_expiring(
                998,
                0x91,
                0x01,
                4_102_444_800 + 31_536_000,
            )],
            Some("renew_account"),
        ),
    ];
    let b9 = c.block(9, 0, b9_txs);
    let b10_txs = vec![dotcell_tx(
        &mut c,
        0x0a01,
        &[(0x0901, 0)],
        vec![dotcell_cell("alpha.cell", [0x77; 20], 0x55)],
        &[true],
    )];
    let b10 = c.block(10, 0, b10_txs);
    let b11_txs = vec![dotcell_tx(
        &mut c,
        0x0b01,
        &[(0x0a01, 0), (GENESIS, 7)],
        vec![
            dotcell_cell_held("alpha.cell", [0x77; 20], hash20(&sale_a), alpha_owner),
            (output(100, sale_a, None), "0x".to_string()),
            plain(FUND - 101, 0x27),
        ],
        &[true, false, false],
    )];
    let b11 = c.block(11, 0, b11_txs);
    let b12_txs = vec![dotcell_tx(
        &mut c,
        0x0c01,
        &[(0x0b01, 0), (0x0b01, 1)],
        vec![
            dotcell_cell_held("alpha.cell", [0x77; 20], hash20(&sale_b), alpha_owner),
            (output(99, sale_b, None), "0x".to_string()),
        ],
        &[true, false],
    )];
    let b12 = c.block(12, 0, b12_txs);
    (
        c,
        vec![genesis, b1, b2, b3, b4, b5, b6, b7, b8, b9, b10, b11, b12],
    )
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

/// Each identity collection's activity count at the fixture's tip, as
/// `/assets/identities/{id}` serves it (`activitiesCount`): one a row of
/// [`expected_rows`], so the `.cell` collection's 7 holds the lone
/// `ring_relink` transaction's row of block 10 (round 4, V2: round 3's "the
/// activity count +1" was held by the indexer's parity test alone).
fn expected_activities_count(collection: &str) -> i64 {
    match collection {
        "dotbit" => 9,
        "did_ckb" => 4,
        "bit_cell" => 5,
        "dotcell" => 7,
        other => panic!("no identity collection {other:?}"),
    }
}

/// The rows of each identity collection's activity list at the fixture's
/// tip, `(block, tx index, actions)` in position order: what each row holds,
/// stated (round 3, U7: the test compared a row with its feed row alone, and
/// since both come from one recorded action two equal wrong answers passed).
fn expected_rows(collection: &str) -> Vec<(i64, i64, Vec<&'static str>)> {
    match collection {
        "dotbit" => vec![
            (1, 1, vec!["mint"]),
            (2, 1, vec!["update"]),
            (2, 2, vec!["update"]),
            (2, 3, vec!["transfer"]),
            (3, 1, vec!["mint", "update"]),
            (3, 2, vec!["update"]),
            (3, 3, vec!["recycle", "update"]),
            (3, 4, vec!["update"]),
            (9, 2, vec!["renew"]),
        ],
        "did_ckb" => vec![
            (4, 1, vec!["mint"]),
            (5, 1, vec!["update"]),
            (6, 1, vec!["transfer"]),
            (7, 1, vec!["burn"]),
        ],
        "bit_cell" => vec![
            (4, 1, vec!["mint"]),
            (5, 2, vec!["update"]),
            (6, 2, vec!["renew"]),
            (7, 2, vec!["transfer"]),
            (8, 1, vec!["burn"]),
        ],
        "dotcell" => vec![
            (5, 3, vec!["mint"]),
            (6, 3, vec!["mint", "update"]),
            (7, 3, vec!["transfer"]),
            (9, 1, vec!["recycle", "update"]),
            (10, 1, vec!["update"]),
            (11, 1, vec!["update"]),
            (12, 1, vec!["transfer"]),
        ],
        other => panic!("no identity collection {other:?}"),
    }
}

/// Each identity collection serves the activity count
/// [`expected_activities_count`] states, and every row of its activity list
/// holds the actions [`expected_rows`] states, and they, mapped through the
/// one collection
/// vocabulary, are the changes the row's `collectionContext` counts on the
/// feed (minted, burned, transferred, updated each present or absent alike),
/// over a store the bulk sync wrote and one the live path wrote. Which
/// transactions have a row is what the stated rows pin: the feed pages the
/// index the list reads (`nft_collection_activity_page`), so the two hold the
/// same transactions by construction (round 3, U7: this said "the two lists
/// hold the same transactions", which could not fail). Before round 1: `.bit` case 1 and 2
/// said transfer where the feed said updated, case 3 update where it said
/// transferred, case 4's registration mint where it said minted and updated,
/// its lone rewrite and case 6 had no row, case 5 said recycle alone where it
/// said burned and updated. Before round 2: the did:ckb and `.bit Cell`
/// rewrites under their lock (and the renewal) said transfer where the feed
/// said updated, and the `.cell` registration that rewrote its predecessor
/// said mint where the feed said minted and updated.
#[tokio::test]
async fn an_identity_collection_rows_actions_are_what_its_feed_row_says_over_either_sync_path() {
    let mut wrong = Vec::new();
    for written in [Written::Bulk, Written::Live] {
        let app = app_over(written, fixture(), 12).await;
        for collection in ["dotbit", "did_ckb", "bit_cell", "dotcell"] {
            let (status, detail) =
                get_json(&app.app, &format!("/assets/identities/{collection}")).await;
            assert_eq!(status, StatusCode::OK, "{written:?} {collection}: {detail}");
            if detail["activitiesCount"] != expected_activities_count(collection) {
                wrong.push(format!(
                    "{written:?} {collection}: the collection serves activitiesCount {}, not {}",
                    detail["activitiesCount"],
                    expected_activities_count(collection)
                ));
            }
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
            let mut held: Vec<(i64, i64, Vec<&str>)> = rows["data"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    (
                        row["blockNumber"].as_i64().unwrap(),
                        row["txIndex"].as_i64().unwrap(),
                        row["actions"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|word| word.as_str().unwrap())
                            .collect(),
                    )
                })
                .collect();
            held.sort();
            if held != expected_rows(collection) {
                wrong.push(format!(
                    "{written:?} {collection}: the rows hold {held:?}, not {:?}",
                    expected_rows(collection)
                ));
            }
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
