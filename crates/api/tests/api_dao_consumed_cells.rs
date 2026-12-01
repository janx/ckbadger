//! Lane D7 (board 16, ask 7 (5), ruled as recommended): the Nervos DAO records of the cells the
//! chain has consumed are held to the node by a standing verify check, and the test helper that
//! states those records (`common::DaoHistory`) is bound to the indexer's live writer.
//!
//! One chain, written by the indexer's real live path a block a batch (`live_test_support`,
//! `LiveDaoBatch` inside it), the node's database seeded with the same blocks, and a node
//! answering the JSON-RPC calls `ckbadger verify` makes from the same blocks ([`ChainNode`]):
//! - block 1: deposits `D1` (1,000 CKB, under a lock of 33 bytes of args) and `D2` (2,000 CKB);
//! - block 2: one transaction asks to withdraw both, `R1` at output 0 (under a lock of 20 bytes
//!   of args: another occupied capacity than its deposit's) and `R2` at output 1;
//! - block 3: `R1` is completed; `R2` stays pending.
//!
//! S46 (`dao_consumed_cells_match_node`) passes over that store as the writer left it, and fails,
//! naming the cell, over the same store with one record changed each way it can disagree with
//! the node; a store from which it could read no row of a kind the chain says it holds fails it.
//! [`dao_history_states_the_rows_the_live_dao_writer_writes`] binds the helper.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::api_layout_pins::{
    hex32, lock_hash, node_block, output, plain, typed, Chain, FUND, GENESIS_C, GENESIS_CELLBASE,
    SECONDARY_EPOCH_REWARD,
};
use crate::common::*;
use ckbadger_indexer::rpc::{BlockResponseWithCycles, CellOutput, Script, TransactionView};
use ckbadger_indexer::sync::live_test_support::{restart, write_live_batch};
use ckbadger_indexer::verify::checks::{
    Check, CheckContext, CheckResult, CheckStatus, ProgressReporter,
};
use ckbadger_indexer::verify::dao_consumed::DaoConsumedCellsMatchNode;
use ckbadger_store::keys::encode_outpoint;

/// The deposits' transaction (block 1), the requests' (block 2), the completion's (block 3).
const DEPOSIT: u16 = 0x0101;
const REQUEST: u16 = 0x0201;
const COMPLETION: u16 = 0x0301;
const NODE_VERSION: &str = "0.0.0 (lane d7)";

fn dao_type() -> Script {
    Script {
        code_hash: ckbadger_indexer::parser::dao::DAO_CODE_HASH.to_string(),
        hash_type: "type".to_string(),
        args: "0x".to_string(),
    }
}

/// `D1`'s lock: 33 bytes of args, 13 more than a standard secp256k1 lock's (the divergent shape
/// mainnet holds, `docs/DAO_CALCULATIONS.md`): its request's occupied capacity is not its own.
fn wide_lock() -> Script {
    Script {
        code_hash: hex32([0x5e; 32]),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode([0x33u8; 33])),
    }
}

fn script_hash(script: &Script) -> Vec<u8> {
    compute_script_hash(
        &hex::decode(&script.code_hash[2..]).unwrap(),
        ckbadger_common::hash_type_from_label(&script.hash_type).unwrap(),
        &hex::decode(&script.args[2..]).unwrap(),
    )
}

fn dao_chain() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let deposit = c.tx(
        DEPOSIT,
        vec![c.input(GENESIS_CELLBASE, 0)],
        vec![
            (
                output(1_000, wide_lock(), Some(dao_type())),
                format!("0x{}", hex::encode([0u8; 8])),
            ),
            typed(2_000, 0x02, dao_type(), &[0u8; 8]),
            plain(FUND - 3_001, 0x20),
        ],
    );
    let b1 = c.block(1, 0, vec![deposit]);
    // each request at its deposit's input index, its data the deposit's block (RFC-0023)
    let request = c.tx(
        REQUEST,
        vec![c.input(DEPOSIT, 0), c.input(DEPOSIT, 1)],
        vec![
            typed(1_000, 0x01, dao_type(), &1u64.to_le_bytes()),
            typed(2_000, 0x02, dao_type(), &1u64.to_le_bytes()),
        ],
    );
    let b2 = c.block(2, 0, vec![request]);
    let completion = c.tx(
        COMPLETION,
        vec![c.input(REQUEST, 0)],
        vec![plain(999, 0x01)],
    );
    let b3 = c.block(3, 0, vec![completion]);
    (c, vec![genesis, b1, b2, b3])
}

/// A cell's out point as the check names it.
fn cell(chain: &Chain, tag: u16, index: u32) -> String {
    format!("{}:{index}", hex32(chain.tx_hash(tag)))
}

/// A cell's out point as the store keys it.
fn key(chain: &Chain, tag: u16, index: i16) -> [u8; 34] {
    encode_outpoint(&chain.tx_hash(tag), index)
}

/// `blocks` written by the indexer's live path, a block a batch, on fresh stores of mainnet;
/// `after` reads the domain store after each block. Every handle is closed on return.
async fn write_live(
    blocks: &[BlockResponseWithCycles],
    mut after: impl FnMut(u64, &CkbadgerStore),
) -> (tempfile::TempDir, tempfile::TempDir) {
    let domain_dir = tempfile::tempdir().unwrap();
    let append_dir = tempfile::tempdir().unwrap();
    {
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
        for (number, block) in blocks.iter().enumerate() {
            write_live_batch(&indexer, vec![block.clone()])
                .await
                .unwrap_or_else(|e| panic!("the live path stopped at block {number}: {e:#}"));
            after(number as u64, &domain);
        }
    }
    (domain_dir, append_dir)
}

/// The node of `blocks`, answering the JSON-RPC calls `ckbadger verify` makes, as a node with its
/// indexer answers them (and the API's own `get_block_economic_state`, which it answers with
/// none): a transaction with its block, a block's hash, the indexer's tip, the live Nervos DAO
/// cells (`get_cells`) and the Nervos DAO cells created and consumed in a block range
/// (`get_transactions`), each answer one page.
struct ChainNode {
    blocks: Vec<BlockResponseWithCycles>,
}

impl ChainNode {
    fn number(hex: &str) -> u64 {
        u64::from_str_radix(hex.trim_start_matches("0x"), 16).unwrap()
    }

    /// Every transaction with its block and its index in it.
    fn txs(&self) -> impl Iterator<Item = (u64, usize, &TransactionView)> {
        self.blocks.iter().enumerate().flat_map(|(number, block)| {
            block
                .block
                .transactions
                .iter()
                .enumerate()
                .map(move |(index, tx)| (number as u64, index, tx))
        })
    }

    fn output(&self, tx_hash: &str, index: u64) -> Option<&CellOutput> {
        self.txs()
            .find(|(_, _, tx)| tx.hash.eq_ignore_ascii_case(tx_hash))
            .and_then(|(_, _, tx)| tx.outputs.get(index as usize))
    }

    fn is_dao(output: &CellOutput) -> bool {
        output.type_.as_ref() == Some(&dao_type())
    }

    fn spent(&self, tx_hash: &str, index: u64) -> bool {
        self.txs().any(|(_, _, tx)| {
            tx.inputs.iter().any(|input| {
                input.previous_output.tx_hash.eq_ignore_ascii_case(tx_hash)
                    && Self::number(&input.previous_output.index) == index
            })
        })
    }

    fn answer(&self, call: &str, params: &serde_json::Value) -> Result<serde_json::Value, String> {
        let one_page = |objects: Vec<serde_json::Value>| {
            if params[3].is_null() {
                serde_json::json!({"objects": objects, "last_cursor": "0x01"})
            } else {
                serde_json::json!({"objects": [], "last_cursor": "0x02"})
            }
        };
        let tip = self.blocks.len() as u64 - 1;
        match call {
            "local_node_info" => Ok(serde_json::json!({"version": NODE_VERSION})),
            "get_block_hash" => Ok(self
                .blocks
                .get(Self::number(params[0].as_str().unwrap()) as usize)
                .map_or(serde_json::Value::Null, |block| {
                    serde_json::json!(block.block.header.hash)
                })),
            "get_indexer_tip" => Ok(serde_json::json!({
                "block_number": format!("0x{tip:x}"),
                "block_hash": self.blocks[tip as usize].block.header.hash,
            })),
            "get_transaction" => {
                let hash = params[0].as_str().unwrap();
                Ok(self
                    .txs()
                    .find(|(_, _, tx)| tx.hash.eq_ignore_ascii_case(hash))
                    .map_or(serde_json::Value::Null, |(number, _, tx)| {
                        serde_json::json!({
                            "transaction": tx,
                            "tx_status": {
                                "status": "committed",
                                "block_hash": self.blocks[number as usize].block.header.hash,
                                "block_number": format!("0x{number:x}"),
                            }
                        })
                    }))
            }
            "get_cells" | "get_transactions" => {
                if params[0]["script"] != serde_json::to_value(dao_type()).unwrap()
                    || params[0]["script_type"] != "type"
                {
                    return Err(format!("this node indexes the Nervos DAO only: {params}"));
                }
                let range =
                    params[0]["filter"]["block_range"]
                        .as_array()
                        .map_or((0, u64::MAX), |range| {
                            (
                                Self::number(range[0].as_str().unwrap()),
                                Self::number(range[1].as_str().unwrap()),
                            )
                        });
                let mut objects = Vec::new();
                for (number, tx_index, tx) in self.txs() {
                    if call == "get_transactions" && (number < range.0 || number >= range.1) {
                        continue;
                    }
                    if call == "get_transactions" {
                        for (index, input) in tx.inputs.iter().enumerate() {
                            let previous = &input.previous_output;
                            if self
                                .output(&previous.tx_hash, Self::number(&previous.index))
                                .is_some_and(Self::is_dao)
                            {
                                objects.push(serde_json::json!({
                                    "block_number": format!("0x{number:x}"),
                                    "io_index": format!("0x{index:x}"),
                                    "io_type": "input",
                                    "tx_hash": tx.hash,
                                    "tx_index": format!("0x{tx_index:x}"),
                                }));
                            }
                        }
                    }
                    for (index, output) in tx.outputs.iter().enumerate() {
                        if !Self::is_dao(output) {
                            continue;
                        }
                        if call == "get_transactions" {
                            objects.push(serde_json::json!({
                                "block_number": format!("0x{number:x}"),
                                "io_index": format!("0x{index:x}"),
                                "io_type": "output",
                                "tx_hash": tx.hash,
                                "tx_index": format!("0x{tx_index:x}"),
                            }));
                        } else if !self.spent(&tx.hash, index as u64) {
                            objects.push(serde_json::json!({
                                "block_number": format!("0x{number:x}"),
                                "out_point": {"tx_hash": tx.hash, "index": format!("0x{index:x}")},
                                "output": output,
                                "output_data": tx.outputs_data[index],
                                "tx_index": format!("0x{tx_index:x}"),
                            }));
                        }
                    }
                }
                Ok(one_page(objects))
            }
            "get_block_economic_state" => Ok(serde_json::Value::Null),
            other => Err(format!("this node does not answer {other}")),
        }
    }
}

impl wiremock::Respond for ChainNode {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
        let reply = match self.answer(body["method"].as_str().unwrap(), &body["params"]) {
            Ok(result) => serde_json::json!({"jsonrpc": "2.0", "id": body["id"], "result": result}),
            Err(message) => serde_json::json!({
                "jsonrpc": "2.0", "id": body["id"], "error": {"code": -32601, "message": message}
            }),
        };
        ResponseTemplate::new(200).set_body_json(reply)
    }
}

/// The API over the chain's stores, as the live writer left them and then changed by `change`,
/// the node, and the operator's declaration of it (`verify-source.toml`).
struct Served {
    chain: Chain,
    app: axum::Router,
    node: MockServer,
    declaration: PathBuf,
    _dirs: (tempfile::TempDir, tempfile::TempDir, tempfile::TempDir),
    _node_db: TestCkbChain,
}

/// [`Served`] with the API's reader of the node's own database open, or (`node_db: false`) not.
async fn served_with(node_db: bool, change: impl FnOnce(&CkbadgerStore, &Chain)) -> Served {
    let (chain, blocks) = dao_chain();
    let (domain_dir, append_dir) = write_live(&blocks, |_, _| {}).await;
    // a handle of the test's own: the indexer's enforced the journal discipline, which refuses
    // the direct writes of `change`
    let domain = Arc::new(CkbadgerStore::open_domain(domain_dir.path()).unwrap());
    let append = Arc::new(CkbadgerStore::open_append_only(append_dir.path()).unwrap());
    let seeded = seed_ckb_chain(&blocks.iter().map(node_block).collect::<Vec<_>>());
    let node = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ChainNode {
            blocks: blocks.clone(),
        })
        .mount(&node)
        .await;
    let ckb_db_path = if node_db {
        seeded.path.clone()
    } else {
        format!("{}/no-ckb-db-here", seeded.path)
    };
    let mut config = AppConfig {
        ckb_rpc_url: node.uri(),
        ..test_config_with_ckb_db_path(
            domain.clone(),
            append,
            ckb_db_path,
            node_db.then(|| seeded.cleanup.clone()),
        )
    };
    config.ckb_network = "mainnet".to_string();
    change(&domain, &chain);
    let app = create_router(config).await;
    let declaration_dir = tempfile::tempdir().unwrap();
    let declaration = declaration_dir.path().join("verify-source.toml");
    std::fs::write(
        &declaration,
        format!(
            "genesisHash = \"{}\"\nnodeVersion = \"{NODE_VERSION}\"\n\
             indexerVersion = \"{NODE_VERSION}\"\nbuildStartBlock = 0\n\
             continuousFromGenesis = true\nprovenance = \"lane d7 test\"\n",
            blocks[0].block.header.hash
        ),
    )
    .unwrap();
    Served {
        chain,
        app,
        node,
        declaration,
        _dirs: (domain_dir, append_dir, declaration_dir),
        _node_db: seeded,
    }
}

async fn served(change: impl FnOnce(&CkbadgerStore, &Chain)) -> Served {
    served_with(true, change).await
}

impl Served {
    /// S46 run against the production router over HTTP and the node, as `ckbadger verify` runs
    /// it (`--sample-count 10`, `--seed 42`).
    async fn check(&self) -> anyhow::Result<CheckResult> {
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
            DaoConsumedCellsMatchNode.run(&ctx, &ProgressReporter::new(None))
        })
        .await
        .unwrap();
        server.abort();
        let _ = server.await;
        result
    }

    fn cell(&self, tag: u16, index: u32) -> String {
        cell(&self.chain, tag, index)
    }
}

/// The check failed, with a finding on each of `cells` whose details say every one of `words`.
fn assert_fails_naming(result: &CheckResult, cells: &[String], words: &[&str]) {
    assert_eq!(result.status, CheckStatus::Fail, "{result:#?}");
    for cell in cells {
        let finding = result
            .findings
            .iter()
            .find(|finding| &finding.entity == cell)
            .unwrap_or_else(|| panic!("no finding names {cell}: {result:#?}"));
        let details = finding.details.join("\n");
        for word in words {
            assert!(details.contains(word), "{cell}: '{word}' not in\n{details}");
        }
    }
}

fn rewrite_deposit(
    store: &CkbadgerStore,
    key: &[u8],
    edit: impl FnOnce(&mut DaoDepositCacheEntry),
) {
    let mut entry = store.get_dao_deposit(key).unwrap().unwrap();
    edit(&mut entry);
    let mut batch = StoreBatch::new(store);
    batch.put_dao_deposit(key, &entry);
    batch.commit().unwrap();
}

fn delete_row(store: &CkbadgerStore, cf: &str, key: &[u8]) {
    let mut batch = StoreBatch::new(store);
    batch.delete_raw_cf_by_name(cf, key).unwrap();
    batch.commit().unwrap();
}

/// On the store the live writer wrote, every sampled consumed cell's record says what the node
/// says, and the result line counts the rows read of each kind: `D1`'s deposit row in status 2
/// (completed), `D2`'s in status 1 (pending), both requests' `dao_by_withdraw_tx` rows (`R1`'s
/// also through its completion's transaction detail).
#[tokio::test]
async fn the_check_passes_over_the_store_the_live_writer_wrote() {
    let served = served(|_, _| {}).await;
    let result = served
        .check()
        .await
        .unwrap_or_else(|e| panic!("the check did not complete: {e:#}"));
    assert_eq!(result.status, CheckStatus::Pass, "{result:#?}");
    assert_eq!(result.items_checked, 4, "two cells of each withdrawal");
    let detail = result.detail.clone().unwrap_or_default();
    for read in [
        "at block 3",
        "rows read: 1 dao_deposits row(s) in status 1, 1 in status 2, 2 dao_by_withdraw_tx row(s) \
         (1 through a completion's transaction detail)",
    ] {
        assert!(detail.contains(read), "'{read}' not in: {detail}");
    }
}

/// Wrong status: `D1`'s record lost its completion (the DAO-032 shape: status 1, no withdraw
/// block) though the node's block 3 spent `R1`. Both cells resolve to that record.
#[tokio::test]
async fn a_record_that_lost_its_completion_fails_naming_the_deposit_and_its_request() {
    let served = served(|store, chain| {
        rewrite_deposit(store, &key(chain, DEPOSIT, 0), |entry| {
            entry.status = 1;
            entry.withdraw_block = None;
            entry.withdraw_tx = None;
            entry.withdraw_to_output_index = None;
            entry.compensation = None;
        })
    })
    .await;
    let result = served.check().await.unwrap();
    assert_fails_naming(
        &result,
        &[served.cell(DEPOSIT, 0), served.cell(REQUEST, 0)],
        &["block 3", "withdrawing"],
    );
}

/// Wrong phase: the request `R1` is recorded as a deposit (a `dao_deposits` row of its own, no
/// `dao_by_withdraw_tx` row), so its completion's transaction detail reads it as one, though its
/// data names its deposit's block.
#[tokio::test]
async fn a_withdrawing_cell_recorded_as_a_deposit_fails_naming_it() {
    let served = served(|store, chain| {
        let entry = store
            .get_dao_deposit(&key(chain, DEPOSIT, 0))
            .unwrap()
            .unwrap();
        let mut batch = StoreBatch::new(store);
        batch.put_dao_deposit(&key(chain, REQUEST, 0), &entry);
        batch.commit().unwrap();
        delete_row(store, "dao_by_withdraw_tx", &key(chain, REQUEST, 0));
    })
    .await;
    let result = served.check().await.unwrap();
    assert_fails_naming(&result, &[served.cell(REQUEST, 0)], &["deposit", "block 1"]);
}

/// Wrong deposit block: `D2`'s record says block 2; the node created `D2` in block 1, and `R2`'s
/// data names block 1. Both cells resolve to that record.
#[tokio::test]
async fn a_wrong_deposit_block_fails_naming_the_deposit_and_its_request() {
    let served = served(|store, chain| {
        rewrite_deposit(store, &key(chain, DEPOSIT, 1), |entry| {
            entry.deposit_block_number = 2;
        })
    })
    .await;
    let result = served.check().await.unwrap();
    assert_fails_naming(
        &result,
        &[served.cell(DEPOSIT, 1), served.cell(REQUEST, 1)],
        &["deposit block 2", "block 1"],
    );
}

/// A request row pointing at another deposit: `R1`'s `dao_by_withdraw_tx` row names `D2`, whose
/// record names `R2` as its request. The API's one resolver refuses it, and the check reports
/// that refusal as the store's own statement of the disagreement, naming `R1`.
#[tokio::test]
async fn a_request_row_naming_another_deposit_fails_naming_the_request() {
    let served = served(|store, chain| {
        let mut batch = StoreBatch::new(store);
        batch.put_dao_by_withdraw_tx(&chain.tx_hash(REQUEST), 0, &key(chain, DEPOSIT, 1));
        batch.commit().unwrap();
    })
    .await;
    let result = served.check().await.unwrap();
    assert_fails_naming(
        &result,
        &[served.cell(REQUEST, 0)],
        &["its withdrawal index names deposit"],
    );
}

/// A missing request row: `R1`'s `dao_by_withdraw_tx` row is gone, so the store records the
/// consumed withdrawing cell neither as a deposit nor as a request.
#[tokio::test]
async fn a_missing_request_row_fails_naming_the_request() {
    let served = served(|store, chain| {
        delete_row(store, "dao_by_withdraw_tx", &key(chain, REQUEST, 0));
    })
    .await;
    let result = served.check().await.unwrap();
    assert_fails_naming(&result, &[served.cell(REQUEST, 0)], &["neither"]);
}

/// A missing deposit row: `D1`'s `dao_deposits` row is gone, while `R1`'s request row still
/// names it.
#[tokio::test]
async fn a_missing_deposit_row_fails_naming_the_deposit_and_its_request() {
    let served = served(|store, chain| {
        delete_row(store, "dao_deposits", &key(chain, DEPOSIT, 0));
    })
    .await;
    let result = served.check().await.unwrap();
    assert_fails_naming(&result, &[served.cell(DEPOSIT, 0)], &["neither"]);
    assert_fails_naming(
        &result,
        &[served.cell(REQUEST, 0)],
        &["which has no record"],
    );
}

/// A check that can pass while never having read a `dao_by_withdraw_tx` row is not this check:
/// with every request row gone the chain still holds two withdrawing cells, so the store must
/// hold their rows, and the check, having read none, fails on that too (not only on each cell).
#[tokio::test]
async fn reading_no_request_row_the_chain_says_the_store_holds_fails_the_check() {
    let served = served(|store, chain| {
        delete_row(store, "dao_by_withdraw_tx", &key(chain, REQUEST, 0));
        delete_row(store, "dao_by_withdraw_tx", &key(chain, REQUEST, 1));
    })
    .await;
    let result = served.check().await.unwrap();
    assert_eq!(result.status, CheckStatus::Fail, "{result:#?}");
    let guard = result
        .findings
        .iter()
        .find(|finding| finding.entity == "dao_by_withdraw_tx")
        .unwrap_or_else(|| panic!("no finding on the rows read: {result:#?}"));
    let details = guard.details.join("\n");
    assert!(
        details.contains("read no dao_by_withdraw_tx row") && details.contains("2 withdrawing"),
        "{details}"
    );
}

/// A refusal that is not the store's statement about a Nervos DAO record is no finding: with the
/// API's reader of the node's database closed, the cell page of a consumed cell answers 500, and
/// the check is an error naming the route, not a pass and not a fail.
#[tokio::test]
async fn a_refusal_that_is_not_about_a_record_is_an_error() {
    let served = served_with(false, |_, _| {}).await;
    let error = match served.check().await {
        Ok(result) => panic!("the check completed without the node's database: {result:#?}"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains("returned 500") && error.contains("CKB RocksDB reader"),
        "{error}"
    );
}

/// A `dao_deposits` / `dao_by_withdraw_tx` row, decoded.
#[derive(Debug, PartialEq)]
enum DaoRow {
    Deposit(DaoDepositCacheEntry),
    /// A request's row: its deposit's out point key.
    Request(Vec<u8>),
}

/// Every row of the two Nervos DAO record families, by family and key.
fn dao_rows(store: &CkbadgerStore) -> BTreeMap<(&'static str, Vec<u8>), DaoRow> {
    let mut rows = BTreeMap::new();
    for row in store.iterator_cf(store.cf_dao_deposits(), rocksdb::IteratorMode::Start) {
        let (key, value) = row.unwrap();
        rows.insert(
            ("dao_deposits", key.to_vec()),
            DaoRow::Deposit(bincode::deserialize(&value).unwrap()),
        );
    }
    for row in store.iterator_cf(store.cf_dao_by_withdraw_tx(), rocksdb::IteratorMode::Start) {
        let (key, value) = row.unwrap();
        rows.insert(
            ("dao_by_withdraw_tx", key.to_vec()),
            DaoRow::Request(value.to_vec()),
        );
    }
    rows
}

/// READ-J6 M3: `common::DaoHistory` mirrors, in test code, the live DAO writer's field logic for
/// a deposit, its withdrawal request and its completion; nothing held the two together. Here the
/// real live writer (`LiveDaoBatch`, through the live path a block a batch) writes the chain's
/// two histories, and after each of the three blocks every `dao_deposits` row and every
/// `dao_by_withdraw_tx` row it wrote is, decoded field for field, the row `DaoHistory` builds for
/// the same history: the deposits of block 1 (`D1` under a lock of 33 bytes of args, `D2` of 20),
/// both asked to withdraw in block 2 at their own input index (`R1` under a lock of 20 bytes:
/// another occupied capacity than `D1`'s), and `D1` completed in block 3, paying its output 0.
/// Each block's accumulated rate and time are the chain's own (its header).
#[tokio::test]
async fn dao_history_states_the_rows_the_live_dao_writer_writes() {
    let (chain, blocks) = dao_chain();
    let ar = |number: usize| {
        let dao = hex::decode(&blocks[number].block.header.dao[2..]).unwrap();
        i64::try_from(u64::from_le_bytes(dao[8..16].try_into().unwrap())).unwrap()
    };
    let time = |number: usize| {
        i64::try_from(u64::from_str_radix(&blocks[number].block.header.timestamp[2..], 16).unwrap())
            .unwrap()
    };
    let deposits = chain.tx_hash(DEPOSIT);
    let request = chain.tx_hash(REQUEST);
    let completion = chain.tx_hash(COMPLETION);
    let owner_2 = hex::decode(&lock_hash(0x02)[2..]).unwrap();
    // the histories at the state block `number` leaves them in
    let histories = |number: u64| -> Vec<DaoHistory> {
        let d1 = DaoHistory::deposit(
            &deposits,
            0,
            100_000_000_000,
            33,
            &script_hash(&wide_lock()),
            1,
            ar(1),
            time(1),
        );
        let d2 = DaoHistory::deposit(
            &deposits,
            1,
            200_000_000_000,
            20,
            &owner_2,
            1,
            ar(1),
            time(1),
        );
        match number {
            0 => vec![],
            1 => vec![d1, d2],
            2 => vec![
                d1.requested(&request, 0, 2, ar(2), 20),
                d2.requested(&request, 1, 2, ar(2), 20),
            ],
            _ => vec![
                d1.requested(&request, 0, 2, ar(2), 20)
                    .completed(&completion, 3, Some(0)),
                d2.requested(&request, 1, 2, ar(2), 20),
            ],
        }
    };
    let mut compared = Vec::new();
    write_live(&blocks, |number, store| {
        let built = test_store();
        let mut batch = StoreBatch::new(&built);
        for history in histories(number) {
            history.put(&mut batch);
        }
        batch.commit().unwrap();
        let (written, built) = (dao_rows(store), dao_rows(&built));
        assert_eq!(
            written, built,
            "after block {number}: the writer's rows (left) against DaoHistory's (right)"
        );
        compared.push((number, written.len()));
    })
    .await;
    // block 0 writes no row; then the two deposits; then their two request rows beside them
    assert_eq!(compared, vec![(0, 0), (1, 2), (2, 4), (3, 4)]);
}
