//! Lane X7 · what the API answers for a Nervos DAO-typed cell whose data is not 8 bytes, on the
//! chain a CKB dev node accepted (`crates/indexer/tests/dao_unspendable.rs` says how it was
//! recorded): its stores written by the indexer's live path from the recorded genesis, a block a
//! batch (`live_test_support`), the API over them, and a node built from the same blocks for
//! `ckbadger verify`'s S31 and S46.
//!
//! Main's live path stops at block 49, the first such cell, so no store holds one.

use std::path::PathBuf;

use crate::api_dao_consumed_cells::{ChainNode, NODE_VERSION};
use crate::api_layout_pins::node_block;
use crate::common::*;
use ckbadger_indexer::rpc::BlockResponseWithCycles;
use ckbadger_indexer::sync::live_test_support::{recorded_chain, restart, write_live_batch};
use ckbadger_indexer::verify::checks::{Check, CheckContext, CheckStatus, ProgressReporter};
use ckbadger_indexer::verify::dao_cells::DaoLiveCellsMatchNode;
use ckbadger_indexer::verify::dao_consumed::DaoConsumedCellsMatchNode;

const RECORDED_CHAIN: &[u8] = include_bytes!("../../indexer/tests/fixtures/x7_dev_chain_0_111.bin");
/// The dev chain's consensus `secondary_epoch_reward` (its `get_consensus`).
const SECONDARY_EPOCH_REWARD: u64 = 61_369_863_013_698;

/// Case 02: block 49, the request of deposit 0 at output 0 and the 0-byte cell at output 32.
const CASE_02: &str = "0x1773fba52469ad580da1ce871577266a655c7ac836127854cf0db85e0ee67023";
/// The four cells: transaction, index, data length.
const ODD: [(&str, u32, u64); 4] = [
    (CASE_02, 32, 0),
    (
        "0x6ea164e34fcce3ef5d993fcca8061a27d6ef3f23dc8d38e1646fdfa728397d11",
        32,
        7,
    ),
    (
        "0xa72cc23562bbbc57e5b24dbd0d4cfaab8bc9278b9d7f95672579d081eac6acba",
        32,
        9,
    ),
    (
        "0x79d2ff28d368f6dd7a440d99160cf09ede11537fbfd764d46070b717ed8011cd",
        33,
        16,
    ),
];
const CKB: u64 = 100_000_000;

/// The API over the recorded chain to block 111, its node, the operator's declaration of it.
struct Served {
    app: axum::Router,
    node: MockServer,
    declaration: PathBuf,
    _dirs: (tempfile::TempDir, tempfile::TempDir, tempfile::TempDir),
    _node_db: TestCkbChain,
}

async fn served() -> Served {
    let blocks: Vec<BlockResponseWithCycles> = recorded_chain(RECORDED_CHAIN).unwrap();
    let domain_dir = tempfile::tempdir().unwrap();
    let append_dir = tempfile::tempdir().unwrap();
    // The API reads the stores through the handles the indexer wrote with: the indexer's
    // background work may still hold RocksDB's lock when it is dropped, so the directories are
    // not opened twice in one process.
    let domain = Arc::new(CkbadgerStore::open_domain(domain_dir.path()).unwrap());
    let append = Arc::new(CkbadgerStore::open_append_only(append_dir.path()).unwrap());
    {
        domain
            .set_genesis_baseline(
                &ckbadger_indexer::genesis_baseline::derive_genesis_baseline(
                    &blocks[0].block,
                    "mainnet",
                )
                .unwrap(),
            )
            .unwrap();
        domain
            .set_secondary_epoch_reward(SECONDARY_EPOCH_REWARD)
            .unwrap();
        let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
        // Block 0 with block 1, then a block a batch: a store whose tip is this genesis alone
        // has no estimated APC (its header states epoch length 0), a refusal of main's outside
        // this lane (`crates/indexer/tests/dao_unspendable.rs`, `plan`).
        let batches = std::iter::once(blocks[..=1].to_vec())
            .chain(blocks[2..].iter().map(|block| vec![block.clone()]));
        for batch in batches {
            let first = batch[0].block.header.number.clone();
            write_live_batch(&indexer, batch)
                .await
                .unwrap_or_else(|e| panic!("the live path stopped at block {first}: {e:#}"));
        }
    }
    let seeded = seed_ckb_chain(&blocks.iter().map(node_block).collect::<Vec<_>>());
    let node = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ChainNode {
            blocks: blocks.clone(),
            anchor_left: None,
        })
        .mount(&node)
        .await;
    let mut config = AppConfig {
        ckb_rpc_url: node.uri(),
        ..test_config_with_ckb_db_path(
            domain,
            append,
            seeded.path.clone(),
            Some(seeded.cleanup.clone()),
        )
    };
    config.ckb_network = "mainnet".to_string();
    let app = create_router(config).await;
    let declaration_dir = tempfile::tempdir().unwrap();
    let declaration = declaration_dir.path().join("verify-source.toml");
    std::fs::write(
        &declaration,
        format!(
            "genesisHash = \"{}\"\nnodeVersion = \"{NODE_VERSION}\"\n\
             indexerVersion = \"{NODE_VERSION}\"\nbuildStartBlock = 0\n\
             continuousFromGenesis = true\nprovenance = \"lane x7 test\"\n",
            blocks[0].block.header.hash
        ),
    )
    .unwrap();
    Served {
        app,
        node,
        declaration,
        _dirs: (domain_dir, append_dir, declaration_dir),
        _node_db: seeded,
    }
}

impl Served {
    async fn get(&self, path: &str) -> serde_json::Value {
        let (status, json) = get_json(&self.app, path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {json}");
        json
    }

    /// `check` run against the production router over HTTP and the node, as `ckbadger verify`
    /// runs it (`--sample-count 10`, `--seed 42`).
    async fn run(
        &self,
        check: impl Check + 'static,
    ) -> ckbadger_indexer::verify::checks::CheckResult {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = self.app.clone();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (node, declaration) = (self.node.uri(), self.declaration.clone());
        let result = tokio::task::spawn_blocking(move || {
            let ctx = CheckContext {
                network: ckbadger_common::hardfork::NETWORK_MAINNET,
                api_url: format!("http://{address}/api/v1"),
                rpc_url: Some(node),
                explorer_url: None,
                http: reqwest::blocking::Client::new(),
                sample_count: 10,
                seed: 42,
                tolerance: 0.001,
                cache_dir: None,
                entities: Vec::new(),
                verify_source_path: Some(declaration),
                evidence_dir: None,
                entity_budget: Default::default(),
                source_profile: std::sync::Mutex::new(None),
            };
            check.run(&ctx, &ProgressReporter::new(None))
        })
        .await
        .unwrap();
        server.abort();
        let _ = server.await;
        result.unwrap_or_else(|e| panic!("the check errored: {e:#}"))
    }
}

/// The cell page of each cell: no `daoInfo` (it is in no DAO lifecycle), and its data decode
/// says what it is (`dao_unspendable_cell`): one `data` segment over its bytes, none for 0 bytes.
/// Its type is the Nervos DAO's, as a deposit's is.
#[tokio::test]
async fn the_cell_page_says_a_dao_typed_cell_of_another_data_length_is_neither_phase() {
    let served = served().await;
    let deposit = served
        .get("/cells/0xadbf42fa114321d54f8d1aa0f428d1a0dcf44da22c7af84036fab928bc63474e/5")
        .await;
    let dao_slug = deposit["typeCellType"].clone();
    assert_eq!(
        deposit["dataAnalysis"]["deterministic"]["kind"],
        "dao_deposit_cell"
    );
    for (tx, index, len) in ODD {
        let cell = served.get(&format!("/cells/{tx}/{index}")).await;
        assert_eq!(cell["typeCellType"], dao_slug, "{tx}:{index}");
        assert_eq!(cell["dataSize"], len, "{tx}:{index}");
        assert_eq!(cell["capacity"], (200 * CKB).to_string(), "{tx}:{index}");
        assert!(
            cell.get("daoInfo").is_none(),
            "{tx}:{index}: no DAO lifecycle record: {cell}"
        );
        let decode = &cell["dataAnalysis"]["deterministic"];
        assert_eq!(decode["kind"], "dao_unspendable_cell", "{tx}:{index}");
        let segments = decode["segments"].as_array().unwrap();
        if len == 0 {
            assert!(segments.is_empty(), "{tx}:{index}: {decode}");
        } else {
            assert_eq!(segments.len(), 1, "{tx}:{index}: {decode}");
            assert_eq!(segments[0]["label"], "data");
            assert_eq!(segments[0]["start"], 0);
            assert_eq!(segments[0]["end"], len);
        }
    }
}

/// Case 02's detail: output 0 is the withdrawing cell of the deposit spent at input 0, output 32
/// `{"phase":"unspendable","dataLength":0}`, never change; the transaction's one DAO action is
/// the request.
#[tokio::test]
async fn the_transaction_detail_reads_the_request_and_the_unspendable_output() {
    let served = served().await;
    let detail = served.get(&format!("/transactions/{CASE_02}/detail")).await;
    let outputs = detail["outputs"].as_array().unwrap();
    assert_eq!(outputs.len(), 33);
    assert_eq!(
        outputs[0]["daoPhase"],
        serde_json::json!({"phase": "withdrawing", "depositBlock": "12"})
    );
    assert_eq!(
        outputs[32]["daoPhase"],
        serde_json::json!({"phase": "unspendable", "dataLength": 0})
    );
    assert_eq!(outputs[32]["isChange"], false);
    for (index, output) in outputs.iter().enumerate() {
        if index != 0 && index != 32 {
            assert!(output.get("daoPhase").is_none(), "output {index}");
        }
    }
    assert_eq!(
        detail["inputs"][0]["daoPhase"],
        serde_json::json!({"phase": "deposit"})
    );
    // The holder's activity of case 02: its one DAO action, the request.
    let address = detail["outputs"][32]["address"]
        .as_str()
        .unwrap()
        .to_string();
    let activities = served
        .get(&format!("/addresses/{address}/activities?limit=100"))
        .await;
    let activity = activities["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|activity| activity["txHash"] == CASE_02)
        .unwrap_or_else(|| panic!("no activity of case 02: {activities}"));
    let dao_actions: Vec<&str> = activity["protocolActions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|action| action["protocol"] == "dao")
        .map(|action| action["action"].as_str().unwrap())
        .collect();
    assert_eq!(dao_actions, ["withdraw_request"], "{activity}");
}

/// The holder's holdings: the four cells are `script` cells (cells under a type script that are
/// no token, item or DAO lifecycle cell), 800 CKB counted there; its DAO holdings are its four
/// deposits and five withdrawing cells, 8,236 CKB, as are `/dao/statistics` and every total
/// built from the deposit and withdrawal records; the live-cell summary counts the four among
/// the typed cells outside the DAO lifecycle.
#[tokio::test]
async fn the_holdings_statistics_and_summary_count_the_cells_in_no_dao_deposit_total() {
    let served = served().await;
    let address = served.get(&format!("/cells/{CASE_02}/32")).await["address"]
        .as_str()
        .unwrap()
        .to_string();
    let holdings = served.get(&format!("/addresses/{address}/holdings")).await;
    let dao_lifecycle = (1001 + 1002 + 1003 + 1004 + 1005 + 1006 + 1007 + 1008 + 200) * CKB;
    assert_eq!(holdings["classes"]["script"]["cellCount"], 4, "{holdings}");
    assert_eq!(
        holdings["classes"]["script"]["capacity"],
        (800 * CKB).to_string(),
        "{holdings}"
    );
    assert_eq!(holdings["classes"]["dao"]["cellCount"], 9, "{holdings}");
    assert_eq!(
        holdings["daoCellsCapacity"],
        dao_lifecycle.to_string(),
        "{holdings}"
    );
    assert_eq!(holdings["depositCellsCount"], 4, "{holdings}");
    assert_eq!(holdings["withdrawalRequestCellsCount"], 5, "{holdings}");

    let statistics = served.get("/dao/statistics").await;
    assert_eq!(statistics["depositCellsCount"], 4, "{statistics}");
    assert_eq!(statistics["withdrawalRequestCellsCount"], 5, "{statistics}");
    assert_eq!(statistics["liveCellsCount"], 9, "{statistics}");
    assert_eq!(
        statistics["daoCapacity"],
        dao_lifecycle.to_string(),
        "{statistics}"
    );
    assert_eq!(
        statistics["pendingWithdrawalCapacity"],
        ((1001 + 1002 + 1003 + 1004 + 1005) * CKB).to_string(),
        "{statistics}"
    );

    let summary = served.get("/cells/live-summary").await;
    assert_eq!(summary["tip"]["block"], 111);
    assert_eq!(summary["classes"]["dao"], 9, "{summary}");
    assert_eq!(summary["classes"]["typedNonDao"], 7, "{summary}");
}

/// `ckbadger verify` S31 (`dao_live_cells_match_node`) against a node of the same blocks: the
/// node's live Nervos DAO-typed cells are the lifecycle's nine and the four cells outside it,
/// which are neither a missing deposit nor a finding, and the check says so.
#[tokio::test]
async fn verify_s31_holds_the_lifecycle_to_the_node_and_reports_the_cells_outside_it() {
    let served = served().await;
    let result = served.run(DaoLiveCellsMatchNode).await;
    assert_eq!(result.status, CheckStatus::Pass, "{result:#?}");
    let detail = result.detail.clone().unwrap_or_default();
    for words in [
        "9 live DAO cells at block 111 (4 deposits, 5 withdraw requests)",
        "4 live Nervos DAO-typed cells outside the DAO lifecycle",
    ] {
        assert!(detail.contains(words), "{words}: {detail}");
    }
}

/// S46 (`dao_consumed_cells_match_node`) against the same node: the five withdrawing cells
/// live at the anchor are held to their records; the cells outside the lifecycle are drawn as
/// nothing.
#[tokio::test]
async fn verify_s46_holds_the_withdrawing_cells_and_passes() {
    let served = served().await;
    let result = served.run(DaoConsumedCellsMatchNode).await;
    assert_eq!(result.status, CheckStatus::Pass, "{result:#?}");
    assert!(result.items_checked >= 5, "{result:#?}");
}
