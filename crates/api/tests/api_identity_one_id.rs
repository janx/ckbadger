//! Re-sync round D (the old branch's lanes I and N on today's shapes): an
//! identity row is keyed by its standard and its id, and a `.bit` account
//! keeps the fields a witness stated.
//!
//! The `.cell` sub-name `alice` under the name `bit` has the label
//! `alice.bit`, so its id is `blake2b("alice.bit")[..20]`, and the `.bit`
//! account `alice.bit` has that id too. Each item is its own `identity_data`
//! row, and every reader serves the item of the standard it serves: the two
//! item endpoints, both items' cells and their transactions' `display`, the
//! collection item lists, the asset history, the protocol evidence and the
//! item activities. The id under a standard that has no item of it is not
//! found (404; it was 400 "Item is not a …" whenever another standard's row
//! sat under the id). A `.bit` account no witness names is served with
//! `name: null` (it was its id in hex), and one re-created by a transaction
//! without its AccountCellData witness keeps the `registeredAt` and `status`
//! an earlier witness stated (they were erased).
//!
//! The chain is written by the bulk sync and, apart, by the live path, and
//! the API answers alike over both stores; the node database holds the same
//! blocks.

use crate::api_layout_pins::{
    hex32, lock_hash, molecule_bytes, molecule_table, node_block, plain, Chain, FUND, GENESIS_C,
    GENESIS_CELLBASE, SECONDARY_EPOCH_REWARD,
};
use crate::common::*;
use ckbadger_indexer::rpc::{BlockResponseWithCycles, CellInput, CellOutput, Script};
use ckbadger_indexer::sync::live_test_support::{reorg_to, restart, write_live_batch};

const LABEL: &str = "alice.bit";
const SECP_CODE_HASH: &str = "9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";
/// The `.bit` accounts' holder: a das-lock-shaped lock (owner and manager
/// each algorithm 3 with 20 bytes), as the `.bit` protocol evidence reads it.
const DOTBIT_OWNER: u8 = 0x03;
/// The `.cell` name's owner: its data stores the first 20 bytes of this
/// lock's hash.
const DOTCELL_OWNER: u8 = 0x05;
/// A `.bit` account no witness ever names.
const NAMELESS: [u8; 20] = [0x6b; 20];
/// A `.bit` account a witness names, states `registeredAt` and `status` of,
/// and a later transaction re-creates without that witness: `kept.bit`'s DAS
/// id (`blake2b("kept.bit")[..20]`; re-sync round D, round 2, R2 (a): it was
/// `[0x6c; 20]`, which `kept.bit` does not hash to).
const KEPT: [u8; 20] = [
    0xe7, 0x59, 0x0e, 0xf8, 0x59, 0xbb, 0xe0, 0x31, 0x34, 0x99, 0x8f, 0x7c, 0x08, 0x6a, 0x97, 0x38,
    0xd8, 0xb0, 0xcd, 0xfd,
];
const KEPT_LABEL: &str = "kept.bit";
const KEPT_REGISTERED_AT: u64 = 1_700_000_000;
const KEPT_STATUS: u8 = 1;
const DOTBIT_STATUS: u8 = 0;

/// Transaction tags: block 1 creates the `.cell` name, the nameless account
/// and the named one; block 2 burns the name and moves both accounts (no
/// witness); block 3 creates the `.bit` account `alice.bit`; block 4
/// registers the `.cell` name again.
const NAME: u16 = 0x0101;
const NAMELESS_CREATED: u16 = 0x0102;
const KEPT_CREATED: u16 = 0x0103;
const NAME_BURNT: u16 = 0x0201;
const NAMELESS_MOVED: u16 = 0x0202;
const KEPT_MOVED: u16 = 0x0203;
const ACCOUNT: u16 = 0x0301;
const NAME_AGAIN: u16 = 0x0401;

fn alice_id() -> [u8; 20] {
    ckbadger_store::types::derive_dotcell_id(LABEL)
}

fn hex(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(bytes))
}

fn dotbit_lock_args() -> Vec<u8> {
    [
        vec![3],
        vec![DOTBIT_OWNER; 20],
        vec![3],
        vec![DOTBIT_OWNER; 20],
    ]
    .concat()
}

fn dotbit_lock() -> Script {
    Script {
        code_hash: format!("0x{SECP_CODE_HASH}"),
        hash_type: "type".to_string(),
        args: hex(&dotbit_lock_args()),
    }
}

fn dotbit_lock_hash() -> String {
    hex(&compute_script_hash(
        &hex::decode(SECP_CODE_HASH).unwrap(),
        1,
        &dotbit_lock_args(),
    ))
}

fn owner20(owner: u8) -> [u8; 20] {
    hex::decode(&lock_hash(owner)[2..]).unwrap()[..20]
        .try_into()
        .unwrap()
}

/// A DAS AccountCellData v3 witness (`"das"` ‖ type 1 ‖ `{ dep, old, new }`)
/// naming account `id` as `account`, with its `registered_at` (entity field
/// 2) and `status` (field 6).
fn das_account_witness(id: &[u8; 20], account: &str, registered_at: u64, status: u8) -> String {
    let dynvec = |items: &[Vec<u8>]| {
        if items.is_empty() {
            4u32.to_le_bytes().to_vec()
        } else {
            molecule_table(items)
        }
    };
    let chars: Vec<_> = account
        .strip_suffix(".bit")
        .unwrap()
        .chars()
        .map(|ch| {
            molecule_table(&[
                2u32.to_le_bytes().to_vec(),
                molecule_bytes(ch.to_string().as_bytes()),
            ])
        })
        .collect();
    let entity = molecule_table(&[
        id.to_vec(),
        dynvec(&chars),
        registered_at.to_le_bytes().to_vec(),
        0u64.to_le_bytes().to_vec(),
        0u64.to_le_bytes().to_vec(),
        0u64.to_le_bytes().to_vec(),
        vec![status],
        dynvec(&[]),
        vec![0],
        0u64.to_le_bytes().to_vec(),
    ]);
    let data = molecule_table(&[
        Vec::new(),
        Vec::new(),
        molecule_table(&[
            0u32.to_le_bytes().to_vec(),
            3u32.to_le_bytes().to_vec(),
            molecule_bytes(&entity),
        ]),
    ]);
    let mut witness = b"das".to_vec();
    witness.extend_from_slice(&[1, 0, 0, 0]);
    witness.extend_from_slice(&data);
    hex(&witness)
}

/// The fields of a molecule table.
fn table_fields(bytes: &[u8]) -> Vec<&[u8]> {
    let u32le = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let total = u32le(0);
    let count = (u32le(4) - 4) / 4;
    let mut offsets: Vec<usize> = (0..count).map(|i| u32le(4 + 4 * i)).collect();
    offsets.push(total);
    offsets.windows(2).map(|w| &bytes[w[0]..w[1]]).collect()
}

/// An AccountCell's data: the account hash (the blake2b of `witness`'s
/// AccountCellData entity, as the protocol evidence checks it, or 32 bytes of
/// 0x21 without a witness), the id, no next id, an expiry.
fn account_cell_data(id: &[u8; 20], witness: Option<&str>) -> Vec<u8> {
    let mut data = match witness {
        Some(witness) => {
            let bytes = hex::decode(witness.trim_start_matches("0x")).unwrap();
            let data = table_fields(&bytes[7..]);
            let new = table_fields(data[2]);
            ckb_hash::blake2b_256(&new[2][4..]).to_vec()
        }
        None => vec![0x21; 32],
    };
    data.extend_from_slice(id);
    data.extend_from_slice(&[0; 20]);
    data.extend_from_slice(&4_102_444_800u64.to_le_bytes());
    data
}

fn account_cell(id: &[u8; 20], witness: Option<&str>, capacity_ckb: u64) -> (CellOutput, String) {
    (
        CellOutput {
            capacity: format!("0x{:x}", capacity_ckb * 100_000_000),
            lock: dotbit_lock(),
            type_: Some(Script {
                code_hash: ckbadger_indexer::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID
                    .to_string(),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            }),
        },
        hex(&account_cell_data(id, witness)),
    )
}

/// The `.cell` name `alice.bit` under the mainnet namespace, owned by
/// [`DOTCELL_OWNER`] ([`dotcell_name_owned`]).
fn dotcell_name(capacity_ckb: u64) -> (CellOutput, String) {
    dotcell_name_owned(capacity_ckb, DOTCELL_OWNER)
}

/// The `.cell` name `alice.bit` under the mainnet namespace: version 3, the
/// records hash of an empty payload, no ring link, an expiry, owner =
/// manager = `owner`'s lock, the label.
fn dotcell_name_owned(capacity_ckb: u64, owner: u8) -> (CellOutput, String) {
    let mut data = vec![3u8];
    data.extend_from_slice(&ckbadger_indexer::parser::DotCellParser::records_hash(&[
        0, 0,
    ]));
    data.extend_from_slice(&[0u8; 20]);
    data.extend_from_slice(&4_102_444_800u64.to_le_bytes()[..5]);
    data.extend_from_slice(&owner20(owner));
    data.extend_from_slice(&owner20(owner));
    data.extend_from_slice(LABEL.as_bytes());
    (
        CellOutput {
            capacity: format!("0x{:x}", capacity_ckb * 100_000_000),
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
        hex(&data),
    )
}

/// `WitnessArgs { output_type: [0, 0] }`: the empty records payload.
fn records_witness() -> String {
    let payload = [0u8, 0];
    let total = 16 + 4 + payload.len();
    let mut witness = (total as u32).to_le_bytes().to_vec();
    for _ in 0..3 {
        witness.extend_from_slice(&16u32.to_le_bytes());
    }
    witness.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    witness.extend_from_slice(&payload);
    hex(&witness)
}

/// Transaction `tag` spending the outputs `inputs` (by their transaction's
/// tag and index); witnesses as given, else one empty witness an input.
fn tx(
    c: &mut Chain,
    tag: u16,
    inputs: &[(u16, u32)],
    outputs: Vec<(CellOutput, String)>,
    witnesses: Vec<String>,
) -> ckbadger_indexer::rpc::TransactionView {
    let inputs: Vec<CellInput> = inputs
        .iter()
        .map(|&(from, index)| c.input(from, index))
        .collect();
    let (outputs, outputs_data): (Vec<_>, Vec<_>) = outputs.into_iter().unzip();
    let witnesses = if witnesses.is_empty() {
        vec!["0x".to_string(); inputs.len()]
    } else {
        witnesses
    };
    c.finish(
        tag,
        ckbadger_indexer::rpc::TransactionView {
            hash: hex32([0; 32]),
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

/// Blocks 0 to 4 (see the tags).
fn fixture() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);

    let name = tx(
        &mut c,
        NAME,
        &[(GENESIS_CELLBASE, 0)],
        vec![dotcell_name(1_000), plain(FUND - 1_001, 0x20)],
        vec![records_witness(), "0x".to_string()],
    );
    let nameless = tx(
        &mut c,
        NAMELESS_CREATED,
        &[(GENESIS_CELLBASE, 1)],
        vec![
            account_cell(&NAMELESS, None, 1_000),
            plain(FUND - 1_001, 0x21),
        ],
        vec![],
    );
    let kept_witness = das_account_witness(&KEPT, KEPT_LABEL, KEPT_REGISTERED_AT, KEPT_STATUS);
    let kept = tx(
        &mut c,
        KEPT_CREATED,
        &[(GENESIS_CELLBASE, 2)],
        vec![
            account_cell(&KEPT, Some(&kept_witness), 1_000),
            plain(FUND - 1_001, 0x22),
        ],
        vec!["0x".to_string(), kept_witness.clone()],
    );
    let b1 = c.block(1, 0, vec![name, nameless, kept]);

    let name_burnt = tx(
        &mut c,
        NAME_BURNT,
        &[(NAME, 0)],
        vec![plain(999, 0x23)],
        vec![],
    );
    let nameless_moved = tx(
        &mut c,
        NAMELESS_MOVED,
        &[(NAMELESS_CREATED, 0)],
        vec![account_cell(&NAMELESS, None, 999)],
        vec![],
    );
    let kept_moved = tx(
        &mut c,
        KEPT_MOVED,
        &[(KEPT_CREATED, 0)],
        vec![account_cell(&KEPT, None, 999)],
        vec![],
    );
    let b2 = c.block(2, 0, vec![name_burnt, nameless_moved, kept_moved]);

    let account_witness = das_account_witness(&alice_id(), LABEL, 0, DOTBIT_STATUS);
    let account = tx(
        &mut c,
        ACCOUNT,
        &[(GENESIS_CELLBASE, 3)],
        vec![
            account_cell(&alice_id(), Some(&account_witness), 1_000),
            plain(FUND - 1_001, 0x24),
        ],
        vec!["0x".to_string(), account_witness.clone()],
    );
    let b3 = c.block(3, 0, vec![account]);

    let name_again = tx(
        &mut c,
        NAME_AGAIN,
        &[(GENESIS_CELLBASE, 4)],
        vec![dotcell_name(1_000), plain(FUND - 1_001, 0x25)],
        vec![records_witness(), "0x".to_string()],
    );
    let b4 = c.block(4, 0, vec![name_again]);
    (c, vec![genesis, b1, b2, b3, b4])
}

/// Which sync path writes the store the API reads.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Written {
    /// The bulk sync, then a restart of the indexer, as a store is handed to
    /// the live path.
    Bulk,
    /// The live path, a block a batch.
    Live,
}

pub(crate) struct App {
    pub(crate) app: axum::Router,
    chain: Chain,
    _rpc: MockServer,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    _node: TestCkbChain,
}

/// The fixture's blocks `0..=tip` written by `written`, and the API over the
/// stores and the node database.
async fn app(written: Written, tip: usize) -> App {
    app_over(written, fixture(), tip).await
}

/// `chain`'s blocks `0..=tip` written by `written`, and the API over the
/// stores and the node database.
pub(crate) async fn app_over(
    written: Written,
    fixture: (Chain, Vec<BlockResponseWithCycles>),
    tip: usize,
) -> App {
    app_over_rolled_back(written, fixture, tip, None).await
}

/// [`app_over`], then, with `back_to`, the store rolled back to that block
/// by the production rollback (the node database holding the blocks to it).
/// A rollback reaches no lower than the bulk sync's tip (the block journal's
/// floor), so with `back_to` the bulk-written store is the bulk sync to block
/// 1 taken over by the live path for the rest.
async fn app_over_rolled_back(
    written: Written,
    (chain, blocks): (Chain, Vec<BlockResponseWithCycles>),
    tip: usize,
    back_to: Option<usize>,
) -> App {
    let domain_dir = tempfile::tempdir().unwrap();
    let append_dir = tempfile::tempdir().unwrap();
    let domain = Arc::new(CkbadgerStore::open_domain(domain_dir.path()).unwrap());
    let append = Arc::new(CkbadgerStore::open_append_only(append_dir.path()).unwrap());
    domain
        .set_genesis_baseline(&ckbadger_store::GenesisBaseline {
            total_issuance: GENESIS_C as i128,
            burnt: 0,
            virtual_occupied: 0,
        })
        .unwrap();
    domain
        .set_secondary_epoch_reward(SECONDARY_EPOCH_REWARD)
        .unwrap();
    let written_blocks = &blocks[..=tip];
    let indexer = match written {
        Written::Bulk => {
            let bulk_to = if back_to.is_some() { 1 } else { tip };
            ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(
                &domain,
                &append,
                &blocks[..=bulk_to],
            )
            .unwrap_or_else(|e| panic!("the bulk sync stopped: {e:#}"));
            let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
            for block in &blocks[bulk_to + 1..=tip] {
                write_live_batch(&indexer, vec![block.clone()])
                    .await
                    .unwrap_or_else(|e| panic!("the live path after the bulk sync stopped: {e:#}"));
            }
            indexer
        }
        Written::Live => {
            let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
            for block in written_blocks {
                write_live_batch(&indexer, vec![block.clone()])
                    .await
                    .unwrap_or_else(|e| panic!("the live path stopped: {e:#}"));
            }
            indexer
        }
    };
    let canonical = match back_to {
        Some(back_to) => {
            reorg_to(&indexer, back_to as i64)
                .await
                .unwrap_or_else(|e| panic!("the rollback to {back_to}: {e:#}"));
            &blocks[..=back_to]
        }
        None => written_blocks,
    };
    drop(indexer);
    let node = seed_ckb_chain(&canonical.iter().map(node_block).collect::<Vec<_>>());
    let rpc = MockServer::start().await;
    mount_block_economic_state_not_finalized(&rpc).await;
    let app = create_router(AppConfig {
        ckb_rpc_url: rpc.uri(),
        ..test_config_with_ckb_db_path(
            domain,
            append,
            node.path.clone(),
            Some(node.cleanup.clone()),
        )
    })
    .await;
    App {
        app,
        chain,
        _rpc: rpc,
        _dirs: (domain_dir, append_dir),
        _node: node,
    }
}

/// `path`'s answer, or what was wrong with it.
async fn answer(app: &App, path: &str, wrong: &mut Vec<String>) -> Option<serde_json::Value> {
    let (status, body) = get_json(&app.app, path).await;
    if status == StatusCode::OK {
        Some(body)
    } else {
        wrong.push(format!("{path}: {status} {body}"));
        None
    }
}

/// An identity display: kind, standard, id and name, the rest null.
fn identity(standard: &str, id: &[u8], name: Option<&str>) -> serde_json::Value {
    serde_json::json!({
        "kind": "identity",
        "standard": standard,
        "id": hex(id),
        "name": name,
        "collectionId": null,
        "collectionName": null,
        "symbol": null,
        "decimals": null,
        "amount": null,
        "noAmountReason": null,
        "compositionTier": null,
    })
}

/// The cell page of output 0 of `tag` and its transaction's output 0 carry
/// `expected` as their display.
async fn check_display(app: &App, tag: u16, expected: &serde_json::Value, wrong: &mut Vec<String>) {
    let tx = hex32(app.chain.tx_hash(tag));
    for (path, field) in [
        (format!("/cells/{tx}/0"), "/display"),
        (format!("/transactions/{tx}/detail"), "/outputs/0/display"),
    ] {
        if let Some(body) = answer(app, &path, wrong).await {
            if body.pointer(field) != Some(expected) {
                wrong.push(format!(
                    "{path}: display {:?}, not {expected}",
                    body.pointer(field)
                ));
            }
        }
    }
}

/// The rows of a list whose `nftId` is `id`.
fn rows_of<'a>(list: &'a serde_json::Value, id: &[u8]) -> Vec<&'a serde_json::Value> {
    list["data"]
        .as_array()
        .map(|rows| rows.iter().filter(|row| row["nftId"] == hex(id)).collect())
        .unwrap_or_default()
}

/// What the API says at `tip` of the two items of one id (3: the `.cell`
/// name burnt and the `.bit` account of its id live; 4: both live): rules 1,
/// 2 and 4.
async fn check_shared_id_at(written: Written, tip: usize) -> Vec<String> {
    let app = app(written, tip).await;
    let mut wrong = Vec::new();
    let alice = hex(&alice_id());
    let name_live = tip >= 4;

    // The `.bit` account `alice.bit`: its own item, its own cell.
    let path = format!("/assets/identities/dotbit/items/{alice}");
    if let Some(item) = answer(&app, &path, &mut wrong).await {
        for (field, expected) in [
            ("standard", serde_json::json!("dotbit")),
            ("name", serde_json::json!(LABEL)),
            ("isLive", serde_json::json!(true)),
            (
                "txHash",
                serde_json::json!(hex32(app.chain.tx_hash(ACCOUNT))),
            ),
        ] {
            if item[field] != expected {
                wrong.push(format!("{path}: {field} {}, not {expected}", item[field]));
            }
        }
    }
    check_display(
        &app,
        ACCOUNT,
        &identity("dotbit", &alice_id(), Some(LABEL)),
        &mut wrong,
    )
    .await;

    // The `.cell` name `alice.bit`: by id, by label and by name.
    for reference in [alice.clone(), LABEL.to_string(), format!("{LABEL}.cell")] {
        let path = format!("/assets/identities/dotcell/items/{reference}");
        if let Some(item) = answer(&app, &path, &mut wrong).await {
            if item["identityId"] != alice || item["name"] != "alice.bit.cell" {
                wrong.push(format!("{path}: not the .cell name alice.bit: {item}"));
            }
            if item["isLive"] != name_live {
                wrong.push(format!(
                    "{path}: isLive {}, not {name_live}",
                    item["isLive"]
                ));
            }
        }
    }
    let name_display = identity("dotcell", &alice_id(), Some("alice.bit.cell"));
    check_display(&app, NAME, &name_display, &mut wrong).await;
    if name_live {
        check_display(&app, NAME_AGAIN, &name_display, &mut wrong).await;
    }

    // Each item's history, evidence and activities are its own.
    for (standard, versions, last_tx) in [
        ("dotbit", 1, ACCOUNT),
        (
            "dotcell",
            if name_live { 2 } else { 1 },
            if name_live { NAME_AGAIN } else { NAME },
        ),
    ] {
        let path = format!("/assets/identities/{standard}/items/{alice}/cell-versions");
        if let Some(body) = answer(&app, &path, &mut wrong).await {
            if body["total"] != versions {
                wrong.push(format!(
                    "{path}: {} versions, not {versions}",
                    body["total"]
                ));
            }
        }
        let path = format!("/assets/identities/{standard}/items/{alice}/protocol");
        if let Some(body) = answer(&app, &path, &mut wrong).await {
            let last = hex::encode(app.chain.tx_hash(last_tx));
            if !body.to_string().contains(&last) {
                wrong.push(format!("{path}: no version of tx 0x{last}: {body}"));
            }
        }
        let path = format!("/assets/identities/{standard}/items/{alice}/activities");
        if let Some(body) = answer(&app, &path, &mut wrong).await {
            if body["data"].as_array().is_none_or(Vec::is_empty) {
                wrong.push(format!("{path}: no activity: {body}"));
            }
        }
    }

    // Each standard's list holds its own item of the id once.
    for (standard, name) in [("dotbit", LABEL), ("dotcell", "alice.bit.cell")] {
        let path = format!("/assets/identities/{standard}/items?limit=50");
        if let Some(list) = answer(&app, &path, &mut wrong).await {
            let rows = rows_of(&list, &alice_id());
            if rows.len() != 1 || rows[0]["name"] != name {
                wrong.push(format!("{path}: the item of the id: {rows:?}"));
            }
        }
    }

    // The id under the two standards that hold no item of it: not found.
    for path in [
        format!("/assets/identities/did/items/{alice}"),
        format!("/assets/identities/did/items/{alice}/activities"),
        format!("/assets/identities/did/items/{alice}/cell-versions"),
        format!("/assets/identities/bit-cell/items/{alice}"),
        format!("/assets/identities/bit-cell/items/{alice}/activities"),
        format!("/assets/identities/bit-cell/items/{alice}/cell-versions"),
    ] {
        let (status, body) = get_json(&app.app, &path).await;
        if status != StatusCode::NOT_FOUND {
            wrong.push(format!("{path}: {status} {body}, not 404"));
        }
    }

    // The `.bit` accounts' holder holds the three accounts' cells, the
    // `.bit` account `alice.bit`'s with its display.
    let path = format!("/addresses/{}/holdings", dotbit_lock_hash());
    if let Some(holdings) = answer(&app, &path, &mut wrong).await {
        if holdings["holdings"]["identity"] != 3 {
            wrong.push(format!("{path}: {holdings}"));
        }
    }
    let path = format!("/addresses/{}/cells?class=identity", dotbit_lock_hash());
    if let Some(cells) = answer(&app, &path, &mut wrong).await {
        let account = hex32(app.chain.tx_hash(ACCOUNT));
        let held = cells["data"].as_array().map_or(&[][..], Vec::as_slice);
        if !held.iter().any(|cell| {
            cell["txHash"] == account
                && cell["display"] == identity("dotbit", &alice_id(), Some(LABEL))
        }) {
            wrong.push(format!("{path}: no alice.bit cell: {cells}"));
        }
    }

    // The search: the name finds the `.cell` item.
    let path = format!("/search?q={LABEL}");
    if let Some(search) = answer(&app, &path, &mut wrong).await {
        let found = search["results"].as_array().is_some_and(|hits| {
            hits.iter().any(|hit| {
                hit["id"] == alice && hit["url"] == format!("/identities/dotcell/{alice}")
            })
        });
        if !found {
            wrong.push(format!("{path}: no .cell hit: {search}"));
        }
    }

    wrong
        .into_iter()
        .map(|line| format!("{written:?}, tip {tip}: {line}"))
        .collect()
}

/// What the API says at `tip` of the two `.bit` accounts of blocks 1 and 2
/// (rules 3 and 4).
async fn check_dotbit_fields_at(written: Written, tip: usize) -> Vec<String> {
    let app = app(written, tip).await;
    let mut wrong = Vec::new();

    // The account no witness names: no name, everywhere; its cells shown by
    // their display, which names it by its id alone.
    let path = format!("/assets/identities/dotbit/items/{}", hex(&NAMELESS));
    if let Some(item) = answer(&app, &path, &mut wrong).await {
        if !item["name"].is_null() {
            wrong.push(format!("{path}: name {}, not null", item["name"]));
        }
    }
    for tag in [NAMELESS_CREATED, NAMELESS_MOVED] {
        check_display(&app, tag, &identity("dotbit", &NAMELESS, None), &mut wrong).await;
    }
    let path = "/assets/identities/dotbit/items?limit=50".to_string();
    if let Some(list) = answer(&app, &path, &mut wrong).await {
        let rows = rows_of(&list, &NAMELESS);
        if rows.len() != 1 || !rows[0]["name"].is_null() {
            wrong.push(format!("{path}: the nameless account: {rows:?}"));
        }
    }
    let path = format!(
        "/assets/identities/dotbit/items/{}/protocol",
        hex(&NAMELESS)
    );
    answer(&app, &path, &mut wrong).await;

    // The account re-created without its witness: the name, `registeredAt`
    // and `status` its first witness stated.
    let path = format!("/assets/identities/dotbit/items/{}", hex(&KEPT));
    if let Some(item) = answer(&app, &path, &mut wrong).await {
        for (field, expected) in [
            ("name", serde_json::json!(KEPT_LABEL)),
            ("registeredAt", serde_json::json!(KEPT_REGISTERED_AT)),
            ("status", serde_json::json!(KEPT_STATUS)),
            (
                "txHash",
                serde_json::json!(hex32(app.chain.tx_hash(KEPT_MOVED))),
            ),
        ] {
            if item[field] != expected {
                wrong.push(format!("{path}: {field} {}, not {expected}", item[field]));
            }
        }
    }
    check_display(
        &app,
        KEPT_MOVED,
        &identity("dotbit", &KEPT, Some(KEPT_LABEL)),
        &mut wrong,
    )
    .await;
    wrong
        .into_iter()
        .map(|line| format!("{written:?}, tip {tip}: {line}"))
        .collect()
}

/// Rules 1, 2 and 4 through the API, over a store each sync path wrote, with
/// the `.cell` name burnt (tip 3) and registered again (tip 4) beside the
/// `.bit` account of its id. RED at 4535d291: the live-written store at tip 3
/// (the live path wrote the `.bit` account over the burnt name's row)
/// answered 500 "identity … standard mismatch" for the name's cell and its
/// transaction, 500 "identity collection index mismatch" for the `.cell`
/// list, 500 "asset cache warmup failed: invalid inventory aggregate" for the
/// search, 400 "Item is not a .cell name" for the name; the bulk sync stopped
/// at tip 3 (".bit account id collides with non-dotbit identity entry") and
/// the live path at tip 4 ("dotcell id collision").
#[tokio::test]
async fn an_id_two_identity_standards_hold_is_served_by_each_over_either_sync_path() {
    let mut wrong = Vec::new();
    for tip in [3, 4] {
        for written in [Written::Live, Written::Bulk] {
            wrong.extend(check_shared_id_at(written, tip).await);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Rules 3 and 4 through the API, over a store each sync path wrote: the
/// account no witness names is `name: null` on its item, in the list and in
/// its cells' display (it was its id in hex), and its protocol evidence
/// answers; the account re-created by a transaction without its
/// AccountCellData witness keeps the name, `registeredAt` and `status` its
/// first witness stated (they were the id in hex and absent). RED at
/// 4535d291 (both sync paths alike): `"name": "0x6b6b…6b"`,
/// `"name": "0x6c6c…6c"` (the account's id then), `registeredAt` and `status`
/// absent.
#[tokio::test]
async fn a_dotbit_account_is_named_only_by_a_witness_over_either_sync_path() {
    let mut wrong = Vec::new();
    for tip in [2, 4] {
        for written in [Written::Live, Written::Bulk] {
            wrong.extend(check_dotbit_fields_at(written, tip).await);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Tags of [`dotbit_first_fixture`].
const FIRST_ACCOUNT: u16 = 0x0901;
const SECOND_NAME: u16 = 0x0a01;
const ACCOUNT_MOVED: u16 = 0x0b01;
const ACCOUNT_BURNT: u16 = 0x0c01;

/// The other creation order: block 1 the `.bit` account `alice.bit`, block 2
/// the `.cell` name `alice.bit` while the account is live, block 3 the
/// account moved (re-created with its witness), block 4 the account burnt.
fn dotbit_first_fixture() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let witness = das_account_witness(&alice_id(), LABEL, 0, DOTBIT_STATUS);
    let account = tx(
        &mut c,
        FIRST_ACCOUNT,
        &[(GENESIS_CELLBASE, 0)],
        vec![
            account_cell(&alice_id(), Some(&witness), 1_000),
            plain(FUND - 1_001, 0x20),
        ],
        vec!["0x".to_string(), witness.clone()],
    );
    let b1 = c.block(1, 0, vec![account]);
    let name = tx(
        &mut c,
        SECOND_NAME,
        &[(GENESIS_CELLBASE, 1)],
        vec![dotcell_name(1_000), plain(FUND - 1_001, 0x21)],
        vec![records_witness(), "0x".to_string()],
    );
    let b2 = c.block(2, 0, vec![name]);
    let moved = tx(
        &mut c,
        ACCOUNT_MOVED,
        &[(FIRST_ACCOUNT, 0)],
        vec![account_cell(&alice_id(), Some(&witness), 999)],
        vec![witness.clone()],
    );
    let b3 = c.block(3, 0, vec![moved]);
    let burnt = tx(
        &mut c,
        ACCOUNT_BURNT,
        &[(ACCOUNT_MOVED, 0)],
        vec![plain(998, 0x22)],
        vec![],
    );
    let b4 = c.block(4, 0, vec![burnt]);
    (c, vec![genesis, b1, b2, b3, b4])
}

/// The `.bit` account first, then the `.cell` name of its id while the
/// account is live, then the account moved and burnt: over a store each sync
/// path wrote, at every tip from the name's block, each standard's routes
/// serve their own item, the name's cell its own display, and the account's
/// moves leave the name as it is. RED at 4535d291: both sync paths stopped
/// at the name ("identity id 0x631b…b044 already used by standard dotbit —
/// dotcell id collision").
#[tokio::test]
async fn a_dotbit_account_then_a_dotcell_name_of_its_id_are_each_served_over_either_sync_path() {
    let alice = hex(&alice_id());
    let mut wrong = Vec::new();
    for tip in 2..=4usize {
        for written in [Written::Live, Written::Bulk] {
            let app = app_over(written, dotbit_first_fixture(), tip).await;
            let mut here = Vec::new();
            let path = format!("/assets/identities/dotbit/items/{alice}");
            if let Some(item) = answer(&app, &path, &mut here).await {
                let (live, last) = match tip {
                    2 => (true, FIRST_ACCOUNT),
                    3 => (true, ACCOUNT_MOVED),
                    _ => (false, ACCOUNT_MOVED),
                };
                if item["name"] != LABEL || item["isLive"] != live {
                    here.push(format!("{path}: {item}"));
                }
                let versions = format!("/assets/identities/dotbit/items/{alice}/cell-versions");
                if let Some(body) = answer(&app, &versions, &mut here).await {
                    let last = hex32(app.chain.tx_hash(last));
                    if !body.to_string().contains(&last[2..]) {
                        here.push(format!("{versions}: no version of {last}: {body}"));
                    }
                }
            }
            for reference in [alice.clone(), LABEL.to_string()] {
                let path = format!("/assets/identities/dotcell/items/{reference}");
                if let Some(item) = answer(&app, &path, &mut here).await {
                    if item["identityId"] != alice
                        || item["name"] != "alice.bit.cell"
                        || item["isLive"] != true
                        || item["liveOutPoint"]["txHash"] != hex32(app.chain.tx_hash(SECOND_NAME))
                    {
                        here.push(format!("{path}: not the live .cell name alice.bit: {item}"));
                    }
                }
            }
            check_display(
                &app,
                FIRST_ACCOUNT,
                &identity("dotbit", &alice_id(), Some(LABEL)),
                &mut here,
            )
            .await;
            check_display(
                &app,
                SECOND_NAME,
                &identity("dotcell", &alice_id(), Some("alice.bit.cell")),
                &mut here,
            )
            .await;
            for path in [
                format!("/assets/identities/did/items/{alice}"),
                format!("/assets/identities/bit-cell/items/{alice}"),
            ] {
                let (status, body) = get_json(&app.app, &path).await;
                if status != StatusCode::NOT_FOUND {
                    here.push(format!("{path}: {status} {body}, not 404"));
                }
            }
            wrong.extend(
                here.into_iter()
                    .map(|line| format!("{written:?}, tip {tip}: {line}")),
            );
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Only the `.bit` account `alice.bit` exists: the id under every other
/// standard is not found (404), in the item, activities, children and history
/// endpoints alike. RED at 4535d291: 400 "Item is not a …" / "Item standard
/// mismatch" (the row under the bare id was the `.bit` one).
#[tokio::test]
async fn an_id_under_a_standard_that_has_no_item_of_it_is_not_found() {
    let app = app(Written::Live, 3).await;
    let alice = hex(&alice_id());
    let mut wrong = Vec::new();
    answer(
        &app,
        &format!("/assets/identities/dotbit/items/{alice}"),
        &mut wrong,
    )
    .await;
    for path in [
        format!("/assets/identities/did/items/{alice}"),
        format!("/assets/identities/did/items/{alice}/activities"),
        format!("/assets/identities/did/items/{alice}/cell-versions"),
        format!("/assets/identities/bit-cell/items/{alice}"),
        format!("/assets/identities/bit-cell/items/{alice}/activities"),
        format!("/assets/identities/bit-cell/items/{alice}/cell-versions"),
        format!("/assets/identities/bit-cell/items/{}", hex(&KEPT)),
        format!("/assets/identities/dotcell/items/{}", hex(&KEPT)),
        format!("/assets/identities/dotcell/items/{}/children", hex(&KEPT)),
        format!("/assets/identities/dotcell/items/{}/activities", hex(&KEPT)),
        format!(
            "/assets/identities/dotcell/items/{}/cell-versions",
            hex(&KEPT)
        ),
    ] {
        let (status, body) = get_json(&app.app, &path).await;
        if status != StatusCode::NOT_FOUND {
            wrong.push(format!("{path}: {status} {body}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The rows the API reads: no `identity_data` key is a bare id (each is the
/// standard's byte and the id), and the two items of one id are two rows.
#[tokio::test]
async fn the_two_items_of_one_id_are_two_identity_rows_keyed_by_their_standard() {
    let domain_dir = tempfile::tempdir().unwrap();
    let append_dir = tempfile::tempdir().unwrap();
    let domain = Arc::new(CkbadgerStore::open_domain(domain_dir.path()).unwrap());
    let append = Arc::new(CkbadgerStore::open_append_only(append_dir.path()).unwrap());
    domain
        .set_genesis_baseline(&ckbadger_store::GenesisBaseline {
            total_issuance: GENESIS_C as i128,
            burnt: 0,
            virtual_occupied: 0,
        })
        .unwrap();
    domain
        .set_secondary_epoch_reward(SECONDARY_EPOCH_REWARD)
        .unwrap();
    let (_, blocks) = fixture();
    ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(&domain, &append, &blocks)
        .unwrap();
    let keys: Vec<Vec<u8>> = domain
        .iterator_cf(domain.cf_identity_data(), rocksdb::IteratorMode::Start)
        .map(|row| row.unwrap().0.to_vec())
        .collect();
    let with = |byte: u8, id: &[u8]| [&[byte][..], id].concat();
    assert_eq!(
        keys,
        vec![
            with(0x01, &alice_id()),
            with(0x01, &NAMELESS),
            with(0x01, &KEPT),
            with(0x04, &alice_id()),
        ],
        "the .bit accounts under 0x01, the .cell name under 0x04"
    );
}

/// A did:ckb item's id (its 32-byte type args), which a `.bit Cell` under
/// the `.bit Cell` binary's data-hash pair also takes as its args.
const SHARED_32: [u8; 32] = [0x5e; 32];
const DID_TX: u16 = 0x0d01;
const BIT_CELL_TX: u16 = 0x0e01;
const DID_MOVED: u16 = 0x0f01;
/// The mainnet `.bit Cell` binary (`docs/metadata/scripts/bit-cell.toml`
/// `version_hash`): its contract validates no cell under it by a data hash
/// type (re-sync round E, rule 2), so such a cell is an ordinary cell.
const BIT_CELL_BINARY: &str = "0x45721f0b3b48458087f4316410c4118d4d58b20b9de408073f8f59c745e1d6cd";
/// The mainnet `.bit Cell` Type ID (`bit-cell.toml` `canonical_ref_hash`).
const BIT_CELL_TYPE_ID: &str = "0xcfba73b58b6f30e70caed8a999748781b164ef9a1e218424a6fb55ebf641cb33";
/// A current mainnet `.bit Cell`'s data (`888899.bit`).
const REAL_BIT_CELL_DATA: &str = "6400000010000000140000004000000000000000280000000001ffd4c1648c7831e9751abc387717ac92ccd8bb4bb268eb69000000003838383839392e62697420000000cff856f49d7a01d48c6a167b5f1bf974d31c375548eea3cf63145a233929f938";

/// Where each item's current cell is, by fixture.
struct DidAndBitCell {
    did_current: (u16, i16),
    bit_cell_current: (u16, i16),
}

/// 1: a did:ckb item of id [`SHARED_32`] (owner 0x0a). Then a `.bit Cell`
/// whose args are that id, under its `type` pair (`by_type`) or under the
/// binary's `data1` pair (owner 0x0b), and the did:ckb item moved to owner
/// 0x0c:
/// - `together`: block 2, ONE transaction does both (output 0 the `.bit Cell`,
///   output 1 the did:ckb item);
/// - else: block 2 creates the `.bit Cell`, block 3 moves the did:ckb item.
fn did_and_bit_cell_fixture(
    together: bool,
    by_type: bool,
) -> ((Chain, Vec<BlockResponseWithCycles>), DidAndBitCell) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let did_type = Script {
        code_hash: crate::api_layout_pins::DID_CKB_CODE_HASH.to_string(),
        hash_type: "type".to_string(),
        args: hex(&SHARED_32),
    };
    let bit_cell = crate::api_layout_pins::typed(
        1_000,
        0x0b,
        Script {
            code_hash: if by_type {
                BIT_CELL_TYPE_ID
            } else {
                BIT_CELL_BINARY
            }
            .to_string(),
            hash_type: if by_type { "type" } else { "data1" }.to_string(),
            args: hex(&SHARED_32),
        },
        &hex::decode(REAL_BIT_CELL_DATA).unwrap(),
    );
    let did = tx(
        &mut c,
        DID_TX,
        &[(GENESIS_CELLBASE, 0)],
        vec![
            crate::api_layout_pins::typed(1_000, 0x0a, did_type.clone(), b"did"),
            plain(FUND - 1_001, 0x20),
        ],
        vec![],
    );
    let b1 = c.block(1, 0, vec![did]);
    let moved_did = crate::api_layout_pins::typed(999, 0x0c, did_type, b"did");
    if together {
        let both = tx(
            &mut c,
            DID_MOVED,
            &[(DID_TX, 0), (GENESIS_CELLBASE, 1)],
            vec![bit_cell, moved_did, plain(FUND - 1_000, 0x21)],
            vec![],
        );
        let b2 = c.block(2, 0, vec![both]);
        return (
            (c, vec![genesis, b1, b2]),
            DidAndBitCell {
                did_current: (DID_MOVED, 1),
                bit_cell_current: (DID_MOVED, 0),
            },
        );
    }
    let created = tx(
        &mut c,
        BIT_CELL_TX,
        &[(GENESIS_CELLBASE, 1)],
        vec![bit_cell, plain(FUND - 1_001, 0x21)],
        vec![],
    );
    let b2 = c.block(2, 0, vec![created]);
    let moved = tx(&mut c, DID_MOVED, &[(DID_TX, 0)], vec![moved_did], vec![]);
    let b3 = c.block(3, 0, vec![moved]);
    (
        (c, vec![genesis, b1, b2, b3]),
        DidAndBitCell {
            did_current: (DID_MOVED, 0),
            bit_cell_current: (BIT_CELL_TX, 0),
        },
    )
}

/// Re-sync round D, round 2, R5 (and R6: both items of the shared id in one
/// transaction): the by-id out-point index keeps each identity standard's
/// rows apart, as `identity_data` does. A did:ckb item and a `.bit Cell` of
/// one id are each served by their standard's readers by id (the item, its
/// versions and evidence, its activities, the `.bit Cell` list's live out
/// points, the holders' identity cells, each collection's feed and its
/// `collectionContext`), over a store each sync path wrote, created in two
/// blocks and in one transaction. RED at bb4d957c: kind `0x01` held both
/// standards' rows under the one id, so the readers by id took the other
/// standard's cell for their own (500s; activities of the other item).
///
/// RE-PINNED (re-sync round E, rule 2): the `.bit Cell` is under its `type`
/// pair. Under its binary's `data1` pair, the one way a chain reached the
/// shape while that pair was the protocol's, it is an ordinary cell now
/// ([`a_bit_cell_shaped_cell_under_the_binary_is_no_identity_beside_a_did_ckb_item_of_its_id`]);
/// by the validated pairs the two ids are Type IDs, equal only by a hash
/// collision, so this holds the readers on rows no chain reaches.
#[tokio::test]
async fn a_did_ckb_item_and_a_bit_cell_of_one_id_are_each_served_by_their_standard() {
    let id = hex(&SHARED_32);
    let mut wrong = Vec::new();
    for together in [false, true] {
        for written in [Written::Live, Written::Bulk] {
            let (fixture, at) = did_and_bit_cell_fixture(together, true);
            let tip = fixture.1.len() - 1;
            let app = app_over(written, fixture, tip).await;
            let mut here = Vec::new();
            let did_tx = hex32(app.chain.tx_hash(at.did_current.0));
            let bit_cell_tx = hex32(app.chain.tx_hash(at.bit_cell_current.0));
            for (path, (tx, output)) in [
                (
                    format!("/assets/identities/did/items/{id}"),
                    (&did_tx, at.did_current.1),
                ),
                (
                    format!("/assets/identities/bit-cell/items/{id}"),
                    (&bit_cell_tx, at.bit_cell_current.1),
                ),
            ] {
                if let Some(item) = answer(&app, &path, &mut here).await {
                    if item["txHash"] != **tx || item["outputIndex"] != output {
                        here.push(format!("{path}: {item}"));
                    }
                }
            }
            for (standard, collection, txs, change) in [
                (
                    "did",
                    "did_ckb",
                    vec![hex32(app.chain.tx_hash(DID_TX)), did_tx.clone()],
                    ("transfer", "transferred"),
                ),
                (
                    "bit-cell",
                    "bit_cell",
                    vec![bit_cell_tx.clone()],
                    ("mint", "minted"),
                ),
            ] {
                let path = format!("/assets/identities/{standard}/items/{id}/cell-versions");
                if let Some(body) = answer(&app, &path, &mut here).await {
                    let listed: Vec<String> = body["data"]
                        .as_array()
                        .map(|rows| rows.iter().map(|r| r["txHash"].to_string()).collect())
                        .unwrap_or_default();
                    if body["total"] != txs.len()
                        || !txs.iter().all(|tx| listed.contains(&format!("\"{tx}\"")))
                    {
                        here.push(format!("{path}: {body}"));
                    }
                }
                let path = format!("/assets/identities/{standard}/items/{id}/protocol");
                answer(&app, &path, &mut here).await;
                let path = format!("/assets/identities/{standard}/items/{id}/activities");
                if let Some(body) = answer(&app, &path, &mut here).await {
                    let rows = body["data"].as_array().map(Vec::len).unwrap_or(0);
                    if rows != txs.len() {
                        here.push(format!("{path}: {rows} rows, not {}: {body}", txs.len()));
                    }
                }
                // The collection's feed: the row of the item's current
                // transaction says what it did to THIS collection's item.
                let path = format!("/assets/identities/{collection}/activity-feed");
                if let Some(page) = answer(&app, &path, &mut here).await {
                    let current = txs.last().unwrap();
                    let row = page["data"]
                        .as_array()
                        .and_then(|rows| rows.iter().find(|row| row["txHash"] == **current));
                    let expected = serde_json::json!({
                        "action": change.0,
                        "minted": u32::from(change.0 == "mint"),
                        "burned": 0,
                        "transferred": u32::from(change.0 == "transfer"),
                        "remadeSameLock": 0,
                        "updated": 0,
                        "unread": 0,
                        "items": [{"id": id, "change": change.1}],
                    });
                    if row.map(|row| &row["collectionContext"]) != Some(&expected) {
                        here.push(format!("{path}: the row of {current}: {page}"));
                    }
                }
            }
            let path = "/assets/identities/bit_cell/items?limit=50".to_string();
            if let Some(list) = answer(&app, &path, &mut here).await {
                let rows = rows_of(&list, &SHARED_32);
                if rows.len() != 1 || rows[0]["txHash"] != bit_cell_tx {
                    here.push(format!("{path}: the .bit Cell: {rows:?}"));
                }
            }
            for (owner, tx) in [(0x0bu8, &bit_cell_tx), (0x0c, &did_tx)] {
                let path = format!("/addresses/{}/cells?class=identity", lock_hash(owner));
                if let Some(cells) = answer(&app, &path, &mut here).await {
                    let held = cells["data"].as_array().map_or(&[][..], Vec::as_slice);
                    if held.len() != 1 || held[0]["txHash"] != **tx {
                        here.push(format!("{path}: {cells}"));
                    }
                }
            }
            let shape = if together {
                "one transaction"
            } else {
                "two blocks"
            };
            wrong.extend(
                here.into_iter()
                    .map(|line| format!("{shape}, {written:?}: {line}")),
            );
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Re-sync round E, rule 2: the `.bit Cell`-shaped cell under the binary's
/// `data1` pair beside a did:ckb item of its id is an ordinary cell over
/// either sync path, created in two blocks and in one transaction: no `.bit
/// Cell` item of the id (404) and none in the `.bit Cell` list, its holder
/// holds no identity cell, the cell has no display; the did:ckb item is
/// served as it is alone.
#[tokio::test]
async fn a_bit_cell_shaped_cell_under_the_binary_is_no_identity_beside_a_did_ckb_item_of_its_id() {
    let id = hex(&SHARED_32);
    let mut wrong = Vec::new();
    for together in [false, true] {
        for written in [Written::Live, Written::Bulk] {
            let (fixture, at) = did_and_bit_cell_fixture(together, false);
            let tip = fixture.1.len() - 1;
            let app = app_over(written, fixture, tip).await;
            let mut here = Vec::new();
            let did_tx = hex32(app.chain.tx_hash(at.did_current.0));
            let cell_tx = hex32(app.chain.tx_hash(at.bit_cell_current.0));
            let path = format!("/assets/identities/did/items/{id}");
            if let Some(item) = answer(&app, &path, &mut here).await {
                if item["txHash"] != did_tx || item["outputIndex"] != at.did_current.1 {
                    here.push(format!("{path}: {item}"));
                }
            }
            let path = format!("/assets/identities/bit-cell/items/{id}");
            let (status, body) = get_json(&app.app, &path).await;
            if status != StatusCode::NOT_FOUND {
                here.push(format!("{path}: {status} {body}"));
            }
            // The chain holds no `.bit Cell`: the standard has no collection.
            let path = "/assets/identities/bit_cell/items?limit=50".to_string();
            let (status, body) = get_json(&app.app, &path).await;
            if status != StatusCode::NOT_FOUND {
                here.push(format!("{path}: {status} {body}"));
            }
            let path = format!("/addresses/{}/cells?class=identity", lock_hash(0x0b));
            if let Some(cells) = answer(&app, &path, &mut here).await {
                if cells["data"].as_array().is_none_or(|rows| !rows.is_empty()) {
                    here.push(format!("{path}: {cells}"));
                }
            }
            let path = format!("/cells/{cell_tx}/{}", at.bit_cell_current.1);
            if let Some(cell) = answer(&app, &path, &mut here).await {
                if !cell["display"].is_null() {
                    here.push(format!("{path}: {}", cell["display"]));
                }
            }
            let shape = if together {
                "one transaction"
            } else {
                "two blocks"
            };
            wrong.extend(
                here.into_iter()
                    .map(|line| format!("{shape}, {written:?}: {line}")),
            );
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The `.bit` account id of `account`: the first 20 bytes of the blake2b
/// (CKB personalization) of the name (the DAS definition).
fn dotbit_account_id_of(account: &str) -> [u8; 20] {
    ckb_hash::blake2b_256(account.as_bytes())[..20]
        .try_into()
        .unwrap()
}

const MISNAMED: u16 = 0x1101;
const DUPLICATED: u16 = 0x1102;

/// 1: `right.bit`'s id created by a transaction whose AccountCellData
/// witness names it `wrong.bit` (tx [`MISNAMED`]); `twin.bit` created by one
/// that carries its AccountCellData witness twice, byte for byte (tx
/// [`DUPLICATED`]: the shape of mainnet's `force_recover_account_status`,
/// e.g. tx 0x611c002c…c075).
fn witness_reading_fixture() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let right = dotbit_account_id_of("right.bit");
    let misnamed_witness = das_account_witness(&right, "wrong.bit", 1_700_000_000, 1);
    let misnamed = tx(
        &mut c,
        MISNAMED,
        &[(GENESIS_CELLBASE, 0)],
        vec![
            account_cell(&right, Some(&misnamed_witness), 1_000),
            plain(FUND - 1_001, 0x20),
        ],
        vec![misnamed_witness.clone()],
    );
    let twin = dotbit_account_id_of("twin.bit");
    let twin_witness = das_account_witness(&twin, "twin.bit", 1_700_000_000, 153);
    let duplicated = tx(
        &mut c,
        DUPLICATED,
        &[(GENESIS_CELLBASE, 1)],
        vec![
            account_cell(&twin, Some(&twin_witness), 1_000),
            plain(FUND - 1_001, 0x21),
        ],
        vec![twin_witness.clone(), twin_witness],
    );
    let b1 = c.block(1, 0, vec![misnamed, duplicated]);
    (c, vec![genesis, b1])
}

/// Re-sync round D, round 2, R2: the API's protocol evidence reads a `.bit`
/// account's AccountCellData by the index's one read, so the item page's
/// title and its evidence come from one reading.
/// (a) A witness whose name does not hash to the id is not this account's
///     name: not the item's name, not its evidence's.
/// (b) The protocol route reads the entity the index reads; a transaction
///     that carries the entity twice (byte for byte) is read, as the index
///     reads it.
/// RED at 8f719f77: the index named `right.bit`'s id `wrong.bit` and its
/// evidence said `wrong.bit`; the evidence of `twin.bit` was
/// `witnessUnreadable` ("duplicate .bit new witness for output 0") while its
/// row was named and stated status 153.
#[tokio::test]
async fn a_dotbit_accounts_evidence_is_the_one_reading_of_its_witness() {
    let right = hex(&dotbit_account_id_of("right.bit"));
    let twin = hex(&dotbit_account_id_of("twin.bit"));
    let mut wrong = Vec::new();
    for written in [Written::Live, Written::Bulk] {
        let app = app_over(written, witness_reading_fixture(), 1).await;
        let mut here = Vec::new();
        let path = format!("/assets/identities/dotbit/items/{right}");
        if let Some(item) = answer(&app, &path, &mut here).await {
            for field in ["name", "registeredAt", "status"] {
                if !item[field].is_null() {
                    here.push(format!("{path}: {field} {}, not null", item[field]));
                }
            }
        }
        let path = format!("/assets/identities/dotbit/items/{right}/protocol");
        if let Some(body) = answer(&app, &path, &mut here).await {
            let decoded = &body["versions"][0]["decoded"];
            if decoded["witnessUnreadable"].is_null() || !decoded["account"].is_null() {
                here.push(format!("{path}: {decoded}"));
            }
        }
        let path = format!("/assets/identities/dotbit/items/{twin}");
        if let Some(item) = answer(&app, &path, &mut here).await {
            if item["name"] != "twin.bit" || item["status"] != 153 {
                here.push(format!("{path}: {item}"));
            }
        }
        let path = format!("/assets/identities/dotbit/items/{twin}/protocol");
        if let Some(body) = answer(&app, &path, &mut here).await {
            let decoded = &body["versions"][0]["decoded"];
            if !decoded["witnessUnreadable"].is_null()
                || decoded["account"] != "twin.bit"
                || decoded["status"] != 153
                || decoded["registeredAt"] != "1700000000"
            {
                here.push(format!("{path}: {decoded}"));
            }
        }
        wrong.extend(here.into_iter().map(|line| format!("{written:?}: {line}")));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---------------------------------------------------------------------------
// Re-sync round D, round 2, R6: the orders and moves round 1 left unheld
// through the API, and the answers after a rollback
// ---------------------------------------------------------------------------

const ORDER_NAME: u16 = 0x1201;
const ORDER_ACCOUNT: u16 = 0x1301;
const ORDER_NAME_MOVED: u16 = 0x1401;
const ORDER_ACCOUNT_BURNT: u16 = 0x1501;
const ORDER_ACCOUNT_AGAIN: u16 = 0x1701;
/// The `.cell` name's owner after its transfer.
const NEW_DOTCELL_OWNER: u8 = 0x06;

/// What one block of an order fixture does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OrderStep {
    /// The `.cell` name `alice.bit` registered (tag [`ORDER_NAME`]).
    Name,
    /// The `.bit` account `alice.bit` registered ([`ORDER_ACCOUNT`]), or
    /// registered again ([`ORDER_ACCOUNT_AGAIN`]).
    Account,
    /// The name moved to [`NEW_DOTCELL_OWNER`] ([`ORDER_NAME_MOVED`]).
    NameMoved,
    /// The account burnt ([`ORDER_ACCOUNT_BURNT`]).
    AccountBurnt,
}

/// The two orders round 1 held through the API only on the parity runner:
/// - `.cell` first, live: the name, then the account while the name lives,
///   then the name's transfer, then the account burnt;
/// - `.bit` first, burnt: the account, burnt, then the name, then the account
///   registered again.
const CELL_FIRST_LIVE: [OrderStep; 4] = [
    OrderStep::Name,
    OrderStep::Account,
    OrderStep::NameMoved,
    OrderStep::AccountBurnt,
];
const BIT_FIRST_BURNT: [OrderStep; 4] = [
    OrderStep::Account,
    OrderStep::AccountBurnt,
    OrderStep::Name,
    OrderStep::Account,
];

/// The chain of `steps`, block n + 1 doing step n in one transaction.
fn order_fixture(steps: &[OrderStep]) -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let mut blocks = vec![c.block(0, 0, vec![])];
    let witness = das_account_witness(&alice_id(), LABEL, 0, DOTBIT_STATUS);
    let mut account_registered = false;
    let mut live_account: Option<u16> = None;
    let mut live_name: Option<u16> = None;
    for (index, step) in steps.iter().enumerate() {
        let n = index as u64 + 1;
        let funding = (GENESIS_CELLBASE, index as u32);
        let transaction = match step {
            OrderStep::Name => {
                live_name = Some(ORDER_NAME);
                tx(
                    &mut c,
                    ORDER_NAME,
                    &[funding],
                    vec![dotcell_name(1_000), plain(FUND - 1_001, 0x20 + n as u8)],
                    vec![records_witness(), "0x".to_string()],
                )
            }
            OrderStep::Account => {
                let tag = if account_registered {
                    ORDER_ACCOUNT_AGAIN
                } else {
                    ORDER_ACCOUNT
                };
                account_registered = true;
                live_account = Some(tag);
                tx(
                    &mut c,
                    tag,
                    &[funding],
                    vec![
                        account_cell(&alice_id(), Some(&witness), 1_000),
                        plain(FUND - 1_001, 0x20 + n as u8),
                    ],
                    vec!["0x".to_string(), witness.clone()],
                )
            }
            OrderStep::NameMoved => {
                let from = live_name.replace(ORDER_NAME_MOVED).expect("a live name");
                tx(
                    &mut c,
                    ORDER_NAME_MOVED,
                    &[(from, 0)],
                    vec![dotcell_name_owned(999, NEW_DOTCELL_OWNER)],
                    vec![records_witness()],
                )
            }
            OrderStep::AccountBurnt => {
                let from = live_account.take().expect("a live account");
                tx(
                    &mut c,
                    ORDER_ACCOUNT_BURNT,
                    &[(from, 0)],
                    vec![plain(999, 0x2f)],
                    vec![],
                )
            }
        };
        blocks.push(c.block(n, 0, vec![transaction]));
    }
    (c, blocks)
}

/// What the API must say of the two items after `steps`: each item's
/// detail (404 before its creation; live or not; its current cell), its
/// versions, and the id under the two other standards not found.
async fn check_order_at(app: &App, steps: &[OrderStep], wrong: &mut Vec<String>) {
    let alice = hex(&alice_id());
    let mut account: Option<(bool, u16, usize)> = None;
    let mut name: Option<(bool, u16, usize)> = None;
    for step in steps {
        match step {
            OrderStep::Name => name = Some((true, ORDER_NAME, 1)),
            OrderStep::NameMoved => {
                let (_, _, versions) = name.expect("a name");
                name = Some((true, ORDER_NAME_MOVED, versions + 1));
            }
            OrderStep::Account => {
                let (tag, versions) = match account {
                    Some((_, _, versions)) => (ORDER_ACCOUNT_AGAIN, versions + 1),
                    None => (ORDER_ACCOUNT, 1),
                };
                account = Some((true, tag, versions));
            }
            OrderStep::AccountBurnt => {
                let (_, tag, versions) = account.expect("an account");
                account = Some((false, tag, versions));
            }
        }
    }
    let path = format!("/assets/identities/dotbit/items/{alice}");
    match account {
        None => {
            let (status, body) = get_json(&app.app, &path).await;
            if status != StatusCode::NOT_FOUND {
                wrong.push(format!("{path}: {status} {body}, not 404"));
            }
        }
        Some((live, tag, versions)) => {
            if let Some(item) = answer(app, &path, wrong).await {
                if item["name"] != LABEL || item["isLive"] != live {
                    wrong.push(format!("{path}: {item}"));
                }
                if live && item["txHash"] != hex32(app.chain.tx_hash(tag)) {
                    wrong.push(format!(
                        "{path}: txHash {}, not tag {tag:#x}",
                        item["txHash"]
                    ));
                }
            }
            let path = format!("{path}/cell-versions");
            if let Some(body) = answer(app, &path, wrong).await {
                if body["total"] != versions {
                    wrong.push(format!(
                        "{path}: {} versions, not {versions}",
                        body["total"]
                    ));
                }
            }
            answer(
                app,
                &format!("/assets/identities/dotbit/items/{alice}/protocol"),
                wrong,
            )
            .await;
        }
    }
    let path = format!("/assets/identities/dotcell/items/{alice}");
    match name {
        None => {
            let (status, body) = get_json(&app.app, &path).await;
            if status != StatusCode::NOT_FOUND {
                wrong.push(format!("{path}: {status} {body}, not 404"));
            }
        }
        Some((live, tag, versions)) => {
            if let Some(item) = answer(app, &path, wrong).await {
                if item["name"] != "alice.bit.cell"
                    || item["isLive"] != live
                    || item["liveOutPoint"]["txHash"] != hex32(app.chain.tx_hash(tag))
                {
                    wrong.push(format!("{path}: not the live name of tag {tag:#x}: {item}"));
                }
            }
            let path = format!("{path}/cell-versions");
            if let Some(body) = answer(app, &path, wrong).await {
                if body["total"] != versions {
                    wrong.push(format!(
                        "{path}: {} versions, not {versions}",
                        body["total"]
                    ));
                }
            }
            let path = format!("/assets/identities/dotcell/items/{alice}/activities");
            if let Some(body) = answer(app, &path, wrong).await {
                let rows = body["data"].as_array().map(Vec::len).unwrap_or(0);
                if rows != versions {
                    wrong.push(format!("{path}: {rows} rows, not {versions}"));
                }
            }
        }
    }
    for path in [
        format!("/assets/identities/did/items/{alice}"),
        format!("/assets/identities/bit-cell/items/{alice}"),
    ] {
        let (status, body) = get_json(&app.app, &path).await;
        if status != StatusCode::NOT_FOUND {
            wrong.push(format!("{path}: {status} {body}, not 404"));
        }
    }
}

/// R6: the `.cell`-first-live order (with the name's transfer to a new
/// owner) and the `.bit`-first-burnt order through the API, at every tip,
/// over a store each sync path wrote.
#[tokio::test]
async fn the_other_orders_of_one_id_and_the_names_transfer_are_served_by_their_standard() {
    let mut wrong = Vec::new();
    for (order, steps) in [
        ("cell first, live", CELL_FIRST_LIVE),
        ("bit first, burnt", BIT_FIRST_BURNT),
    ] {
        for tip in 1..=steps.len() {
            for written in [Written::Live, Written::Bulk] {
                let app = app_over(written, order_fixture(&steps), tip).await;
                let mut here = Vec::new();
                check_order_at(&app, &steps[..tip], &mut here).await;
                wrong.extend(
                    here.into_iter()
                        .map(|line| format!("{order}, {written:?}, tip {tip}: {line}")),
                );
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The paths whose answers a rollback must leave as a store synced to the
/// block it rolled back to has them.
fn rollback_paths() -> Vec<String> {
    let alice = hex(&alice_id());
    let mut paths = Vec::new();
    for standard in ["dotbit", "dotcell"] {
        for tail in ["", "/cell-versions", "/protocol", "/activities"] {
            paths.push(format!("/assets/identities/{standard}/items/{alice}{tail}"));
        }
        paths.push(format!("/assets/identities/{standard}/items?limit=50"));
        paths.push(format!("/assets/identities/{standard}/activity-feed"));
        // Re-sync round E, round 4, J5: the collection's transactions feed too.
        paths.push(format!("/assets/identities/{standard}/transactions"));
    }
    for owner in [DOTBIT_OWNER, DOTCELL_OWNER, NEW_DOTCELL_OWNER] {
        paths.push(format!(
            "/addresses/{}/cells?class=identity",
            lock_hash(owner)
        ));
    }
    paths.push(format!(
        "/addresses/{}/cells?class=identity",
        dotbit_lock_hash()
    ));
    paths
}

/// The status a path of [`rollback_paths`] answers after `steps`: an item's
/// routes and its standard's list and feed 200 once the standard has created
/// the item (burnt or not), 404 before (no item, no collection); an
/// address's cells 200.
fn rollback_path_status(path: &str, steps: &[OrderStep]) -> StatusCode {
    let created = |step: OrderStep| steps.contains(&step);
    let exists = if path.starts_with("/assets/identities/dotbit/") {
        created(OrderStep::Account)
    } else if path.starts_with("/assets/identities/dotcell/") {
        created(OrderStep::Name)
    } else {
        true
    };
    if exists {
        StatusCode::OK
    } else {
        StatusCode::NOT_FOUND
    }
}

/// R6: the answers after a rollback. Each order synced to its tip (live; or
/// the bulk sync to block 1, then live) and rolled back (the production
/// rollback) to every earlier block answers every path as a store synced to
/// that block by the same path does: status and body.
#[tokio::test]
async fn the_answers_after_a_rollback_are_those_of_the_block_rolled_back_to() {
    let mut wrong = Vec::new();
    for (order, steps) in [
        ("cell first, live", CELL_FIRST_LIVE),
        ("bit first, burnt", BIT_FIRST_BURNT),
    ] {
        let tip = steps.len();
        for written in [Written::Live, Written::Bulk] {
            for back_to in 1..tip {
                let rolled =
                    app_over_rolled_back(written, order_fixture(&steps), tip, Some(back_to)).await;
                let direct = app_over(written, order_fixture(&steps), back_to).await;
                let mut here = Vec::new();
                check_order_at(&rolled, &steps[..back_to], &mut here).await;
                for path in rollback_paths() {
                    let (status, body) = get_json(&rolled.app, &path).await;
                    let (expected_status, expected) = get_json(&direct.app, &path).await;
                    if (status, &body) != (expected_status, &expected) {
                        here.push(format!(
                            "{path}: {status} {body}, not {expected_status} {expected}"
                        ));
                    }
                    // Each path's own status, not only the two stores alike
                    // (re-sync round E, round 2, F2: two equal 500s fail).
                    let shape = rollback_path_status(&path, &steps[..back_to]);
                    if status != shape {
                        here.push(format!(
                            "{path}: {status} {body}, not the {shape} its shape means"
                        ));
                    }
                }
                wrong.extend(here.into_iter().map(|line| {
                    format!("{order}, {written:?}, {tip} rolled back to {back_to}: {line}")
                }));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

const BIT_CELLS: u16 = 0x1801;

/// A `.bit Cell` (current layout: a `SporeData` table whose content is
/// `[0, 1, witness_hash(20), expired_at(8), account]`) naming `account`,
/// under the mainnet `.bit Cell` type with the 32-byte identity id `id`.
fn bit_cell_naming(id: [u8; 32], account: &str, owner: u8) -> (CellOutput, String) {
    let mut content = vec![0u8, 1];
    content.extend_from_slice(&[0x77; 20]);
    content.extend_from_slice(&4_102_444_800u64.to_le_bytes());
    content.extend_from_slice(account.as_bytes());
    let data = molecule_table(&[molecule_bytes(b""), molecule_bytes(&content), Vec::new()]);
    crate::api_layout_pins::typed(
        500,
        owner,
        Script {
            code_hash: ckbadger_indexer::parser::bit_cell::BIT_CELL_CODE_HASH_MAINNET.to_string(),
            hash_type: "type".to_string(),
            args: hex(&id),
        },
        &data,
    )
}

/// Block 1: the `.cell` name `alice.bit` (the id `alice.bit`'s, which no `.bit`
/// account holds here) and the `.bit` account `kept.bit` with its witness;
/// block 2: a `.bit Cell` naming `alice.bit` and one naming `kept.bit`.
fn verify_fixture() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let name = tx(
        &mut c,
        ORDER_NAME,
        &[(GENESIS_CELLBASE, 0)],
        vec![dotcell_name(1_000), plain(FUND - 1_001, 0x20)],
        vec![records_witness(), "0x".to_string()],
    );
    let kept_witness = das_account_witness(&KEPT, KEPT_LABEL, KEPT_REGISTERED_AT, KEPT_STATUS);
    let kept = tx(
        &mut c,
        KEPT_CREATED,
        &[(GENESIS_CELLBASE, 1)],
        vec![
            account_cell(&KEPT, Some(&kept_witness), 1_000),
            plain(FUND - 1_001, 0x21),
        ],
        vec!["0x".to_string(), kept_witness],
    );
    let b1 = c.block(1, 0, vec![name, kept]);
    let bit_cells = tx(
        &mut c,
        BIT_CELLS,
        &[(GENESIS_CELLBASE, 2)],
        vec![
            bit_cell_naming([0x7a; 32], LABEL, 0x0a),
            bit_cell_naming([0x7b; 32], KEPT_LABEL, 0x0b),
            plain(FUND - 1_001, 0x22),
        ],
        vec![],
    );
    let b2 = c.block(2, 0, vec![bit_cells]);
    (c, vec![genesis, b1, b2])
}

/// R6: verify's `bit_cell_account_index_consistency` at a 404. A `.bit Cell`
/// names `alice.bit`, whose id only the `.cell` name `alice.bit` holds: the
/// `.bit` detail of that id is 404 (the id under a standard with no item of
/// it), which the check takes as an account with no `.bit` identity and
/// names, not as a failure; beside it a `.bit Cell` naming `kept.bit`, which
/// the account's `bitCells` lists. Over a store each sync path wrote.
#[tokio::test]
async fn verify_bit_cell_account_index_consistency_takes_a_404_as_no_account() {
    use ckbadger_indexer::verify::{
        api_checks::BitCellAccountIndexConsistency,
        checks::{Check, CheckContext, CheckStatus, ProgressReporter},
    };
    for written in [Written::Live, Written::Bulk] {
        let app = app_over(written, verify_fixture(), 2).await;
        let alice = hex(&alice_id());
        let (status, body) = get_json(
            &app.app,
            &format!("/assets/identities/dotbit/items/{alice}"),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{written:?}: {body}");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = app.app.clone();
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let result = tokio::task::spawn_blocking(move || {
            let ctx = CheckContext {
                network: ckbadger_common::hardfork::NETWORK_MAINNET,
                api_url: format!("http://{address}/api/v1"),
                rpc_url: None,
                explorer_url: None,
                http: reqwest::blocking::Client::new(),
                sample_count: 10,
                seed: 42,
                tolerance: 0.001,
                cache_dir: None,
                entities: Vec::new(),
                verify_source_path: None,
                evidence_dir: None,
                entity_budget: Default::default(),
                source_profile: std::sync::Mutex::new(None),
            };
            BitCellAccountIndexConsistency.run(&ctx, &ProgressReporter::new(None))
        })
        .await
        .unwrap();
        server.abort();
        let _ = server.await;
        let result = result.unwrap_or_else(|e| panic!("{written:?}: {e:#}"));
        assert!(
            matches!(result.status, CheckStatus::Pass),
            "{written:?}: {:?} {:?} {:?}",
            result.status,
            result.detail,
            result
                .findings
                .iter()
                .map(|f| &f.details)
                .collect::<Vec<_>>()
        );
        assert_eq!(result.items_checked, 2, "{written:?}: {:?}", result.detail);
        let detail = result.detail.unwrap_or_default();
        assert!(
            detail.contains("1 name an account with no .bit identity: alice.bit"),
            "{written:?}: {detail}"
        );
    }
}

const COMMITTED_CREATED: u16 = 0x1901;

/// Block 1: `committed.bit` created by a transaction whose witnesses carry
/// the entity its cell commits to (registered_at 1,700,000,000, status 1)
/// and, placed last, a second entity of its id the cell does not commit to
/// (registered_at 1,800,000,000, status 2).
fn committed_entity_fixture() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let id = dotbit_account_id_of("committed.bit");
    let committed = das_account_witness(&id, "committed.bit", 1_700_000_000, 1);
    let other = das_account_witness(&id, "committed.bit", 1_800_000_000, 2);
    let created = tx(
        &mut c,
        COMMITTED_CREATED,
        &[(GENESIS_CELLBASE, 0)],
        vec![
            account_cell(&id, Some(&committed), 1_000),
            plain(FUND - 1_001, 0x20),
        ],
        vec![committed, other],
    );
    let b1 = c.block(1, 0, vec![created]);
    (c, vec![genesis, b1])
}

/// Re-sync round D, round 3: the account's item and its evidence are one
/// reading, of the entity its cell commits to: the title, `registeredAt`
/// and `status` of the item and of its `/protocol` agree, over both stores.
/// RED at ee098c34 (both alike): the item and the evidence stated the
/// uncommitted entity placed last (registeredAt 1800000000, status 2).
#[tokio::test]
async fn a_dotbit_accounts_item_and_evidence_read_the_entity_its_cell_commits_to() {
    let id = hex(&dotbit_account_id_of("committed.bit"));
    let mut wrong = Vec::new();
    for written in [Written::Live, Written::Bulk] {
        let app = app_over(written, committed_entity_fixture(), 1).await;
        let mut here = Vec::new();
        let path = format!("/assets/identities/dotbit/items/{id}");
        if let Some(item) = answer(&app, &path, &mut here).await {
            if item["name"] != "committed.bit"
                || item["registeredAt"] != 1_700_000_000u64
                || item["status"] != 1
            {
                here.push(format!("{path}: {item}"));
            }
        }
        let path = format!("{path}/protocol");
        if let Some(body) = answer(&app, &path, &mut here).await {
            let decoded = &body["versions"][0]["decoded"];
            if !decoded["witnessUnreadable"].is_null()
                || decoded["account"] != "committed.bit"
                || decoded["registeredAt"] != "1700000000"
                || decoded["status"] != 1
            {
                here.push(format!("{path}: {decoded}"));
            }
        }
        wrong.extend(here.into_iter().map(|line| format!("{written:?}: {line}")));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A `.cell` cell under the mainnet namespace: version 3, the records hash
/// of an empty payload, `next`, an expiry, owner = manager (`owner`'s lock,
/// or zero for the ring root), `label` (empty for the root).
fn dotcell_cell(label: &str, next: [u8; 20], owner: Option<u8>) -> (CellOutput, String) {
    let (template, _) = dotcell_name(1_000);
    let owner = owner.map_or([0u8; 20], owner20);
    let mut data = vec![3u8];
    data.extend_from_slice(&ckbadger_indexer::parser::DotCellParser::records_hash(&[
        0, 0,
    ]));
    data.extend_from_slice(&next);
    data.extend_from_slice(&4_102_444_800u64.to_le_bytes()[..5]);
    data.extend_from_slice(&owner);
    data.extend_from_slice(&owner);
    data.extend_from_slice(label.as_bytes());
    (template, hex(&data))
}

/// F1's chain (the mainnet registrations of blocks 20,516,387 to
/// 20,518,585, e.g. `0x8ee4e6fe…d35a`): block 1 creates the ring root
/// (0x0101); block 2 registers `alice.bit` after it, re-creating the root
/// beside the name (`[output 0: the root, output 1: the name]`, 0x0201);
/// block 3 recycles the name, re-creating the root alone (0x0301).
fn root_registration_fixture() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let root = tx(
        &mut c,
        0x0101,
        &[(GENESIS_CELLBASE, 0)],
        vec![dotcell_cell("", [0; 20], None), plain(FUND - 1_001, 0x20)],
        vec![records_witness(), "0x".to_string()],
    );
    let b1 = c.block(1, 0, vec![root]);
    let registration = tx(
        &mut c,
        0x0201,
        &[(0x0101, 0), (GENESIS_CELLBASE, 1)],
        vec![
            dotcell_cell("", alice_id(), None),
            dotcell_cell(LABEL, [0; 20], Some(DOTCELL_OWNER)),
            plain(FUND - 1_001, 0x21),
        ],
        vec![records_witness(), records_witness(), "0x".to_string()],
    );
    let b2 = c.block(2, 0, vec![registration]);
    let recycle = tx(
        &mut c,
        0x0301,
        &[(0x0201, 0), (0x0201, 1)],
        vec![dotcell_cell("", [0; 20], None)],
        vec![records_witness(), "0x".to_string()],
    );
    let b3 = c.block(3, 0, vec![recycle]);
    (c, vec![genesis, b1, b2, b3])
}

/// Re-sync round E, round 2, F1 (the lead's rule: an identity collection's
/// items are the ids its standard has an `identity_data` row of). The `.cell`
/// ring root has out-point rows under the `.cell` kind and no identity row:
/// a registration that re-creates it beside the new name, and a recycle that
/// re-creates it alone, touch one item of the `.cell` collection, the name.
/// Over a store each sync path wrote, at each tip: the collection's two
/// feeds answer 200, the transaction's row's `collectionContext` names the
/// name alone, and the name's own routes answer.
///
/// Round D's R5 made every output whose by-id row is under the standard's
/// kind an item of the collection: the root's meaning was asked, no `.cell`
/// action names it, and the whole page was 500.
#[tokio::test]
async fn a_registration_that_re_creates_the_ring_root_touches_the_name_alone() {
    let alice = hex(&alice_id());
    let mut wrong = Vec::new();
    for written in [Written::Live, Written::Bulk] {
        for (tip, tag, change) in [
            (2usize, 0x0201u16, ("mint", "minted")),
            (3, 0x0301, ("burn", "burned")),
        ] {
            let app = app_over(written, root_registration_fixture(), tip).await;
            let mut here = Vec::new();
            let current = hex32(app.chain.tx_hash(tag));
            let expected = serde_json::json!({
                "action": change.0,
                "minted": u32::from(change.0 == "mint"),
                "burned": u32::from(change.0 == "burn"),
                "transferred": 0,
                "remadeSameLock": 0,
                "updated": 0,
                "unread": 0,
                "items": [{"id": alice, "change": change.1}],
            });
            // The activity feed names a row's transaction `txHash`, the
            // transactions feed `hash`.
            for (feed, key) in [("activity-feed", "txHash"), ("transactions", "hash")] {
                let path = format!("/assets/identities/dotcell/{feed}");
                if let Some(page) = answer(&app, &path, &mut here).await {
                    let row = page["data"]
                        .as_array()
                        .and_then(|rows| rows.iter().find(|row| row[key] == current));
                    if row.map(|row| &row["collectionContext"]) != Some(&expected) {
                        here.push(format!("{path}: the row of {current}: {page}"));
                    }
                }
            }
            for tail in ["", "/cell-versions", "/protocol", "/activities"] {
                let path = format!("/assets/identities/dotcell/items/{alice}{tail}");
                answer(&app, &path, &mut here).await;
            }
            let path = "/assets/identities/dotcell/items?limit=50".to_string();
            if let Some(list) = answer(&app, &path, &mut here).await {
                let rows = rows_of(&list, &alice_id());
                let live = rows.first().map(|row| row["isLive"].clone());
                if rows.len() != 1 || live != Some(serde_json::json!(tip == 2)) {
                    here.push(format!("{path}: {list}"));
                }
            }
            wrong.extend(
                here.into_iter()
                    .map(|line| format!("tip {tip}, {written:?}: {line}")),
            );
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A DAS `ActionData` witness: `"das"` + type `0x00000000` + the molecule
/// table `{ action: Bytes, params: Bytes }` with empty params (the bytes of
/// the indexer's test fixture `parser::dotbit::fixtures::das_action_witness`).
fn das_action_witness(action: &str) -> String {
    let bytes = |payload: &[u8]| {
        let mut out = (payload.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(payload);
        out
    };
    let fields = [bytes(action.as_bytes()), bytes(&[])];
    let header = 4 + 4 * fields.len();
    let total = header + fields.iter().map(Vec::len).sum::<usize>();
    let mut table = (total as u32).to_le_bytes().to_vec();
    let mut offset = header as u32;
    for field in &fields {
        table.extend_from_slice(&offset.to_le_bytes());
        offset += field.len() as u32;
    }
    for field in &fields {
        table.extend_from_slice(field);
    }
    let mut witness = b"das".to_vec();
    witness.extend_from_slice(&[0, 0, 0, 0]);
    witness.extend_from_slice(&table);
    hex(&witness)
}

/// Re-sync round E, round 7, N1: block 1 registers `kept.bit`; block 2 holds
/// a transaction with the DAS action `edit_account_sale` that consumes and
/// creates no AccountCell (mainnet's 18,069: only an AccountSaleCell), beside
/// `kept.bit` moved.
fn das_action_without_an_account_cell_fixture() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let kept_witness = das_account_witness(&KEPT, KEPT_LABEL, KEPT_REGISTERED_AT, KEPT_STATUS);
    let kept = tx(
        &mut c,
        KEPT_CREATED,
        &[(GENESIS_CELLBASE, 0)],
        vec![
            account_cell(&KEPT, Some(&kept_witness), 1_000),
            plain(FUND - 1_001, 0x22),
        ],
        vec!["0x".to_string(), kept_witness.clone()],
    );
    let b1 = c.block(1, 0, vec![kept]);
    let sale = tx(
        &mut c,
        0x0e01,
        &[(GENESIS_CELLBASE, 1)],
        vec![plain(FUND - 1, 0x23)],
        vec![das_action_witness("edit_account_sale")],
    );
    let kept_moved = tx(
        &mut c,
        KEPT_MOVED,
        &[(KEPT_CREATED, 0)],
        vec![account_cell(&KEPT, None, 999)],
        vec![],
    );
    let b2 = c.block(2, 0, vec![sale, kept_moved]);
    (c, vec![genesis, b1, b2])
}

/// Re-sync round E, round 7, N1: over a store each sync path wrote, every
/// page of the `.bit` collection's two feeds answers 200, `total` is the rows
/// the pages list (the transaction with a DAS action and no AccountCell has
/// no row), and the ordinary rows (kept.bit registered and moved) are listed
/// (S4: an empty feed does not pass). The bulk-written store listed it, and its page answered 500
/// ("the collection's activity index lists it, but it touched no item of the
/// collection"), a refusal that stays.
#[tokio::test]
async fn the_dotbit_feeds_list_no_transaction_that_touched_no_account_cell() {
    let mut wrong = Vec::new();
    for written in [Written::Bulk, Written::Live] {
        let app = app_over(written, das_action_without_an_account_cell_fixture(), 2).await;
        for (route, key) in [("activity-feed", "txHash"), ("transactions", "hash")] {
            let mut rows = 0u64;
            let mut total = None;
            let mut listed: Vec<String> = Vec::new();
            let mut cursor: Option<String> = None;
            loop {
                let path = match &cursor {
                    Some(cursor) => {
                        format!("/assets/identities/dotbit/{route}?limit=1&cursor={cursor}")
                    }
                    None => format!("/assets/identities/dotbit/{route}?limit=1"),
                };
                let (status, page) = get_json(&app.app, &path).await;
                if status != StatusCode::OK {
                    wrong.push(format!("{written:?}: {path}: {status} {page}"));
                    break;
                }
                rows += page["data"].as_array().map_or(0, |data| data.len() as u64);
                listed.extend(
                    page["data"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|row| row[key].as_str().map(str::to_string)),
                );
                total = page["total"].as_u64();
                match page["nextCursor"].as_str() {
                    Some(next) if page["hasMore"] == true => cursor = Some(next.to_string()),
                    _ => break,
                }
            }
            if total != Some(rows) {
                wrong.push(format!(
                    "{written:?}: {route}: total {total:?}, the pages list {rows} rows"
                ));
            }
            // Round 7, S4: the ordinary `.bit` rows are listed (kept.bit
            // registered and moved), so an empty feed cannot pass.
            for tag in [KEPT_CREATED, KEPT_MOVED] {
                let hash = hex32(app.chain.tx_hash(tag));
                if !listed.contains(&hash) {
                    wrong.push(format!("{written:?}: {route}: {hash} is not listed"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Re-sync round E, round 7, P5: L5's skip is for the `.cell` ring root's
/// CREATED OUTPUT (by design no identity row); an item DELTA that names the
/// ring root's id is written by no writer (a transition with the ring root
/// on either side is `RingRoot` in `dotcell_detector.rs`, which names no
/// party, and `.cell` item deltas are the named parties'; round 8, T5), so
/// it is the store contradicting itself and stays the error J3 gave it. The registration of [`root_registration_fixture`] (block 2,
/// `0x0201`: the root re-created beside the name), written by the live path;
/// seeded in its block's journaled scope: a delta of the ring root's id on
/// the transaction's first party. The `.cell` feeds answer an error naming
/// the transaction and the root's id (they skipped it and listed the name).
#[tokio::test]
async fn a_delta_that_names_the_ring_root_is_an_error_naming_it() {
    let (chain, blocks) = root_registration_fixture();
    let node = seed_ckb_chain(&blocks[..=2].iter().map(node_block).collect::<Vec<_>>());
    let domain_dir = tempfile::tempdir().unwrap();
    let append_dir = tempfile::tempdir().unwrap();
    let domain = Arc::new(CkbadgerStore::open_domain(domain_dir.path()).unwrap());
    let append = Arc::new(CkbadgerStore::open_append_only(append_dir.path()).unwrap());
    domain
        .set_genesis_baseline(&ckbadger_store::GenesisBaseline {
            total_issuance: GENESIS_C as i128,
            burnt: 0,
            virtual_occupied: 0,
        })
        .unwrap();
    domain
        .set_secondary_epoch_reward(SECONDARY_EPOCH_REWARD)
        .unwrap();
    let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
    for block in &blocks[..=2] {
        write_live_batch(&indexer, vec![block.clone()])
            .await
            .unwrap();
    }
    drop(indexer);
    let root = ckbadger_store::types::derive_dotcell_id("");
    let registration = chain.tx_hash(0x0201);
    let (number, index) = domain.get_tx_location(&registration).unwrap().unwrap();
    let mut actions = domain
        .get_tx_actions(number, index, &registration)
        .unwrap()
        .unwrap();
    actions.participants[0]
        .item_deltas
        .push(ckbadger_store::types::ItemDelta {
            item_id: root.to_vec(),
            kind: ckbadger_store::types::ItemKind::Identity(IdentityStandard::DotCell),
            magnitude: 1.into(),
            negative: false,
        });
    ckbadger_store::commit_journaled_block(domain.as_ref(), number, |batch| {
        batch.put_tx_actions(&actions);
    })
    .unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        domain.clone(),
        append.clone(),
        node.path.clone(),
        Some(node.cleanup.clone()),
    ))
    .await;
    for route in ["activity-feed", "transactions"] {
        let (status, body) = get_json(&app, &format!("/assets/identities/dotcell/{route}")).await;
        let message = body["message"].as_str().unwrap_or_default();
        assert!(
            status == StatusCode::INTERNAL_SERVER_ERROR
                && message.contains(&hex::encode(registration))
                && message.contains(&hex::encode(root))
                && message.contains("no identity row"),
            "{route}: {status} {body}"
        );
    }
}
