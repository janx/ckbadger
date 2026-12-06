//! Re-sync round C, rule 7: a cell under an item protocol's type script that
//! the protocol's one read (`protocol_cell::read_classified_cell`) cannot read
//! is an ordinary cell in the API as on both sync paths: every answer that
//! shows it is 200 with `display: null` (never `malformed`), its cell page
//! has no protocol decode, and the address that holds it holds a cell under a
//! script. A readable Spore cluster or m-NFT class cell has a `collection`
//! display (D1); a readable Spore whose cluster the index holds no row of
//! names that cluster's id and no name (P3c).
//!
//! One chain: block 1 bulk-synced (one cell of each item protocol the read
//! reads, one beside it the read cannot read), block 2 written by the live
//! path that takes the store over (more of them, and a transaction that
//! spends a bulk-written unreadable Spore beside a readable one). The node
//! database is seeded with the same blocks and the API runs over the stores.
//! The cell pages, the transactions and the address cells it answers ARE the
//! frontend's item fixtures (D2: `frontend/__tests__/fixtures/item-display/`):
//! each committed file must equal its answer, or the test fails naming the
//! file and the first difference; with `CKBADGER_WRITE_ITEM_DISPLAY_FIXTURES`
//! set, the answers are written over them (re-sync round C, round 2, R5).

use crate::api_layout_pins::{
    hex32, lock_hash, molecule_bytes, molecule_table, node_block, output, plain, typed, Chain,
    DID_CKB_CODE_HASH, FUND, GENESIS_C, GENESIS_CELLBASE, SECONDARY_EPOCH_REWARD,
};
use crate::common::*;
use ckbadger_indexer::rpc::{BlockResponseWithCycles, CellOutput, Script, TransactionView};
use ckbadger_indexer::sync::live_test_support::{restart, write_live_batch};

/// The address that holds every item and every unreadable cell (but the
/// `.cell` names, under the Cells Account lock).
pub(crate) const HOLDER: u8 = 0x0a;

/// Transaction tags.
const BULK: u16 = 0x0101;
const LIVE: u16 = 0x0201;
const SPEND: u16 = 0x0202;

const CLUSTER: [u8; 32] = [0x81; 32];
const UNREADABLE_CLUSTER: [u8; 32] = [0x82; 32];
const SPORE_IN_CLUSTER: [u8; 32] = [0x83; 32];
const UNREADABLE_SPORE: [u8; 32] = [0x84; 32];
const SPORE_OF_A_ROWLESS_CLUSTER: [u8; 32] = [0x85; 32];
const SPORE_WITHOUT_CLUSTER: [u8; 32] = [0x86; 32];
pub(crate) const ISSUER: [u8; 20] = [0x87; 20];
const DID: [u8; 32] = [0x89; 32];
/// `named.bit`'s DAS id (`blake2b("named.bit")[..20]`), the account the
/// DAS witness names: an AccountCellData entity whose name does not hash to
/// its id names no account (re-sync round D, round 2, R2 (a); it was
/// `[0x8a; 20]`).
const ACCOUNT: [u8; 20] = [
    0x91, 0x11, 0x62, 0x67, 0x87, 0x69, 0xea, 0x1d, 0x4e, 0x7d, 0x4b, 0xf6, 0x69, 0xa7, 0x9c, 0x76,
    0xc8, 0xd2, 0x35, 0xb4,
];
const LIVE_CLUSTER: [u8; 32] = [0x91; 32];
const LIVE_UNREADABLE_CLUSTER: [u8; 32] = [0x92; 32];
const LIVE_SPORE: [u8; 32] = [0x93; 32];
const LIVE_UNREADABLE_SPORE: [u8; 32] = [0x94; 32];

/// The outputs of [`BULK`], by index.
mod bulk {
    pub const CLUSTER: u32 = 0;
    pub const UNREADABLE_CLUSTER: u32 = 1;
    pub const SPORE_IN_CLUSTER: u32 = 2;
    pub const UNREADABLE_SPORE: u32 = 3;
    pub const SPORE_OF_A_ROWLESS_CLUSTER: u32 = 4;
    pub const SPORE_WITHOUT_CLUSTER: u32 = 5;
    pub const MNFT_CLASS: u32 = 6;
    pub const UNREADABLE_MNFT_CLASS: u32 = 7;
    pub const MNFT_TOKEN: u32 = 8;
    pub const DID_CKB: u32 = 9;
    pub const BIT_CELL: u32 = 10;
    pub const UNREADABLE_BIT_CELL: u32 = 11;
    pub const DOTBIT_ACCOUNT: u32 = 12;
    pub const DAS_ROOT_ACCOUNT_CELL: u32 = 13;
    pub const DOTCELL_NAME: u32 = 14;
    pub const DOTCELL_NAME_WITHOUT_WITNESS: u32 = 15;
    pub const CHANGE: u32 = 16;
}

/// A current mainnet `.bit Cell` (`888899.bit`): its type args (the
/// identity id) and data.
pub(crate) const BIT_CELL_ARGS: &str =
    "006d5680998ef5d153b1f07f1c13f5f0d910ceaa28f8954906476551f61ff026";
pub(crate) const BIT_CELL_DATA: &str = "6400000010000000140000004000000000000000280000000001ffd4c1648c7831e9751abc387717ac92ccd8bb4bb268eb69000000003838383839392e62697420000000cff856f49d7a01d48c6a167b5f1bf974d31c375548eea3cf63145a233929f938";
/// The mainnet DAS root AccountCell's data (its account id is all zero: it
/// names no account).
const DAS_ROOT_ACCOUNT_CELL_DATA: &str = "d58e4b5c3c1a2e5687de0bc1ed0bc2039fd8a5918092640793b765cecea083100000000000000000000000000000000000000000ffffffffffffffffffffffffffffffffffffffffffffffffffffffff1efc6340e3f0520d03a4af6f0dd9e152453482558358e5c79b92812654136d08b8b4ab3f45492a8942ba065938d5f065e29597aeb28941efe66e2c0d420d1a421748a38ee6f920076ba87f235f7c97137e4cf45be0af58b5f55355bc0996e7d0";
/// The Cells Account type and lock of mainnet, and its namespace.
pub(crate) const DOTCELL_ACCOUNT_TYPE_MAINNET: &str =
    "0xd96cee56727a2bb9a21408c154d278df5095fb4b4dcfd50516156424479bfe54";
pub(crate) const DOTCELL_ACCOUNT_LOCK_MAINNET: &str =
    "0x9f0f0ba142b58cba2fe047546cfd8481d5b1769437cd3533e6458b21b61871ab";
pub(crate) const DOTCELL_NAMESPACE_MAINNET: &str = "0xb4f4302965b7d6421481a520ee7eb5971a5e808c";

pub(crate) fn spore_type(id: &[u8; 32]) -> Script {
    Script {
        code_hash: ckbadger_indexer::parser::spore::SPORE_CODE_HASH_MAINNET_V2.to_string(),
        hash_type: "data1".to_string(),
        args: hex32(*id),
    }
}

pub(crate) fn cluster_type(id: &[u8; 32]) -> Script {
    Script {
        code_hash: ckbadger_indexer::parser::spore::CLUSTER_CODE_HASH_MAINNET_V2.to_string(),
        hash_type: "data1".to_string(),
        args: hex32(*id),
    }
}

pub(crate) fn type_script(code_hash: &str, args: &[u8]) -> Script {
    Script {
        code_hash: code_hash.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode(args)),
    }
}

/// An m-NFT class id: issuer id (20 bytes) ‖ class index (u32 BE).
pub(crate) fn class_id(index: u32) -> Vec<u8> {
    let mut id = ISSUER.to_vec();
    id.extend_from_slice(&index.to_be_bytes());
    id
}

pub(crate) fn token_id() -> Vec<u8> {
    let mut id = class_id(0);
    id.extend_from_slice(&0u32.to_be_bytes());
    id
}

pub(crate) fn spore_data(content: &[u8], cluster: Option<&[u8; 32]>) -> Vec<u8> {
    molecule_table(&[
        molecule_bytes(b"text/plain"),
        molecule_bytes(content),
        cluster.map(|id| molecule_bytes(id)).unwrap_or_default(),
    ])
}

pub(crate) fn cluster_data(name: &str) -> Vec<u8> {
    molecule_table(&[
        molecule_bytes(name.as_bytes()),
        molecule_bytes(b"its own description"),
    ])
}

/// m-NFT class data: version, total and issued (u32 BE), configure, then
/// name, description and renderer as u16-BE vartexts.
pub(crate) fn class_data(name: &str) -> Vec<u8> {
    let mut data = vec![0u8];
    data.extend_from_slice(&100u32.to_be_bytes());
    data.extend_from_slice(&1u32.to_be_bytes());
    data.push(0);
    for text in [name, "its own description", ""] {
        data.extend_from_slice(&(text.len() as u16).to_be_bytes());
        data.extend_from_slice(text.as_bytes());
    }
    data
}

/// m-NFT token data: version, characteristic (8), configure, state.
pub(crate) fn token_data() -> Vec<u8> {
    let mut data = vec![0u8];
    data.extend_from_slice(&[0x5a; 8]);
    data.extend_from_slice(&[0, 0]);
    data
}

/// A `.bit` AccountCell's data: account hash (32) ‖ id (20) ‖ next id (20)
/// ‖ expiry (u64 LE). The account hash commits to the entity of the DAS
/// witness the transaction carries for it ([`das_account_witness`] of `id`
/// named `account`): the one read takes the entity a cell commits to
/// (re-sync round D, round 3; it was 32 bytes of 0x21).
fn account_cell_data(id: &[u8; 20], account: &str) -> Vec<u8> {
    let witness = hex::decode(&das_account_witness(id, account)[2..]).unwrap();
    let table = |b: &[u8]| -> Vec<Vec<u8>> {
        let u32le = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        let total = u32le(0);
        let count = (u32le(4) - 4) / 4;
        let mut offsets: Vec<usize> = (0..count).map(|i| u32le(4 + 4 * i)).collect();
        offsets.push(total);
        offsets.windows(2).map(|w| b[w[0]..w[1]].to_vec()).collect()
    };
    let new = table(&table(&witness[7..])[2]);
    let mut data = ckb_hash::blake2b_256(&new[2][4..]).to_vec();
    data.extend_from_slice(id);
    data.extend_from_slice(&[0; 20]);
    data.extend_from_slice(&4_102_444_800u64.to_le_bytes());
    data
}

/// A DAS AccountCell witness (`"das"` ‖ type 1 ‖ `{ dep, old, new }`) naming
/// account `id` as `account`.
fn das_account_witness(id: &[u8; 20], account: &str) -> String {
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
        0u64.to_le_bytes().to_vec(),
        0u64.to_le_bytes().to_vec(),
        0u64.to_le_bytes().to_vec(),
        0u64.to_le_bytes().to_vec(),
        vec![0],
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
    format!("0x{}", hex::encode(witness))
}

/// The records payload of the `.cell` name of this chain, and the
/// `WitnessArgs { output_type: payload }` that carries it.
const RECORDS: [u8; 2] = [0, 0];

pub(crate) fn records_witness() -> String {
    let total = 16 + 4 + RECORDS.len();
    let mut witness = Vec::with_capacity(total);
    witness.extend_from_slice(&(total as u32).to_le_bytes());
    for _ in 0..3 {
        witness.extend_from_slice(&16u32.to_le_bytes());
    }
    witness.extend_from_slice(&(RECORDS.len() as u32).to_le_bytes());
    witness.extend_from_slice(&RECORDS);
    format!("0x{}", hex::encode(witness))
}

/// A `.cell` name `label` under the mainnet namespace, its records hash that
/// of [`RECORDS`].
fn dotcell_name(label: &str) -> (CellOutput, String) {
    dotcell_name_of_layout(label, 3)
}

/// [`dotcell_name`] with the layout byte `layout` (3 is the one the read
/// reads; 4 is the testnet layout of 2026-11-29 it does not: lane "protocol
/// drift", U).
pub(crate) fn dotcell_name_of_layout(label: &str, layout: u8) -> (CellOutput, String) {
    dotcell_name_cell(label, layout, 4_102_444_800)
}

/// [`dotcell_name_of_layout`] with the expiry `expiry` (seconds, the
/// layout's 40-bit field; lane "protocol drift", U, third dispatch: a renew,
/// an expiry that goes down).
pub(crate) fn dotcell_name_cell(label: &str, layout: u8, expiry: u64) -> (CellOutput, String) {
    let mut data = vec![layout];
    data.extend_from_slice(&ckbadger_indexer::parser::DotCellParser::records_hash(
        &RECORDS,
    ));
    data.extend_from_slice(&[0u8; 20]);
    data.extend_from_slice(&expiry.to_le_bytes()[..5]);
    data.extend_from_slice(&[HOLDER; 20]);
    data.extend_from_slice(&[HOLDER; 20]);
    data.extend_from_slice(label.as_bytes());
    (
        output(
            500,
            Script {
                code_hash: DOTCELL_ACCOUNT_LOCK_MAINNET.to_string(),
                hash_type: "type".to_string(),
                args: "0x".to_string(),
            },
            Some(Script {
                code_hash: DOTCELL_ACCOUNT_TYPE_MAINNET.to_string(),
                hash_type: "type".to_string(),
                args: DOTCELL_NAMESPACE_MAINNET.to_string(),
            }),
        ),
        format!("0x{}", hex::encode(data)),
    )
}

pub(crate) fn tx_with_witnesses(
    c: &mut Chain,
    tag: u16,
    inputs: Vec<ckbadger_indexer::rpc::CellInput>,
    outputs: Vec<(CellOutput, String)>,
    witnesses: Vec<String>,
) -> TransactionView {
    let (outputs, outputs_data): (Vec<_>, Vec<_>) = outputs.into_iter().unzip();
    c.finish(
        tag,
        TransactionView {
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

fn fixture() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let funding = |c: &Chain, index: u32| c.input(GENESIS_CELLBASE, index);

    // Block 1, bulk-synced: one cell of each item protocol the read reads,
    // one beside it the read cannot read.
    let mut outputs = vec![
        typed(
            500,
            HOLDER,
            cluster_type(&CLUSTER),
            &cluster_data("Readable cluster"),
        ),
        typed(
            500,
            HOLDER,
            cluster_type(&UNREADABLE_CLUSTER),
            b"no cluster",
        ),
        typed(
            500,
            HOLDER,
            spore_type(&SPORE_IN_CLUSTER),
            &spore_data(b"in a cluster", Some(&CLUSTER)),
        ),
        typed(500, HOLDER, spore_type(&UNREADABLE_SPORE), b"no spore"),
        typed(
            500,
            HOLDER,
            spore_type(&SPORE_OF_A_ROWLESS_CLUSTER),
            &spore_data(b"of a cluster with no row", Some(&UNREADABLE_CLUSTER)),
        ),
        typed(
            500,
            HOLDER,
            spore_type(&SPORE_WITHOUT_CLUSTER),
            &spore_data(b"alone", None),
        ),
        typed(
            500,
            HOLDER,
            type_script(
                ckbadger_indexer::parser::mnft::MNFT_CLASS_CODE_HASH,
                &class_id(0),
            ),
            &class_data("Readable class"),
        ),
        typed(
            500,
            HOLDER,
            type_script(
                ckbadger_indexer::parser::mnft::MNFT_CLASS_CODE_HASH,
                &class_id(1),
            ),
            &[0xff],
        ),
        typed(
            500,
            HOLDER,
            type_script(
                ckbadger_indexer::parser::mnft::MNFT_TOKEN_CODE_HASH,
                &token_id(),
            ),
            &token_data(),
        ),
        typed(500, HOLDER, type_script(DID_CKB_CODE_HASH, &DID), &[]),
        typed(
            500,
            HOLDER,
            type_script(
                ckbadger_indexer::parser::bit_cell::BIT_CELL_CODE_HASH_MAINNET,
                &hex::decode(BIT_CELL_ARGS).unwrap(),
            ),
            &hex::decode(BIT_CELL_DATA).unwrap(),
        ),
        typed(
            500,
            HOLDER,
            type_script(
                ckbadger_indexer::parser::bit_cell::BIT_CELL_CODE_HASH_MAINNET,
                &[0x8c; 32],
            ),
            &[1, 2, 3],
        ),
        typed(
            500,
            HOLDER,
            type_script(
                ckbadger_indexer::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID,
                &[],
            ),
            &account_cell_data(&ACCOUNT, "named.bit"),
        ),
        typed(
            500,
            HOLDER,
            type_script(
                ckbadger_indexer::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID,
                &[],
            ),
            &hex::decode(DAS_ROOT_ACCOUNT_CELL_DATA).unwrap(),
        ),
        dotcell_name("readable"),
        dotcell_name("without-witness"),
    ];
    outputs.push(plain(FUND - 500 * outputs.len() as u64 - 1, 0x20));
    assert_eq!(outputs.len() as u32, bulk::CHANGE + 1);
    // Witness 0 is the input's; the DAS witness is at an output index no
    // read takes a witness at (the unreadable cluster's); the readable name's
    // records at its own index; none at the other name's index or after.
    let mut witnesses = vec!["0x".to_string(); bulk::DOTCELL_NAME as usize + 1];
    witnesses[bulk::UNREADABLE_CLUSTER as usize] = das_account_witness(&ACCOUNT, "named.bit");
    witnesses[bulk::DOTCELL_NAME as usize] = records_witness();
    let bulk_funding = funding(&c, 0);
    let bulk_tx = tx_with_witnesses(&mut c, BULK, vec![bulk_funding], outputs, witnesses);
    let b1 = c.block(1, 0, vec![bulk_tx]);

    // Block 2, the live path: a cluster, a Spore in the bulk-written cluster
    // and the cells beside them the read cannot read; then the spend of the
    // bulk-written unreadable Spore beside the Spore in the cluster, which
    // moves to the holder again.
    let live = c.tx(
        LIVE,
        vec![funding(&c, 1)],
        vec![
            typed(
                500,
                HOLDER,
                cluster_type(&LIVE_CLUSTER),
                &cluster_data("Live cluster"),
            ),
            typed(
                500,
                HOLDER,
                cluster_type(&LIVE_UNREADABLE_CLUSTER),
                b"no cluster",
            ),
            typed(
                500,
                HOLDER,
                spore_type(&LIVE_SPORE),
                &spore_data(b"live", Some(&CLUSTER)),
            ),
            typed(500, HOLDER, spore_type(&LIVE_UNREADABLE_SPORE), b"no spore"),
            plain(FUND - 2_001, 0x21),
        ],
    );
    let spend = c.tx(
        SPEND,
        vec![
            c.input(BULK, bulk::SPORE_IN_CLUSTER),
            c.input(BULK, bulk::UNREADABLE_SPORE),
            funding(&c, 2),
        ],
        vec![
            typed(
                500,
                HOLDER,
                spore_type(&SPORE_IN_CLUSTER),
                &spore_data(b"in a cluster", Some(&CLUSTER)),
            ),
            plain(FUND - 1, 0x22),
        ],
    );
    let b2 = c.block(2, 0, vec![live, spend]);
    (c, vec![genesis, b1, b2])
}

struct Synced {
    app: axum::Router,
    chain: Chain,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    _node: TestCkbChain,
}

/// Blocks 0 and 1 bulk-synced, block 2 written by the live path that takes
/// the store over, and the API over the stores and the node database.
async fn synced() -> Synced {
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
    let (chain, blocks) = fixture();
    ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(
        &domain,
        &append,
        &blocks[..2],
    )
    .unwrap();
    let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
    write_live_batch(&indexer, vec![blocks[2].clone()])
        .await
        .unwrap();
    drop(indexer);
    let node = seed_ckb_chain(&blocks.iter().map(node_block).collect::<Vec<_>>());
    let app = create_router(test_config_with_ckb_db_path(
        domain,
        append,
        node.path.clone(),
        Some(node.cleanup.clone()),
    ))
    .await;
    Synced {
        app,
        chain,
        _dirs: (domain_dir, append_dir),
        _node: node,
    }
}

/// `path`'s answer, which must be 200; held to the committed fixture
/// `fixture` ([`hold_fixture`]).
pub(crate) async fn ok_json(
    app: &axum::Router,
    path: &str,
    fixture: Option<&str>,
) -> serde_json::Value {
    let (status, json) = get_json(app, path).await;
    assert_eq!(status, StatusCode::OK, "{path}: {json}");
    if let Some(name) = fixture {
        hold_fixture(name, &json);
    }
    json
}

/// Set (to anything): [`hold_fixture`] writes the answers over the committed
/// fixtures instead of comparing them.
const WRITE_FIXTURES: &str = "CKBADGER_WRITE_ITEM_DISPLAY_FIXTURES";

/// The committed item fixture `name` must be this answer (re-sync round C,
/// round 2, R5: the frontend's tests read what the API serves, and nothing
/// else). A difference fails the test with the file and the first JSON path
/// where the two differ; with [`WRITE_FIXTURES`] set the answer is written
/// over the file (`serde_json` pretty-printed; `pnpm format` then gives it the
/// frontend's layout, which the comparison, by JSON value, does not see).
fn hold_fixture(name: &str, answer: &serde_json::Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../frontend/__tests__/fixtures/item-display")
        .join(format!("{name}.json"));
    if std::env::var_os(WRITE_FIXTURES).is_some() {
        let mut bytes = serde_json::to_vec_pretty(answer).unwrap();
        bytes.push(b'\n');
        std::fs::write(&path, bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        return;
    }
    let committed: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap_or_else(|e| {
            panic!(
                "{}: {e} (the API's answer is the fixture: run with {WRITE_FIXTURES}=1)",
                path.display()
            )
        }))
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    if let Some(difference) = first_difference(&committed, answer, "$") {
        panic!(
            "{} is not the API's answer: {difference} (the API's answer is the fixture: \
             run with {WRITE_FIXTURES}=1, then read the change)",
            path.display()
        );
    }
}

/// The first JSON path where `committed` and `answer` differ, with both values.
fn first_difference(
    committed: &serde_json::Value,
    answer: &serde_json::Value,
    at: &str,
) -> Option<String> {
    use serde_json::Value;
    match (committed, answer) {
        (Value::Object(a), Value::Object(b)) => {
            let mut keys: Vec<&String> = a.keys().chain(b.keys()).collect();
            keys.sort();
            keys.dedup();
            keys.into_iter()
                .find_map(|key| match (a.get(key), b.get(key)) {
                    (Some(x), Some(y)) => first_difference(x, y, &format!("{at}.{key}")),
                    (x, y) => Some(format!(
                        "{at}.{key}: committed {}, answered {}",
                        x.map_or("nothing".to_string(), Value::to_string),
                        y.map_or("nothing".to_string(), Value::to_string)
                    )),
                })
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a
            .iter()
            .zip(b)
            .enumerate()
            .find_map(|(i, (x, y))| first_difference(x, y, &format!("{at}[{i}]"))),
        _ if committed == answer => None,
        _ => Some(format!("{at}: committed {committed}, answered {answer}")),
    }
}

/// The display every answer gives a cell of the chain: exactly these fields
/// (null where absent).
fn display(
    kind: &str,
    standard: &str,
    id: &str,
    name: Option<&str>,
    collection_id: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "kind": kind,
        "standard": standard,
        "id": id,
        "name": name,
        "collectionId": collection_id,
        "collectionName": serde_json::Value::Null,
        "symbol": null,
        "decimals": null,
        "amount": null,
        "noAmountReason": null,
        "compositionTier": null,
    })
}

fn hex(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(bytes))
}

/// A display's kind, standard and id (empty: not checked).
type Shown = (&'static str, &'static str, String);

/// What each output of [`BULK`] is, as its display; `None`: an ordinary cell
/// (no display). The object displays carry the fields their rows give
/// (checked apart).
fn bulk_displays() -> Vec<(u32, &'static str, Option<Shown>)> {
    vec![
        (
            bulk::CLUSTER,
            "cluster",
            Some(("collection", "spore", hex(&CLUSTER))),
        ),
        (bulk::UNREADABLE_CLUSTER, "unreadable cluster", None),
        (
            bulk::SPORE_IN_CLUSTER,
            "Spore in a cluster",
            Some(("object", "spore", hex(&SPORE_IN_CLUSTER))),
        ),
        (bulk::UNREADABLE_SPORE, "unreadable Spore", None),
        (
            bulk::SPORE_OF_A_ROWLESS_CLUSTER,
            "Spore of a cluster with no row",
            Some(("object", "spore", hex(&SPORE_OF_A_ROWLESS_CLUSTER))),
        ),
        (
            bulk::SPORE_WITHOUT_CLUSTER,
            "Spore without a cluster",
            Some(("object", "spore", hex(&SPORE_WITHOUT_CLUSTER))),
        ),
        (
            bulk::MNFT_CLASS,
            "m-NFT class",
            Some(("collection", "m-nft", hex(&class_id(0)))),
        ),
        (bulk::UNREADABLE_MNFT_CLASS, "unreadable m-NFT class", None),
        (
            bulk::MNFT_TOKEN,
            "m-NFT token",
            Some(("object", "m-nft", hex(&token_id()))),
        ),
        (
            bulk::DID_CKB,
            "did:ckb",
            Some(("identity", "did_ckb", hex(&DID))),
        ),
        (
            bulk::BIT_CELL,
            ".bit Cell",
            Some(("identity", "bit_cell", String::new())),
        ),
        (bulk::UNREADABLE_BIT_CELL, "unreadable .bit Cell", None),
        (
            bulk::DOTBIT_ACCOUNT,
            ".bit account",
            Some(("identity", "dotbit", hex(&ACCOUNT))),
        ),
        (bulk::DAS_ROOT_ACCOUNT_CELL, "DAS root AccountCell", None),
        (
            bulk::DOTCELL_NAME,
            ".cell name",
            Some(("identity", "dotcell", String::new())),
        ),
        (
            bulk::DOTCELL_NAME_WITHOUT_WITNESS,
            ".cell name without its records witness",
            None,
        ),
        (bulk::CHANGE, "change", None),
    ]
}

/// A cell's fixture name: its words in lower case, `.bit` and `.cell` as
/// `bit` and `dotcell`, joined by single dashes.
fn fixture_slug(what: &str) -> String {
    what.replace(".bit", "bit")
        .replace(".cell", "dotcell")
        .replace(':', "-")
        .to_lowercase()
        .split(' ')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// The transaction detail of the bulk-written cells: 200; an unreadable
/// cell has no display, a readable item its own (a cluster and a class a
/// `collection` with the name their own data gives, D1; a Spore of a cluster
/// with no row its id and no name, P3c); the `.cell` names it lists are the
/// ones the read reads.
#[tokio::test]
async fn the_transaction_detail_gives_an_unreadable_protocol_cell_no_display() {
    let synced = synced().await;
    let app = &synced.app;
    let tx = |tag: u16| hex32(synced.chain.tx_hash(tag));

    let detail = ok_json(
        app,
        &format!("/transactions/{}/detail", tx(BULK)),
        Some("item-display-transaction-bulk"),
    )
    .await;
    let outputs = detail["outputs"].as_array().expect("outputs");
    for (index, what, expected) in bulk_displays() {
        let shown = &outputs[index as usize]["display"];
        match expected {
            None => assert!(shown.is_null(), "{what}: {shown}"),
            Some((kind, standard, id)) => {
                assert_eq!(shown["kind"], kind, "{what}: {shown}");
                assert_eq!(shown["standard"], standard, "{what}: {shown}");
                if !id.is_empty() {
                    assert_eq!(shown["id"], id.as_str(), "{what}: {shown}");
                }
            }
        }
    }
    assert_eq!(
        outputs[bulk::CLUSTER as usize]["display"],
        display(
            "collection",
            "spore",
            &hex(&CLUSTER),
            Some("Readable cluster"),
            None
        )
    );
    assert_eq!(
        outputs[bulk::MNFT_CLASS as usize]["display"],
        display(
            "collection",
            "m-nft",
            &hex(&class_id(0)),
            Some("Readable class"),
            None
        )
    );
    let rowless = &outputs[bulk::SPORE_OF_A_ROWLESS_CLUSTER as usize]["display"];
    assert_eq!(rowless["collectionId"], hex(&UNREADABLE_CLUSTER).as_str());
    assert!(rowless["collectionName"].is_null(), "{rowless}");
    let in_cluster = &outputs[bulk::SPORE_IN_CLUSTER as usize]["display"];
    assert_eq!(in_cluster["collectionId"], hex(&CLUSTER).as_str());
    assert_eq!(in_cluster["collectionName"], "Readable cluster");
    let names: Vec<_> = detail["dotcellNames"]
        .as_array()
        .expect("dotcellNames")
        .iter()
        .map(|name| name["name"].clone())
        .collect();
    assert_eq!(names, vec![serde_json::json!("readable.cell")]);
}

/// Every cell page of the bulk-written cells: 200, the display the
/// transaction detail gives, and no protocol decode for an ordinary cell
/// (the DAS root AccountCell keeps its byte map, 5332a1fc). Every answer
/// that is not 200 is listed.
#[tokio::test]
async fn every_cell_page_answers_and_an_unreadable_cell_has_no_display_or_decode() {
    let synced = synced().await;
    let app = &synced.app;
    let tx = hex32(synced.chain.tx_hash(BULK));
    let mut refused = Vec::new();
    for (index, what, expected) in bulk_displays() {
        let path = format!("/cells/{tx}/{index}");
        let (status, cell) = get_json(app, &path).await;
        if status != StatusCode::OK {
            refused.push(format!("{what} ({path}): {status} {cell}"));
            continue;
        }
        hold_fixture(&format!("item-display-cell-{}", fixture_slug(what)), &cell);
        match &expected {
            None => assert!(cell["display"].is_null(), "{what}: {}", cell["display"]),
            Some((kind, standard, _)) => {
                assert_eq!(cell["display"]["kind"], *kind, "{what}");
                assert_eq!(cell["display"]["standard"], *standard, "{what}");
            }
        }
        if expected.is_none() && index != bulk::CHANGE && index != bulk::DAS_ROOT_ACCOUNT_CELL {
            assert!(
                cell["dataAnalysis"]["deterministic"].is_null(),
                "{what}: no protocol decode for an ordinary cell: {}",
                cell["dataAnalysis"]
            );
        }
    }
    assert!(refused.is_empty(), "{}", refused.join("\n"));
}

/// Lane "protocol drift", U, step 2: the cell page of a cell the read
/// refused says under which protocol's type script it is and why, by code
/// and in words (the one table, `ckbadger_store::unread::reason_words`),
/// from the read the route runs and held to the store's record of it; its
/// `display` stays `null` (ruling A). The DAS root AccountCell is the
/// protocol's infrastructure. A cell the read reads, or under no item
/// protocol, has `unreadable: null`.
#[tokio::test]
async fn an_unreadable_cells_page_says_under_which_protocol_and_why() {
    let synced = synced().await;
    let app = &synced.app;
    let tx = hex32(synced.chain.tx_hash(BULK));
    let reason = |protocol_code: u8,
                  protocol: &str,
                  reason_code: u8,
                  detail: u64,
                  words: &str,
                  infrastructure: bool| {
        serde_json::json!({
            "protocolCode": protocol_code,
            "protocol": protocol,
            "reasonCode": reason_code,
            "detail": detail,
            "reason": words,
            "infrastructure": infrastructure,
        })
    };
    let expected = [
        (
            bulk::UNREADABLE_CLUSTER,
            reason(
                2,
                "Cluster",
                5,
                10,
                "data (10 bytes) is not a ClusterData table",
                false,
            ),
        ),
        (
            bulk::UNREADABLE_SPORE,
            reason(
                1,
                "Spore",
                2,
                8,
                "data (8 bytes) is not a SporeData table",
                false,
            ),
        ),
        (
            bulk::UNREADABLE_MNFT_CLASS,
            reason(
                4,
                "m-NFT class",
                9,
                1,
                "data (1 bytes) is not m-NFT class data",
                false,
            ),
        ),
        (
            bulk::UNREADABLE_BIT_CELL,
            reason(
                7,
                ".bit Cell",
                14,
                3,
                "data (3 bytes) names no .bit account",
                false,
            ),
        ),
        (
            bulk::DAS_ROOT_ACCOUNT_CELL,
            reason(
                8,
                ".bit AccountCell",
                16,
                0,
                "DAS root AccountCell, not an account",
                true,
            ),
        ),
        (
            bulk::DOTCELL_NAME_WITHOUT_WITNESS,
            reason(
                9,
                ".cell name",
                24,
                0,
                "no witness at its output index",
                false,
            ),
        ),
    ];
    for (index, what, _) in bulk_displays() {
        let cell = ok_json(app, &format!("/cells/{tx}/{index}"), None).await;
        match expected.iter().find(|(at, _)| *at == index) {
            Some((_, unreadable)) => {
                assert_eq!(cell["unreadable"], *unreadable, "{what}");
                assert!(cell["display"].is_null(), "{what}: {}", cell["display"]);
            }
            None => assert!(
                cell["unreadable"].is_null(),
                "{what}: {}",
                cell["unreadable"]
            ),
        }
    }
    // The live path's unreadable cluster and Spore: the same answer.
    let live = hex32(synced.chain.tx_hash(LIVE));
    let cell = ok_json(app, &format!("/cells/{live}/3"), None).await;
    assert_eq!(
        cell["unreadable"],
        reason(
            1,
            "Spore",
            2,
            8,
            "data (8 bytes) is not a SporeData table",
            false
        )
    );
}

/// Lane "protocol drift", U, step 4: `/protocol-reads` counts, per protocol,
/// the cells its read refused (bulk- and live-written alike; a spent one
/// counted, not live), the first and the last by block with their out points
/// and reasons, the count by reason; the DAS root AccountCell is
/// infrastructure, not counted. No item of this chain is frozen: every
/// counted protocol's unread items are 0, and the protocols no aggregate
/// counts answer none.
#[tokio::test]
async fn the_protocol_reads_count_the_cells_each_read_refused() {
    let synced = synced().await;
    let app = &synced.app;
    let tx = |tag: u16| hex32(synced.chain.tx_hash(tag));
    let answer = ok_json(app, "/protocol-reads", None).await;
    let protocol = |family: &str| {
        answer["protocols"]
            .as_array()
            .unwrap()
            .iter()
            .find(|protocol| protocol["familyId"] == family)
            .unwrap_or_else(|| panic!("{family}: {answer}"))
            .clone()
    };
    let at = |protocol: &serde_json::Value, end: &str| {
        let cell = &protocol["unreadableCells"][end];
        (
            cell["blockNumber"].as_i64().unwrap(),
            cell["txHash"].as_str().unwrap().to_string(),
            cell["outputIndex"].as_i64().unwrap(),
        )
    };
    let counts = |protocol: &serde_json::Value| {
        (
            protocol["unreadableCells"]["total"].as_u64().unwrap(),
            protocol["unreadableCells"]["live"].as_u64().unwrap(),
        )
    };

    let cluster = protocol("spore-cluster");
    assert_eq!(counts(&cluster), (2, 2));
    assert_eq!(
        at(&cluster, "first"),
        (1, tx(BULK), i64::from(bulk::UNREADABLE_CLUSTER))
    );
    assert_eq!(at(&cluster, "last"), (2, tx(LIVE), 1));
    let mut reasons = cluster["unreadableCells"]["byReason"].clone();
    let first_live = reasons[0]
        .as_object_mut()
        .unwrap()
        .remove("firstLive")
        .unwrap();
    assert_eq!(
        reasons,
        serde_json::json!([{
            "protocolCode": 2,
            "protocol": "Cluster",
            "reasonCode": 5,
            "detail": 10,
            "reason": "data (10 bytes) is not a ClusterData table",
            "total": 2,
            "live": 2,
        }])
    );
    assert_eq!(first_live, cluster["unreadableCells"]["first"]);
    assert_eq!(cluster["unreadItems"], serde_json::Value::Null);

    // The bulk-written unreadable Spore was spent by the live path.
    let spore = protocol("spore");
    assert_eq!(counts(&spore), (2, 1));
    assert_eq!(
        at(&spore, "first"),
        (1, tx(BULK), i64::from(bulk::UNREADABLE_SPORE))
    );
    assert_eq!(at(&spore, "last"), (2, tx(LIVE), 3));
    assert_eq!(
        spore["unreadableCells"]["first"]["reason"],
        "data (8 bytes) is not a SporeData table"
    );
    // The first live one of its reason is the live path's: the first is spent.
    assert_eq!(
        spore["unreadableCells"]["byReason"][0]["firstLive"],
        spore["unreadableCells"]["last"]
    );
    assert_eq!(spore["unreadItems"], 0);

    for (family, total, reason) in [
        (
            "m-nft-class",
            1,
            Some("data (1 bytes) is not m-NFT class data"),
        ),
        ("bit-cell", 1, Some("data (3 bytes) names no .bit account")),
        ("dotcell-account", 1, Some("no witness at its output index")),
        ("bit-account", 0, None),
        ("m-nft", 0, None),
        ("m-nft-issuer", 0, None),
        ("did-ckb", 0, None),
    ] {
        let protocol = protocol(family);
        assert_eq!(counts(&protocol), (total, total), "{family}");
        match reason {
            Some(reason) => {
                assert_eq!(
                    protocol["unreadableCells"]["byReason"][0]["reason"], reason,
                    "{family}"
                );
                assert_eq!(
                    protocol["unreadableCells"]["first"], protocol["unreadableCells"]["last"],
                    "{family}"
                );
            }
            None => {
                assert!(protocol["unreadableCells"]["first"].is_null(), "{family}");
                assert_eq!(
                    protocol["unreadableCells"]["byReason"],
                    serde_json::json!([]),
                    "{family}"
                );
            }
        }
    }
    for (family, unread) in [
        ("m-nft", serde_json::json!(0)),
        ("bit-cell", serde_json::json!(0)),
        ("bit-account", serde_json::json!(0)),
        ("did-ckb", serde_json::json!(0)),
        ("dotcell-account", serde_json::json!(0)),
        ("m-nft-class", serde_json::Value::Null),
        ("m-nft-issuer", serde_json::Value::Null),
    ] {
        assert_eq!(protocol(family)["unreadItems"], unread, "{family}");
    }
}

/// The address that holds the unreadable cells: its cells and its holdings
/// answer, an unreadable cell a cell under a script with no display.
#[tokio::test]
async fn the_address_holding_unreadable_cells_answers_with_them_as_ordinary_cells() {
    let synced = synced().await;
    let app = &synced.app;
    let tx = |tag: u16| hex32(synced.chain.tx_hash(tag));
    let cells = ok_json(
        app,
        &format!("/addresses/{}/cells?limit=100", lock_hash(HOLDER)),
        Some("item-display-address-cells"),
    )
    .await;
    let held = cells["data"].as_array().expect("address cells");
    let at = |tag: u16, index: u32| {
        held.iter()
            .find(|cell| cell["txHash"] == tx(tag).as_str() && cell["outputIndex"] == index)
            .unwrap_or_else(|| panic!("0x{tag:04x}:{index} is held: {cells}"))
    };
    for (tag, index) in [
        (BULK, bulk::UNREADABLE_CLUSTER),
        (BULK, bulk::UNREADABLE_MNFT_CLASS),
        (BULK, bulk::UNREADABLE_BIT_CELL),
        (LIVE, 1),
        (LIVE, 3),
    ] {
        assert!(at(tag, index)["display"].is_null(), "{}", at(tag, index));
    }
    assert_eq!(
        at(BULK, bulk::SPORE_OF_A_ROWLESS_CLUSTER)["display"]["id"],
        hex(&SPORE_OF_A_ROWLESS_CLUSTER).as_str()
    );
    ok_json(
        app,
        &format!("/addresses/{}/holdings", lock_hash(HOLDER)),
        None,
    )
    .await;
}

/// The live path's cells, and its spend of a bulk-written unreadable Spore
/// beside a Spore that moves: every page answers, the unreadable input and
/// outputs with no display.
#[tokio::test]
async fn the_live_paths_cells_and_its_spend_of_an_unreadable_cell_answer() {
    let synced = synced().await;
    let app = &synced.app;
    let tx = |tag: u16| hex32(synced.chain.tx_hash(tag));
    let live = ok_json(
        app,
        &format!("/transactions/{}/detail", tx(LIVE)),
        Some("item-display-transaction-live"),
    )
    .await;
    let live_outputs = live["outputs"].as_array().unwrap();
    assert_eq!(
        live_outputs[0]["display"],
        display(
            "collection",
            "spore",
            &hex(&LIVE_CLUSTER),
            Some("Live cluster"),
            None
        )
    );
    assert!(live_outputs[1]["display"].is_null());
    assert_eq!(live_outputs[2]["display"]["id"], hex(&LIVE_SPORE).as_str());
    assert!(live_outputs[3]["display"].is_null());
    for index in 0..4 {
        ok_json(app, &format!("/cells/{}/{index}", tx(LIVE)), None).await;
    }
    let spend = ok_json(
        app,
        &format!("/transactions/{}/detail", tx(SPEND)),
        Some("item-display-transaction-spend"),
    )
    .await;
    let inputs = spend["inputs"].as_array().unwrap();
    assert_eq!(inputs[0]["display"]["id"], hex(&SPORE_IN_CLUSTER).as_str());
    assert!(inputs[1]["display"].is_null(), "{}", inputs[1]);
}
