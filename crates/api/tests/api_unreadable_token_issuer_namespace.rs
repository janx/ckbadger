//! Re-sync round C, round 2, R6: through the API, the shapes the read found
//! unheld there: an m-NFT token cell its read cannot read, an m-NFT issuer
//! (readable, and one its read cannot read), and a `.cell` name under a
//! namespace that is not this network's. Each is an ordinary cell with no
//! display; every route that shows it answers 200, after the live path wrote
//! the chain block by block and over the bulk sync's store.

use crate::api_layout_pins::{
    hex32, lock_hash, node_block, output, plain, typed, Chain, FUND, GENESIS_C, GENESIS_CELLBASE,
    SECONDARY_EPOCH_REWARD,
};
use crate::common::*;
use ckbadger_indexer::rpc::{BlockResponseWithCycles, CellOutput, Script, TransactionView};
use ckbadger_indexer::sync::live_test_support::{restart, write_live_batch};

const HOLDER: u8 = 0x0c;
const ISSUER_ID: [u8; 20] = [0x7a; 20];
const FOREIGN_NAMESPACE: [u8; 20] = [0x7d; 20];
const DOTCELL_ACCOUNT_TYPE_MAINNET: &str =
    "0xd96cee56727a2bb9a21408c154d278df5095fb4b4dcfd50516156424479bfe54";
const DOTCELL_ACCOUNT_LOCK_MAINNET: &str =
    "0x9f0f0ba142b58cba2fe047546cfd8481d5b1769437cd3533e6458b21b61871ab";

/// The outputs of block 1's transaction, by index.
const CLASS: usize = 0;
const UNREADABLE_TOKEN: usize = 1;
const ISSUER: usize = 2;
const UNREADABLE_ISSUER: usize = 3;
const FOREIGN_NAME: usize = 4;

fn type_script(code_hash: &str, args: &[u8]) -> Script {
    Script {
        code_hash: code_hash.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode(args)),
    }
}

fn class_id() -> Vec<u8> {
    let mut id = ISSUER_ID.to_vec();
    id.extend_from_slice(&0u32.to_be_bytes());
    id
}

/// m-NFT class data: version, total and issued (u32 BE), configure, then
/// name, description and renderer as u16-BE vartexts.
fn class_data() -> Vec<u8> {
    let mut data = vec![0u8];
    data.extend_from_slice(&10u32.to_be_bytes());
    data.extend_from_slice(&0u32.to_be_bytes());
    data.push(0);
    for text in ["Class", "its tokens unreadable", ""] {
        data.extend_from_slice(&(text.len() as u16).to_be_bytes());
        data.extend_from_slice(text.as_bytes());
    }
    data
}

/// m-NFT issuer data: version, class count and set count (u32 BE), no info.
fn issuer_data() -> Vec<u8> {
    let mut data = vec![0u8];
    data.extend_from_slice(&1u32.to_be_bytes());
    data.extend_from_slice(&0u32.to_be_bytes());
    data
}

/// The `.cell` records payload `00 00` and the `WitnessArgs { output_type }`
/// that carries it.
fn records_witness() -> String {
    let records = [0u8, 0];
    let total = 16 + 4 + records.len();
    let mut witness = Vec::with_capacity(total);
    witness.extend_from_slice(&(total as u32).to_le_bytes());
    for _ in 0..3 {
        witness.extend_from_slice(&16u32.to_le_bytes());
    }
    witness.extend_from_slice(&(records.len() as u32).to_le_bytes());
    witness.extend_from_slice(&records);
    format!("0x{}", hex::encode(witness))
}

fn cells_account_lock() -> Script {
    Script {
        code_hash: DOTCELL_ACCOUNT_LOCK_MAINNET.to_string(),
        hash_type: "type".to_string(),
        args: "0x".to_string(),
    }
}

/// A `.cell` name `foreign` whose bytes the read reads, under the Cells
/// Account type script with a namespace that is not mainnet's.
fn foreign_name() -> (CellOutput, String) {
    let mut data = vec![3u8];
    data.extend_from_slice(&ckbadger_indexer::parser::DotCellParser::records_hash(&[
        0, 0,
    ]));
    data.extend_from_slice(&[0u8; 20]);
    data.extend_from_slice(&4_102_444_800u64.to_le_bytes()[..5]);
    data.extend_from_slice(&[HOLDER; 20]);
    data.extend_from_slice(&[HOLDER; 20]);
    data.extend_from_slice(b"foreign");
    (
        output(
            500,
            cells_account_lock(),
            Some(type_script(
                DOTCELL_ACCOUNT_TYPE_MAINNET,
                &FOREIGN_NAMESPACE,
            )),
        ),
        format!("0x{}", hex::encode(data)),
    )
}

fn tx_with_witnesses(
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

/// 1: a readable class, an m-NFT token cell its read cannot read (one byte
/// of data), a readable issuer, an issuer cell its read cannot read, the
/// foreign-namespace name, change; 2: the three that are no item spent.
fn chain() -> (Chain, Vec<BlockResponseWithCycles>) {
    use ckbadger_indexer::parser::mnft::{
        MNFT_CLASS_CODE_HASH, MNFT_ISSUER_CODE_HASH, MNFT_TOKEN_CODE_HASH,
    };
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let f0 = c.input(GENESIS_CELLBASE, 0);
    let mut token_args = class_id();
    token_args.extend_from_slice(&0u32.to_be_bytes());
    let mut witnesses = vec!["0x".to_string(); FOREIGN_NAME];
    witnesses.push(records_witness());
    let created = tx_with_witnesses(
        &mut c,
        0x0101,
        vec![f0],
        vec![
            typed(
                500,
                HOLDER,
                type_script(MNFT_CLASS_CODE_HASH, &class_id()),
                &class_data(),
            ),
            typed(
                500,
                HOLDER,
                type_script(MNFT_TOKEN_CODE_HASH, &token_args),
                &[0],
            ),
            typed(
                500,
                HOLDER,
                type_script(MNFT_ISSUER_CODE_HASH, &[0x7b; 32]),
                &issuer_data(),
            ),
            typed(
                500,
                HOLDER,
                type_script(MNFT_ISSUER_CODE_HASH, &[0x7c; 32]),
                &[0],
            ),
            foreign_name(),
            plain(FUND - 2_501, 0x20),
        ],
        witnesses,
    );
    let b1 = c.block(1, 0, vec![created]);
    let spent = [UNREADABLE_TOKEN, UNREADABLE_ISSUER, FOREIGN_NAME]
        .into_iter()
        .map(|index| c.input(0x0101, index as u32))
        .collect();
    let spend = c.tx(
        0x0201,
        spent,
        vec![plain(499, HOLDER), plain(499, HOLDER), plain(499, HOLDER)],
    );
    let b2 = c.block(2, 0, vec![spend]);
    (c, vec![genesis, b1, b2])
}

fn stores() -> (
    Arc<CkbadgerStore>,
    Arc<CkbadgerStore>,
    (tempfile::TempDir, tempfile::TempDir),
) {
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
    (domain, append, (domain_dir, append_dir))
}

/// Every route that shows the cells: 200; the class a collection, every
/// other cell of block 1 and every input of block 2 no display; the cells
/// the reads refuse no protocol decode; the class with no item.
async fn assert_answers(app: &axum::Router, chain: &Chain, path: &str) {
    let mut refused = Vec::new();
    let mut answers = std::collections::HashMap::new();
    let created = hex32(chain.tx_hash(0x0101));
    let spend = hex32(chain.tx_hash(0x0201));
    let cells_account =
        ckbadger_indexer::parser::ScriptParser::compute_script_hash(&cells_account_lock());
    let mut routes = vec![
        format!("/transactions/{created}/detail"),
        format!("/transactions/{spend}/detail"),
        format!("/addresses/{}/cells?limit=100", lock_hash(HOLDER)),
        format!("/addresses/{}/holdings", lock_hash(HOLDER)),
        format!(
            "/addresses/0x{}/cells?limit=100",
            hex::encode(&cells_account)
        ),
        format!("/assets/objects/0x{}/items", hex::encode(class_id())),
    ];
    for index in 0..=FOREIGN_NAME {
        routes.push(format!("/cells/{created}/{index}"));
    }
    for route in routes {
        let (status, json) = get_json(app, &route).await;
        if status != StatusCode::OK {
            refused.push(format!("{route}: {status} {json}"));
        }
        answers.insert(route, json);
    }
    assert!(refused.is_empty(), "{path}:\n{}", refused.join("\n"));

    let outputs = answers[&format!("/transactions/{created}/detail")]["outputs"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(outputs[CLASS]["display"]["kind"], "collection", "{path}");
    for index in [UNREADABLE_TOKEN, ISSUER, UNREADABLE_ISSUER, FOREIGN_NAME] {
        assert!(
            outputs[index]["display"].is_null(),
            "{path}: output {index}: {}",
            outputs[index]["display"]
        );
        let cell = &answers[&format!("/cells/{created}/{index}")];
        assert!(cell["display"].is_null(), "{path}: cell {index}: {cell}");
    }
    for index in [UNREADABLE_TOKEN, UNREADABLE_ISSUER, FOREIGN_NAME] {
        let cell = &answers[&format!("/cells/{created}/{index}")];
        assert!(
            cell["dataAnalysis"]["deterministic"].is_null(),
            "{path}: no protocol decode for cell {index}: {}",
            cell["dataAnalysis"]
        );
    }
    for input in answers[&format!("/transactions/{spend}/detail")]["inputs"]
        .as_array()
        .unwrap()
    {
        assert!(input["display"].is_null(), "{path}: {input}");
    }
    let items = &answers[&format!("/assets/objects/0x{}/items", hex::encode(class_id()))];
    assert_eq!(
        items["data"].as_array().map(Vec::len),
        Some(0),
        "{path}: {items}"
    );
}

#[tokio::test]
async fn an_unreadable_mnft_token_an_issuer_and_a_foreign_namespace_answer_as_ordinary_cells() {
    let (chain, blocks) = chain();
    let node = seed_ckb_chain(&blocks.iter().map(node_block).collect::<Vec<_>>());

    let (domain, append, _dirs) = stores();
    let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
    for (number, block) in blocks.iter().enumerate() {
        write_live_batch(&indexer, vec![block.clone()])
            .await
            .unwrap_or_else(|e| panic!("live block {number}: {e:#}"));
    }
    drop(indexer);
    let app = create_router(test_config_with_ckb_db_path(
        domain,
        append,
        node.path.clone(),
        Some(node.cleanup.clone()),
    ))
    .await;
    assert_answers(&app, &chain, "the live path").await;

    let (domain, append, _bulk_dirs) = stores();
    ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(&domain, &append, &blocks)
        .unwrap_or_else(|e| panic!("bulk build: {e:#}"));
    let app = create_router(test_config_with_ckb_db_path(
        domain,
        append,
        node.path.clone(),
        Some(node.cleanup.clone()),
    ))
    .await;
    assert_answers(&app, &chain, "the bulk sync").await;
}
