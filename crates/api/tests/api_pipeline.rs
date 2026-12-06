//! `GET /api/v1/pipeline` — the transaction-pipeline snapshot.
//!
//! Every fixture is a contiguous chain seeded into BOTH stores exactly the way
//! production reads them: ckbadger block headers + tx index rows (the store
//! view) and a CKB-node-format RocksDB holding the real blocks (proposal zones,
//! uncles, transaction hashes). The node RPC answers `get_block_economic_state`
//! for the cellbase reward targets and the tx pool, from wiremock.

mod common;

use common::*;
use std::collections::BTreeMap;
use std::time::Duration;

use ckbadger_api::routes::PIPELINE_TIP_WAIT;

use ckb_types::bytes::Bytes;
use ckb_types::core::{BlockBuilder, BlockView, EpochNumberWithFraction, TransactionView};
use ckb_types::packed::{self, ProposalShortId};
use ckb_types::prelude::*;

// ---------------------------------------------------------------------------
// Fixture chain
// ---------------------------------------------------------------------------

/// A non-cellbase fixture transaction with the values the store records for it.
#[derive(Clone)]
struct FixtureTx {
    tx: TransactionView,
    fee: i64,
    cycles: Option<i64>,
}

/// A distinct transaction whose molecule grows with `extra_bytes` (the size
/// lives in `raw` so it is part of the hash and of the serialized size).
fn fixture_tx(seed: u32, extra_bytes: usize) -> FixtureTx {
    let mut dep = [0u8; 32];
    dep[..4].copy_from_slice(&seed.to_le_bytes());
    dep[31] = 0xA5;
    let tx = ckb_types::core::TransactionBuilder::default()
        .header_dep(packed::Byte32::new(dep))
        .output(packed::CellOutput::new_builder().build())
        .output_data(Bytes::from(vec![0x5Au8; extra_bytes]).pack())
        .build();
    FixtureTx {
        tx,
        fee: 1_000 + i64::from(seed),
        cycles: Some(1_000_000 + i64::from(seed)),
    }
}

fn short_id(tx: &FixtureTx) -> ProposalShortId {
    tx.tx.proposal_short_id()
}

fn hex32(hash: [u8; 32]) -> String {
    format!("0x{}", hex::encode(hash))
}

fn tx_hash(tx: &FixtureTx) -> String {
    let hash: [u8; 32] = tx.tx.hash().unpack();
    hex32(hash)
}

fn short_id_hex(id: &ProposalShortId) -> String {
    format!("0x{}", hex::encode(id.as_slice()))
}

/// What one block of the fixture chain carries besides its cellbase.
#[derive(Clone, Default)]
struct BlockSpec {
    proposals: Vec<ProposalShortId>,
    /// One entry per embedded uncle: that uncle's proposal zone.
    uncles: Vec<Vec<ProposalShortId>>,
    txs: Vec<FixtureTx>,
    cellbase: CellbaseOutput,
}

/// The finalization delay under the mainnet consensus fixture: farthest + 1.
const FINALIZATION_DELAY: u64 = 11;

/// What a fixture block's cellbase outputs.
#[derive(Clone, Copy, Default)]
enum CellbaseOutput {
    /// What CKB requires: nothing up to [`FINALIZATION_DELAY`], above it one
    /// output paying [`BLOCK_ECONOMIC_STATE_REWARD_TOTAL`] (the reward every
    /// mocked `get_block_economic_state` reports) to the target's lock.
    #[default]
    ByConsensus,
    /// No output.
    Nothing,
    /// One output of this capacity, to the target's lock.
    Paying(u64),
}

/// The lock block `number`'s miner names in its cellbase witness: a
/// secp256k1-shaped script (20-byte args), so a cell under it occupies
/// 8 + 32 + 1 + 20 = 61 CKB.
fn miner_lock(number: u64) -> packed::Script {
    let mut args = [0u8; 20];
    args[..8].copy_from_slice(&number.to_le_bytes());
    packed::Script::new_builder()
        .code_hash(packed::Byte32::new([0x9B; 32]))
        .hash_type(ckb_types::core::ScriptHashType::Type.into())
        .args(Bytes::from(args.to_vec()).pack())
        .build()
}

/// Block `number`'s cellbase: the reward output `output` asks for, and a
/// witness naming the block's miner lock.
fn fixture_cellbase(number: u64, output: CellbaseOutput) -> TransactionView {
    let capacity = match output {
        CellbaseOutput::ByConsensus if number > FINALIZATION_DELAY => {
            Some(BLOCK_ECONOMIC_STATE_REWARD_TOTAL)
        }
        CellbaseOutput::ByConsensus | CellbaseOutput::Nothing => None,
        CellbaseOutput::Paying(capacity) => Some(capacity),
    };
    let witness = packed::CellbaseWitness::new_builder()
        .lock(miner_lock(number))
        .message(Bytes::new().pack())
        .build();
    let mut cellbase = ckb_types::core::TransactionBuilder::default()
        .input(packed::CellInput::new_cellbase_input(number))
        .witness(witness.as_bytes().pack());
    if let Some(capacity) = capacity {
        let target = number
            .checked_sub(FINALIZATION_DELAY)
            .expect("a paying cellbase has a target");
        cellbase = cellbase
            .output(
                packed::CellOutput::new_builder()
                    .capacity(capacity.pack())
                    .lock(miner_lock(target))
                    .build(),
            )
            .output_data(Bytes::new().pack());
    }
    cellbase.build()
}

/// Blocks `0..=tip`, each with a cellbase at index 0.
struct FixtureChain {
    blocks: Vec<BlockView>,
    specs: BTreeMap<u64, BlockSpec>,
}

impl FixtureChain {
    fn build(tip: u64, mut specs: BTreeMap<u64, BlockSpec>) -> Self {
        let epoch = EpochNumberWithFraction::new(1, 0, 1800);
        let mut blocks: Vec<BlockView> = Vec::new();
        let mut parent = packed::Byte32::zero();
        for number in 0..=tip {
            let spec = specs.entry(number).or_default().clone();
            let cellbase = fixture_cellbase(number, spec.cellbase);
            let mut builder = BlockBuilder::default()
                .number(number.pack())
                .epoch(epoch.pack())
                .parent_hash(parent.clone())
                .timestamp((1_700_000_000_000u64 + number * 10_000).pack())
                .transaction(cellbase);
            for tx in &spec.txs {
                builder = builder.transaction(tx.tx.clone());
            }
            for id in &spec.proposals {
                builder = builder.proposal(id.clone());
            }
            for (i, uncle_zone) in spec.uncles.iter().enumerate() {
                let mut uncle = BlockBuilder::default()
                    .number((number - 1).pack())
                    .epoch(epoch.pack())
                    .nonce((0xBEEF_0000u128 + i as u128).pack());
                for id in uncle_zone {
                    uncle = uncle.proposal(id.clone());
                }
                builder = builder.uncle(uncle.build().as_uncle());
            }
            let block = builder.build();
            parent = block.hash();
            blocks.push(block);
        }
        Self { blocks, specs }
    }

    fn tip(&self) -> u64 {
        (self.blocks.len() - 1) as u64
    }

    /// The chain with block `number` rebuilt to name `0xEE…` as its parent:
    /// the store indexes it at its height like any other block, so the node
    /// block at `number` does not link to the store's block below it (C5).
    /// The store keeps no parent hash to corrupt.
    fn with_broken_parent(mut self, number: u64) -> Self {
        let block = &self.blocks[number as usize];
        let rebuilt = block
            .as_advanced_builder()
            .parent_hash(packed::Byte32::new([0xEE; 32]))
            .build();
        self.blocks[number as usize] = rebuilt;
        self
    }

    fn hash(&self, number: u64) -> [u8; 32] {
        self.blocks[number as usize].hash().unpack()
    }

    fn hash_hex(&self, number: u64) -> String {
        hex32(self.hash(number))
    }

    fn uncle_hash_hex(&self, number: u64, index: usize) -> String {
        let hash: [u8; 32] = self.blocks[number as usize]
            .uncles()
            .get(index)
            .expect("fixture uncle")
            .hash()
            .unpack();
        hex32(hash)
    }

    fn cellbase_hash_hex(&self, number: u64) -> String {
        let hash: [u8; 32] = self.blocks[number as usize].transactions()[0]
            .hash()
            .unpack();
        hex32(hash)
    }
}

/// The serialized size CKB counts for a transaction: molecule + 4.
fn size_in_block(tx: &TransactionView) -> i64 {
    tx.data().as_slice().len() as i64 + 4
}

/// What the store side of the fixture should look like. Each knob breaks one
/// invariant on purpose; the default is a coherent chain.
#[derive(Default)]
struct StoreSeed {
    /// Block whose tx index row 0 is stored as a non-cellbase (C3).
    no_cellbase: Option<u64>,
    /// The store's sync tip when the indexer lags the node: blocks above it
    /// are in the node DB only. `None` indexes the whole chain.
    indexed_tip: Option<u64>,
}

fn seed_store(chain: &FixtureChain, seed: &StoreSeed) -> Arc<CkbadgerStore> {
    let store = test_store();
    let indexed_tip = seed.indexed_tip.unwrap_or(chain.tip());
    let mut batch = StoreBatch::new(store.as_ref());
    for number in 0..=indexed_tip {
        put_block_rows(&mut batch, chain, number, seed);
    }
    batch.commit().unwrap();
    set_sync_tip(&store, chain, indexed_tip);
    store
}

/// What the indexer writes for one block: its header and its tx index rows.
fn put_block_rows(batch: &mut StoreBatch, chain: &FixtureChain, number: u64, seed: &StoreSeed) {
    let block = &chain.blocks[number as usize];
    let hash: [u8; 32] = block.hash().unpack();
    let spec = &chain.specs[&number];
    let header_cycles: Option<i64> = spec.txs.iter().map(|tx| tx.cycles).sum::<Option<i64>>();
    batch.put_block_header(
        number as i64,
        &CachedBlockHeader {
            hash: hash.to_vec(),
            timestamp: block.timestamp() as i64,
            epoch_number: 1,
            epoch_index: 0,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: block.transactions().len() as i32,
            uncles_count: block.uncles().data().len() as i32,
            proposals_count: block.data().proposals().len() as i32,
            // A real target (mainnet's at genesis): the block and network
            // statistics routes read a difficulty from it (round 3 after the
            // gate, A3, asks them of this fixture).
            compact_target: 0x1a08_a97e,
            miner_lock_hash: None,
            cycles: header_cycles,
            chain_time_ms: block.timestamp() as i64,
        },
    );
    for (index, tx) in block.transactions().iter().enumerate() {
        let tx_hash: [u8; 32] = tx.hash().unpack();
        let (fee, cycles) = if index == 0 {
            (0, None)
        } else {
            let fixture = &spec.txs[index - 1];
            (fixture.fee, fixture.cycles)
        };
        batch.put_tx_hash_map(&tx_hash, number as i64, index as i32);
        batch.put_tx_index(
            number as i64,
            index as i32,
            &TxIndexEntry {
                tx_hash,
                is_cellbase: index == 0 && seed.no_cellbase != Some(number),
                timestamp: block.timestamp() as i64,
                inputs_count: 1,
                outputs_count: 1,
                fee,
                tx_size: tx.data().as_slice().len() as i32,
                cycles,
                semantic_tags: 0,
            },
        );
    }
}

fn set_sync_tip(store: &CkbadgerStore, chain: &FixtureChain, number: u64) {
    let hash = chain.hash(number);
    store
        .update_sync_status(|s| {
            s.tip_block_number = number as i64;
            s.tip_block_hash = hash.to_vec();
        })
        .unwrap();
}

/// The indexer catching up by one block: the block's rows first, then the
/// sync tip, as live sync commits them.
fn index_block(store: &CkbadgerStore, chain: &FixtureChain, number: u64) {
    let mut batch = StoreBatch::new(store);
    put_block_rows(&mut batch, chain, number, &StoreSeed::default());
    batch.commit().unwrap();
    set_sync_tip(store, chain, number);
}

/// `get_block_economic_state` for every block the fixture's cellbases pay:
/// block `X - 11` is finalized at `X` (mainnet window: farthest 10).
async fn mount_reward_targets(server: &MockServer, chain: &FixtureChain) {
    let pairs: Vec<(String, String)> = (FINALIZATION_DELAY + 1..=chain.tip())
        .map(|x| (chain.hash_hex(x - FINALIZATION_DELAY), chain.hash_hex(x)))
        .collect();
    let pairs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(target, finalized_at)| (target.as_str(), finalized_at.as_str()))
        .collect();
    mount_block_economic_state_rpc(server, &pairs).await;
}

struct PipelineApp {
    /// The production router behind this binary's [`REQUESTS`] gate.
    app: axum::Router,
    /// The same router without the gate, for the one test that holds the gate
    /// exclusively while its own request runs.
    ungated_app: axum::Router,
    store: Arc<CkbadgerStore>,
    server: MockServer,
    _chain_db: TestCkbChain,
}

/// The read view is process-wide: `pinned_read_scopes()` counts the requests
/// of every test in this binary. Each request runs under a shared permit;
/// the test that asserts a waiting request pins nothing holds the permit
/// exclusively, so no other test's request is in flight while it counts.
static REQUESTS: tokio::sync::RwLock<()> = tokio::sync::RwLock::const_new(());

async fn shared_request_permit(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let _permit = REQUESTS.read().await;
    next.run(request).await
}

fn gated(app: axum::Router) -> axum::Router {
    app.layer(axum::middleware::from_fn(shared_request_permit))
}

/// Seed both stores from `chain`, point the node RPC at a wiremock that
/// answers the reward targets and an empty tx pool at the chain's tip, and
/// mount the production router.
async fn pipeline_app(chain: &FixtureChain, seed: StoreSeed) -> PipelineApp {
    let empty_pool = PoolRpc {
        tip_number: chain.tip(),
        tip_hash: chain.hash_hex(chain.tip()),
        pending: vec![],
        proposed: vec![],
    };
    pipeline_app_with(chain, seed, &chain.blocks, true, Some(empty_pool)).await
}

async fn pipeline_app_with(
    chain: &FixtureChain,
    seed: StoreSeed,
    node_blocks: &[BlockView],
    mount_rewards: bool,
    pool: Option<PoolRpc>,
) -> PipelineApp {
    pipeline_app_configured(chain, seed, node_blocks, mount_rewards, pool, |_| {}).await
}

/// [`pipeline_app_with`], with `configure` adjusting the API config last.
async fn pipeline_app_configured(
    chain: &FixtureChain,
    seed: StoreSeed,
    node_blocks: &[BlockView],
    mount_rewards: bool,
    pool: Option<PoolRpc>,
    configure: impl FnOnce(&mut AppConfig),
) -> PipelineApp {
    let store = seed_store(chain, &seed);
    let chain_db = seed_ckb_chain(node_blocks);
    let server = MockServer::start().await;
    if mount_rewards {
        mount_reward_targets(&server, chain).await;
    }
    if let Some(pool) = pool {
        mount_tx_pool_rpc_at(&server, &pool).await;
    }
    let mut config = test_config_with_ckb_db_path(
        store.clone(),
        store.clone(),
        chain_db.path.clone(),
        Some(chain_db.cleanup.clone()),
    );
    config.ckb_rpc_url = server.uri();
    configure(&mut config);
    let ungated_app = create_router(config).await;
    PipelineApp {
        app: gated(ungated_app.clone()),
        ungated_app,
        store,
        server,
        _chain_db: chain_db,
    }
}

fn block_json(json: &serde_json::Value, number: u64) -> &serde_json::Value {
    json["blocks"]
        .as_array()
        .expect("blocks array")
        .iter()
        .find(|b| b["number"] == number)
        .unwrap_or_else(|| panic!("block {number} in snapshot: {json}"))
}

fn proposal_json<'a>(block: &'a serde_json::Value, id: &ProposalShortId) -> &'a serde_json::Value {
    let id = short_id_hex(id);
    block["proposals"]
        .as_array()
        .expect("proposals array")
        .iter()
        .find(|p| p["shortId"] == id.as_str())
        .unwrap_or_else(|| panic!("proposal {id} in block {block}"))
}

fn tx_json<'a>(block: &'a serde_json::Value, hash: &str) -> &'a serde_json::Value {
    block["txs"]
        .as_array()
        .expect("txs array")
        .iter()
        .find(|t| t["hash"] == hash)
        .unwrap_or_else(|| panic!("tx {hash} in block {block}"))
}

fn specs(entries: Vec<(u64, BlockSpec)>) -> BTreeMap<u64, BlockSpec> {
    entries.into_iter().collect()
}

// ---------------------------------------------------------------------------
// Chain section
// ---------------------------------------------------------------------------

#[tokio::test]
async fn r3_pipeline_deep_fork_dispatch_stops_above_the_fork_point() {
    let mut boundary = fixture_tx(101, 0);
    boundary.cycles = None;
    let mut above = fixture_tx(102, 0);
    above.cycles = None;
    let chain = FixtureChain::build(
        101,
        specs(vec![
            (
                98,
                BlockSpec {
                    proposals: vec![short_id(&boundary)],
                    ..Default::default()
                },
            ),
            (
                99,
                BlockSpec {
                    proposals: vec![short_id(&above)],
                    ..Default::default()
                },
            ),
            (
                100,
                BlockSpec {
                    txs: vec![boundary],
                    ..Default::default()
                },
            ),
            (
                101,
                BlockSpec {
                    txs: vec![above],
                    ..Default::default()
                },
            ),
        ]),
    );
    let requests = tempfile::tempdir().unwrap();
    let fixture = pipeline_app_configured(
        &chain,
        StoreSeed::default(),
        &chain.blocks,
        true,
        Some(PoolRpc {
            tip_number: chain.tip(),
            tip_hash: chain.hash_hex(chain.tip()),
            pending: vec![],
            proposed: vec![],
        }),
        |config| {
            seed_deep_fork_pause(&config.store, 100);
            config.cycles_request_dir = Some(requests.path().to_path_buf());
        },
    )
    .await;
    let (status, body) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(
        requests.path().join("blk_100").exists(),
        "the retained fork point can replay"
    );
    assert!(
        !requests.path().join("blk_101").exists(),
        "deep-fork blocks must not enqueue replay"
    );
}

#[tokio::test]
async fn r3_pipeline_failed_scalar_is_terminal_and_never_enqueues_again() {
    let mut failed = fixture_tx(103, 0);
    failed.cycles = Some(-1);
    let chain = FixtureChain::build(
        13,
        specs(vec![
            (
                3,
                BlockSpec {
                    proposals: vec![short_id(&failed)],
                    ..Default::default()
                },
            ),
            (
                5,
                BlockSpec {
                    txs: vec![failed.clone()],
                    ..Default::default()
                },
            ),
        ]),
    );
    let requests = tempfile::tempdir().unwrap();
    let fixture = pipeline_app_configured(
        &chain,
        StoreSeed::default(),
        &chain.blocks,
        true,
        Some(PoolRpc {
            tip_number: chain.tip(),
            tip_hash: chain.hash_hex(chain.tip()),
            pending: vec![],
            proposed: vec![],
        }),
        |config| {
            let mut header = config.store.get_block_header(5).unwrap().unwrap();
            header.cycles = None;
            let mut batch = StoreBatch::new(&config.store);
            batch.put_block_header(5, &header);
            batch.commit().unwrap();
            config.cycles_request_dir = Some(requests.path().to_path_buf());
        },
    )
    .await;
    for _ in 0..2 {
        let (status, body) = get_json(&fixture.app, "/pipeline").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let block = block_json(&body, 5);
        assert_eq!(block["cycles"], serde_json::Value::Null);
        assert_eq!(block["cyclesPending"], false);
        assert_eq!(tx_json(block, &tx_hash(&failed))["cyclesStatus"], "failed");
    }
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(std::fs::read_dir(requests.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn test_pipeline_chain_blocks_and_proposal_states() {
    let committed_close = fixture_tx(1, 40);
    let committed_far = fixture_tx(2, 400);
    let small = fixture_tx(3, 0);
    let expired_id = ProposalShortId::new([0x11; 10]);
    let waiting_id = ProposalShortId::new([0x22; 10]);
    let early_id = ProposalShortId::new([0x33; 10]);

    let chain = FixtureChain::build(
        13,
        specs(vec![
            (
                2,
                BlockSpec {
                    proposals: vec![expired_id.clone()],
                    ..Default::default()
                },
            ),
            (
                3,
                BlockSpec {
                    proposals: vec![short_id(&committed_close), short_id(&small)],
                    ..Default::default()
                },
            ),
            (
                4,
                BlockSpec {
                    proposals: vec![short_id(&committed_far)],
                    ..Default::default()
                },
            ),
            (
                5,
                BlockSpec {
                    txs: vec![committed_close.clone(), small.clone()],
                    ..Default::default()
                },
            ),
            (
                11,
                BlockSpec {
                    txs: vec![committed_far.clone()],
                    ..Default::default()
                },
            ),
            (
                12,
                BlockSpec {
                    proposals: vec![waiting_id.clone()],
                    ..Default::default()
                },
            ),
            (
                13,
                BlockSpec {
                    proposals: vec![early_id.clone()],
                    ..Default::default()
                },
            ),
        ]),
    );
    let fixture = pipeline_app(&chain, StoreSeed::default()).await;

    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");

    // The consensus the snapshot was derived under travels with it.
    assert_eq!(json["consensus"]["proposalWindowClosest"], 2);
    assert_eq!(json["consensus"]["proposalWindowFarthest"], 10);
    assert_eq!(json["consensus"]["maxBlockBytes"], 597_000);
    assert_eq!(json["consensus"]["maxBlockCycles"], 3_500_000_000u64);
    assert_eq!(json["consensus"]["maxBlockProposals"], 1500);
    assert_eq!(json["tip"]["number"], 13);
    assert_eq!(json["tip"]["hash"], chain.hash_hex(13));

    // Newest first. Genesis is not a pipeline block (not mined, proposes and
    // commits nothing), so a 14-block chain shows 13 cards.
    let numbers: Vec<u64> = json["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["number"].as_u64().unwrap())
        .collect();
    assert_eq!(numbers, (1..=13).rev().collect::<Vec<u64>>());
    let b13 = block_json(&json, 13);
    assert_eq!(b13["hash"], chain.hash_hex(13));
    assert_eq!(b13["parentHash"], chain.hash_hex(12));

    // The four proposal states, each on the block that carries it.
    let expired = proposal_json(block_json(&json, 2), &expired_id);
    assert_eq!(expired["state"], "expired");
    assert_eq!(expired["txHash"], serde_json::Value::Null);
    // re-pinned (lane Q fix round, READ-Q Q3): a proposal's commitments are the one resolver's
    // list (`commitments`), not one `committedBlock`
    assert_eq!(expired["commitments"], serde_json::json!([]));
    assert_eq!(expired["uncleIndex"], serde_json::Value::Null);

    let close = proposal_json(block_json(&json, 3), &short_id(&committed_close));
    assert_eq!(close["state"], "committed");
    assert_eq!(close["txHash"], tx_hash(&committed_close));
    assert_eq!(close["commitments"][0]["block"], 5);
    assert_eq!(
        close["commitments"][0]["committedOn"],
        serde_json::Value::Null
    );

    let far = proposal_json(block_json(&json, 4), &short_id(&committed_far));
    assert_eq!(far["state"], "committed");
    assert_eq!(far["commitments"][0]["block"], 11);

    let waiting = proposal_json(block_json(&json, 12), &waiting_id);
    assert_eq!(waiting["state"], "waiting");
    let early = proposal_json(block_json(&json, 13), &early_id);
    assert_eq!(early["state"], "early");

    // Committed transactions and their proposal attribution.
    let b5 = block_json(&json, 5);
    assert_eq!(b5["txCount"], 3, "cellbase counts: {b5}");
    let close_tx = tx_json(b5, &tx_hash(&committed_close));
    assert_eq!(close_tx["proposedIn"]["block"], 3);
    assert_eq!(
        close_tx["proposedIn"]["uncleIndex"],
        serde_json::Value::Null
    );
    assert_eq!(close_tx["size"], size_in_block(&committed_close.tx));
    assert_eq!(close_tx["fee"], committed_close.fee.to_string());
    assert_eq!(
        close_tx["feeRate"],
        (committed_close.fee * 1000 / size_in_block(&committed_close.tx)).to_string()
    );
    assert_eq!(close_tx["cycles"], committed_close.cycles.unwrap());
    assert_eq!(close_tx["cyclesStatus"], "done");
    // Bytes = Σ (molecule + 4) over every transaction, cellbase included.
    let block5 = &chain.blocks[5];
    let expected_bytes: i64 = block5.transactions().iter().map(size_in_block).sum();
    assert_eq!(b5["bytes"], expected_bytes);
    assert_eq!(b5["cellbase"]["hash"], chain.cellbase_hash_hex(5));
    assert_eq!(
        b5["cellbase"]["size"],
        size_in_block(&block5.transactions()[0])
    );
    // Largest first.
    let sizes: Vec<i64> = b5["txs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["size"].as_i64().unwrap())
        .collect();
    assert!(sizes.windows(2).all(|w| w[0] >= w[1]), "{sizes:?}");
    assert_eq!(b5["omittedTxs"], 0);
    assert_eq!(
        b5["cycles"],
        committed_close.cycles.unwrap() + small.cycles.unwrap()
    );
    assert_eq!(b5["cyclesPending"], false);
    assert_eq!(b5["uncles"], serde_json::json!([]));

    let b11 = block_json(&json, 11);
    assert_eq!(
        tx_json(b11, &tx_hash(&committed_far))["proposedIn"]["block"],
        4
    );
}

/// Lane Q fix round (READ-Q Q3): the finding's case on the home page. 6 proposes
/// a transaction itself; 8 includes an uncle (a sibling at 7) that carried the
/// same id; 8 commits the transaction on 6's proposal, before the copy's
/// window (10..) opens. The window scan the pipeline kept called the copy
/// waiting, then expired; the one resolver says what the block page says.
#[tokio::test]
async fn pipeline_states_an_uncle_copy_committed_on_an_earlier_proposal() {
    let tx = fixture_tx(9, 10);
    let chain = FixtureChain::build(
        12,
        specs(vec![
            (
                6,
                BlockSpec {
                    proposals: vec![short_id(&tx)],
                    ..Default::default()
                },
            ),
            (
                8,
                BlockSpec {
                    uncles: vec![vec![short_id(&tx)]],
                    txs: vec![tx.clone()],
                    ..Default::default()
                },
            ),
        ]),
    );
    let fixture = pipeline_app(&chain, StoreSeed::default()).await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");

    let copy = proposal_json(block_json(&json, 8), &short_id(&tx));
    assert_eq!(copy["uncleIndex"], 0, "{copy}");
    assert_eq!(copy["state"], "committed", "{copy}");
    assert_eq!(copy["txHash"], tx_hash(&tx), "{copy}");
    assert_eq!(
        copy["commitments"],
        serde_json::json!([{
            "txHash": tx_hash(&tx),
            "block": 8,
            "committedOn": { "block": 6, "uncleNumber": null },
        }]),
        "{copy}"
    );
    // 6's own proposal is the one it was committed on: inside its window, no other block
    let own = proposal_json(block_json(&json, 6), &short_id(&tx));
    assert_eq!(own["commitments"][0]["block"], 8, "{own}");
    assert_eq!(
        own["commitments"][0]["committedOn"],
        serde_json::Value::Null,
        "{own}"
    );
}

#[tokio::test]
async fn test_pipeline_uncle_proposals_count_at_including_block() {
    let via_uncle = fixture_tx(7, 10);
    let own = ProposalShortId::new([0x44; 10]);
    let uncle_only = ProposalShortId::new([0x55; 10]);

    let chain = FixtureChain::build(
        12,
        specs(vec![
            (
                6,
                BlockSpec {
                    proposals: vec![own.clone()],
                    uncles: vec![vec![short_id(&via_uncle), uncle_only.clone()]],
                    ..Default::default()
                },
            ),
            (
                8,
                BlockSpec {
                    txs: vec![via_uncle.clone()],
                    ..Default::default()
                },
            ),
        ]),
    );
    let fixture = pipeline_app(&chain, StoreSeed::default()).await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");

    let b6 = block_json(&json, 6);
    assert_eq!(
        b6["uncles"],
        serde_json::json!([{ "number": 5, "hash": chain.uncle_hash_hex(6, 0) }])
    );
    // Zone order: the block's own proposals first, then its uncles'.
    let ids: Vec<&str> = b6["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["shortId"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        vec![
            short_id_hex(&own),
            short_id_hex(&short_id(&via_uncle)),
            short_id_hex(&uncle_only)
        ]
    );
    assert_eq!(
        proposal_json(b6, &own)["uncleIndex"],
        serde_json::Value::Null
    );
    let carried = proposal_json(b6, &short_id(&via_uncle));
    assert_eq!(carried["uncleIndex"], 0);
    assert_eq!(carried["state"], "committed");
    assert_eq!(carried["commitments"][0]["block"], 8);
    assert_eq!(proposal_json(b6, &uncle_only)["uncleIndex"], 0);

    // The uncle-borne proposal counts at the block that embeds the uncle (6),
    // not at the uncle's own height (5).
    let committed = tx_json(block_json(&json, 8), &tx_hash(&via_uncle));
    assert_eq!(committed["proposedIn"]["block"], 6);
    assert_eq!(committed["proposedIn"]["uncleIndex"], 0);
}

#[tokio::test]
async fn test_pipeline_committed_tx_proposed_in_earliest_in_window() {
    let twice = fixture_tx(9, 0);
    let chain = FixtureChain::build(
        8,
        specs(vec![
            (
                2,
                BlockSpec {
                    proposals: vec![short_id(&twice)],
                    ..Default::default()
                },
            ),
            (
                4,
                BlockSpec {
                    proposals: vec![short_id(&twice)],
                    ..Default::default()
                },
            ),
            (
                6,
                BlockSpec {
                    txs: vec![twice.clone()],
                    ..Default::default()
                },
            ),
        ]),
    );
    let fixture = pipeline_app(&chain, StoreSeed::default()).await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");

    let committed = tx_json(block_json(&json, 6), &tx_hash(&twice));
    assert_eq!(
        committed["proposedIn"]["block"], 2,
        "the earliest proposal in [c - farthest, c - closest] is the one the proposal reward pays"
    );
}

#[tokio::test]
async fn test_pipeline_cellbase_pays_finalized_block() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    let fixture = pipeline_app(&chain, StoreSeed::default()).await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");

    for x in [12u64, 13] {
        assert_eq!(
            block_json(&json, x)["cellbase"]["pays"],
            serde_json::json!({
                "number": x - 11,
                "hash": chain.hash_hex(x - 11),
                "reward": expected_reward(MOCK_MINER_REWARD, true),
            }),
            "block {x}'s cellbase pays block {}",
            x - 11
        );
    }
    // Blocks 1..=11 pay nothing: their target would be genesis or earlier.
    for x in 1u64..=11 {
        assert_eq!(
            block_json(&json, x)["cellbase"]["pays"],
            serde_json::Value::Null,
            "block {x}"
        );
    }
}

#[tokio::test]
async fn test_pipeline_cellbase_target_finalized_elsewhere_fails() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    // The node says block 2 was finalized at block 12, not 13 (C4).
    let server_pairs = [
        (chain.hash_hex(1), chain.hash_hex(12)),
        (chain.hash_hex(2), chain.hash_hex(12)),
    ];
    let pairs: Vec<(&str, &str)> = server_pairs
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let fixture = pipeline_app_with(
        &chain,
        StoreSeed::default(),
        &chain.blocks,
        false,
        Some(PoolRpc {
            tip_number: chain.tip(),
            tip_hash: chain.hash_hex(chain.tip()),
            pending: vec![],
            proposed: vec![],
        }),
    )
    .await;
    mount_block_economic_state_rpc(&fixture.server, &pairs).await;

    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "got {json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("C4"), "{message}");
    assert!(message.contains(&chain.hash_hex(13)), "{message}");
    assert!(message.contains(&chain.hash_hex(2)), "{message}");
}

/// The `reward` a cellbase pays as `/pipeline` serves it: exact shannons.
fn expected_reward(reward: MockMinerReward, paid: bool) -> serde_json::Value {
    serde_json::json!({
        "primary": reward.primary.to_string(),
        "secondary": reward.secondary.to_string(),
        "committed": reward.committed.to_string(),
        "proposal": reward.proposal.to_string(),
        "total": reward.total().to_string(),
        "paid": paid,
    })
}

/// `get_block_economic_state` requests the node received.
async fn economic_state_calls(server: &MockServer) -> usize {
    server
        .received_requests()
        .await
        .expect("wiremock records requests")
        .iter()
        .filter(|request| {
            let body: serde_json::Value =
                serde_json::from_slice(&request.body).expect("node RPC request bodies are JSON");
            body["method"] == "get_block_economic_state"
        })
        .count()
}

/// The reward the cellbase pays is the target's `miner_reward`, part by part,
/// and its output holds exactly the total (C6).
#[tokio::test]
async fn test_pipeline_cellbase_pays_the_reported_reward() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    let fixture = pipeline_app(&chain, StoreSeed::default()).await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");

    let reward = &block_json(&json, 13)["cellbase"]["pays"]["reward"];
    assert_eq!(reward["primary"], "53272450532");
    assert_eq!(reward["secondary"], "10228311644");
    assert_eq!(reward["committed"], "1234568");
    assert_eq!(reward["proposal"], "89012");
    // 53_272_450_532 + 10_228_311_644 + 1_234_568 + 89_012.
    assert_eq!(reward["total"], "63502085756");
    assert_eq!(reward["paid"], true);
    let output_capacity: u64 = chain.blocks[13].transactions()[0]
        .outputs()
        .get(0)
        .expect("block 13's cellbase pays")
        .capacity()
        .unpack();
    assert_eq!(reward["total"], output_capacity.to_string());
}

/// C6: a cellbase output that is not the reported reward is a broken chain
/// view, never served.
#[tokio::test]
async fn test_pipeline_cellbase_output_not_the_reported_reward_fails() {
    let chain = FixtureChain::build(
        13,
        specs(vec![(
            13,
            BlockSpec {
                cellbase: CellbaseOutput::Paying(BLOCK_ECONOMIC_STATE_REWARD_TOTAL - 1),
                ..Default::default()
            },
        )]),
    );
    let fixture = pipeline_app(&chain, StoreSeed::default()).await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "got {json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("C6"), "{message}");
    assert!(message.contains("block 13"), "{message}");
    assert!(message.contains(&chain.hash_hex(13)), "{message}");
    assert!(message.contains(&chain.hash_hex(2)), "{message}");
    assert!(
        message.contains(&(BLOCK_ECONOMIC_STATE_REWARD_TOTAL - 1).to_string()),
        "{message}"
    );
}

/// A reward too small for its own cell is not paid: CKB creates no output and
/// the cellbase is empty (ckb `RewardVerifier`). Served, as `paid: false`.
#[tokio::test]
async fn test_pipeline_reward_too_small_for_its_cell_is_not_paid() {
    // 60 CKB in all: less than the 61 CKB a cell under the target's lock occupies.
    let tiny = MockMinerReward {
        primary: 5_900_000_000,
        secondary: 99_000_000,
        committed: 900_000,
        proposal: 100_000,
    };
    let chain = FixtureChain::build(
        13,
        specs(vec![(
            13,
            BlockSpec {
                cellbase: CellbaseOutput::Nothing,
                ..Default::default()
            },
        )]),
    );
    let fixture = pipeline_app_with(
        &chain,
        StoreSeed::default(),
        &chain.blocks,
        false,
        Some(pool_at_tip(&chain, vec![], vec![])),
    )
    .await;
    mount_block_economic_state_rpc(
        &fixture.server,
        &[(&chain.hash_hex(1), &chain.hash_hex(12))],
    )
    .await;
    mount_block_economic_state_rpc_with(
        &fixture.server,
        &[(&chain.hash_hex(2), &chain.hash_hex(13))],
        tiny,
        Duration::ZERO,
    )
    .await;

    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(
        block_json(&json, 13)["cellbase"]["pays"],
        serde_json::json!({
            "number": 2,
            "hash": chain.hash_hex(2),
            "reward": expected_reward(tiny, false),
        })
    );
    assert_eq!(
        block_json(&json, 12)["cellbase"]["pays"]["reward"],
        expected_reward(MOCK_MINER_REWARD, true)
    );
}

/// C6: an empty cellbase whose reward would cover its own cell is not a reward
/// CKB declined to pay.
#[tokio::test]
async fn test_pipeline_empty_cellbase_with_a_payable_reward_fails() {
    let chain = FixtureChain::build(
        13,
        specs(vec![(
            13,
            BlockSpec {
                cellbase: CellbaseOutput::Nothing,
                ..Default::default()
            },
        )]),
    );
    let fixture = pipeline_app(&chain, StoreSeed::default()).await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "got {json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("C6"), "{message}");
    assert!(message.contains(&chain.hash_hex(13)), "{message}");
    assert!(message.contains("no output"), "{message}");
}

/// C6: a block with no reward to pay (its target would be genesis or earlier)
/// has an empty cellbase; one that pays something anyway is not served.
#[tokio::test]
async fn test_pipeline_cellbase_paying_before_the_first_target_fails() {
    let chain = FixtureChain::build(
        13,
        specs(vec![(
            11,
            BlockSpec {
                cellbase: CellbaseOutput::Paying(BLOCK_ECONOMIC_STATE_REWARD_TOTAL),
                ..Default::default()
            },
        )]),
    );
    let fixture = pipeline_app(&chain, StoreSeed::default()).await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "got {json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("C6"), "{message}");
    assert!(message.contains("block 11"), "{message}");
    assert!(message.contains(&chain.hash_hex(11)), "{message}");
}

/// A reward whose parts sum past a CKB capacity names the paying block.
#[tokio::test]
async fn test_pipeline_reward_parts_past_a_capacity_fail() {
    let chain = FixtureChain::build(12, BTreeMap::new());
    let fixture = pipeline_app_with(
        &chain,
        StoreSeed::default(),
        &chain.blocks,
        false,
        Some(pool_at_tip(&chain, vec![], vec![])),
    )
    .await;
    mount_block_economic_state_rpc_with(
        &fixture.server,
        &[(&chain.hash_hex(1), &chain.hash_hex(12))],
        MockMinerReward {
            primary: u64::MAX,
            secondary: 1,
            committed: 0,
            proposal: 0,
        },
        Duration::ZERO,
    )
    .await;

    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "got {json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("block 12"), "{message}");
    assert!(message.contains(&chain.hash_hex(12)), "{message}");
    assert!(message.contains(&chain.hash_hex(1)), "{message}");
    assert!(message.contains("u64"), "{message}");
}

/// A verified payment is fetched once per paying block: polls of the same
/// chain ask the node nothing more, and a new block asks only for itself.
#[tokio::test]
async fn test_pipeline_cellbase_rewards_are_cached_per_paying_block() {
    let chain = FixtureChain::build(14, BTreeMap::new());
    let fixture = pipeline_app_with(
        &chain,
        StoreSeed {
            indexed_tip: Some(13),
            ..Default::default()
        },
        &chain.blocks,
        true,
        Some(PoolRpc {
            tip_number: 13,
            tip_hash: chain.hash_hex(13),
            pending: vec![],
            proposed: vec![],
        }),
    )
    .await;

    let (status, first) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {first}");
    assert_eq!(first["status"], "ok", "{first}");
    assert_eq!(
        economic_state_calls(&fixture.server).await,
        2,
        "blocks 12 and 13 pay blocks 1 and 2"
    );

    let (status, second) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {second}");
    assert_eq!(economic_state_calls(&fixture.server).await, 2);
    for x in [12u64, 13] {
        assert_eq!(
            block_json(&second, x)["cellbase"],
            block_json(&first, x)["cellbase"],
            "block {x}"
        );
    }

    // Block 14 arrives at both ends.
    index_block(&fixture.store, &chain, 14);
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({ "method": "tx_pool_info" }),
        ))
        .respond_with(pool_info_at(14, &chain.hash_hex(14)))
        .with_priority(1)
        .mount(&fixture.server)
        .await;
    let (status, third) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {third}");
    assert_eq!(third["tip"]["number"], 14, "{third}");
    assert_eq!(
        economic_state_calls(&fixture.server).await,
        3,
        "only block 14's payment (block 3) is new"
    );
    assert_eq!(
        block_json(&third, 14)["cellbase"]["pays"]["reward"],
        expected_reward(MOCK_MINER_REWARD, true)
    );
}

/// Lane Q, second fix round (READ-Q2 Q2-5): what each shown block's
/// proposals committed is kept for as long as the store's tip hash is the one
/// it was computed at, so a poll at one tip reads nothing of the resolver; a
/// new tip resolves again. The probe: after the first poll a hash-map row of
/// a second transaction under 15's proposed id appears at block 13 (no
/// indexer writes a row below its tip; it stands for "what the resolver
/// would read"). The second poll at tip 14 does not see it; at tip 15 it is
/// read.
#[tokio::test]
async fn pipeline_resolves_the_shown_proposals_once_a_tip() {
    let waiting_id = [0xC5; 10];
    let chain = FixtureChain::build(
        15,
        specs(vec![(
            12,
            BlockSpec {
                proposals: vec![ProposalShortId::new(waiting_id)],
                ..Default::default()
            },
        )]),
    );
    // READ-Q3 Q3-3 c: the node also holds a sibling of 15 (another block at one height), the
    // reorg the key's doc names
    let mut sibling_chain = FixtureChain::build(
        15,
        specs(vec![(
            12,
            BlockSpec {
                proposals: vec![ProposalShortId::new(waiting_id)],
                ..Default::default()
            },
        )]),
    );
    sibling_chain.blocks[15] = sibling_chain.blocks[15]
        .as_advanced_builder()
        .nonce(0x5151u128.pack())
        .build();
    assert_ne!(sibling_chain.hash(15), chain.hash(15));
    let mut node_blocks = chain.blocks.clone();
    node_blocks.push(sibling_chain.blocks[15].clone());
    let fixture = pipeline_app_with(
        &chain,
        StoreSeed {
            indexed_tip: Some(14),
            ..Default::default()
        },
        &node_blocks,
        true,
        Some(PoolRpc {
            tip_number: 14,
            tip_hash: chain.hash_hex(14),
            pending: vec![],
            proposed: vec![],
        }),
    )
    .await;
    let (status, first) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {first}");
    let chip = |json: &serde_json::Value| {
        proposal_json(block_json(json, 12), &ProposalShortId::new(waiting_id)).clone()
    };
    assert_eq!(chip(&first)["state"], "waiting", "{first}");

    let twin = pool_hash(waiting_id, 0x5C);
    let mut batch = StoreBatch::new(fixture.store.as_ref());
    batch.put_tx_hash_map(&twin, 14, 1);
    batch.commit().unwrap();

    let (status, second) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {second}");
    assert_eq!(chip(&second), chip(&first), "one tip, one resolution");

    index_block(&fixture.store, &chain, 15);
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({ "method": "tx_pool_info" }),
        ))
        .respond_with(pool_info_at(15, &chain.hash_hex(15)))
        .with_priority(1)
        .mount(&fixture.server)
        .await;
    let (status, third) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {third}");
    assert_eq!(third["tip"]["number"], 15, "{third}");
    assert_eq!(chip(&third)["state"], "committed", "{third}");
    assert_eq!(
        chip(&third)["commitments"][0]["txHash"],
        hex32(twin),
        "{third}"
    );
    assert_eq!(chip(&third)["commitments"][0]["block"], 14, "{third}");

    // READ-Q3 Q3-3 c: another block at the same height is another key. A second probe row,
    // then the store's 15 replaced by its sibling (a one-block reorg): the poll at the
    // sibling, height 15 again, resolves again and reads it.
    let twin2 = pool_hash(waiting_id, 0x5D);
    let mut batch = StoreBatch::new(fixture.store.as_ref());
    batch.put_tx_hash_map(&twin2, 14, 2);
    batch.commit().unwrap();
    let (status, same) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {same}");
    assert_eq!(chip(&same), chip(&third), "one tip hash, one resolution");
    index_block(&fixture.store, &sibling_chain, 15);
    fixture.server.reset().await;
    mount_reward_targets(&fixture.server, &sibling_chain).await;
    mount_tx_pool_rpc_at(
        &fixture.server,
        &PoolRpc {
            tip_number: 15,
            tip_hash: sibling_chain.hash_hex(15),
            pending: vec![],
            proposed: vec![],
        },
    )
    .await;
    let (status, reorged) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {reorged}");
    assert_eq!(
        reorged["tip"]["hash"],
        sibling_chain.hash_hex(15),
        "{reorged}"
    );
    let named: Vec<serde_json::Value> = chip(&reorged)["commitments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["txHash"].clone())
        .collect();
    assert_eq!(
        named,
        vec![
            serde_json::json!(hex32(twin)),
            serde_json::json!(hex32(twin2))
        ],
        "{reorged}"
    );
}

/// Lane Q third fix round (READ-Q3 Q3-2): `/blocks/{n}/proposal-fees` asks
/// the node for the block's reward with no read view pinned (catch-up is
/// exclusive with pinned scopes: a node that accepts the call and does not
/// answer held the whole API's view still). Block 2 proposes nothing; its
/// reward, finalized at 13, is asked with the answer held back.
#[tokio::test]
async fn proposal_fees_hold_no_read_view_while_the_node_is_asked() {
    let chain = FixtureChain::build(14, BTreeMap::new());
    let fixture = pipeline_app_with(&chain, StoreSeed::default(), &chain.blocks, false, None).await;
    mount_block_economic_state_rpc_with(
        &fixture.server,
        &[(&chain.hash_hex(2), &chain.hash_hex(13))],
        MockMinerReward {
            proposal: 0,
            ..MOCK_MINER_REWARD
        },
        Duration::from_millis(1_500),
    )
    .await;

    // No other test's request runs while this one counts pinned views.
    let exclusive = REQUESTS.write().await;
    let app = fixture.ungated_app.clone();
    let request = tokio::spawn(async move { get_json(&app, "/blocks/2/proposal-fees").await });
    let started = std::time::Instant::now();
    while economic_state_calls(&fixture.server).await == 0 {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the node was never asked"
        );
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert_eq!(
        ckbadger_store::read_view::pinned_read_scopes(),
        0,
        "the request keeps a read view pinned while the node answers"
    );
    assert!(!request.is_finished(), "the node has not answered yet");
    drop(exclusive);
    let (status, json) = request.await.unwrap();
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["fees"], "0", "{json}");
}

#[tokio::test]
async fn test_pipeline_committed_tx_without_proposal_fails() {
    let unproposed = fixture_tx(21, 0);
    let chain = FixtureChain::build(
        9,
        specs(vec![(
            7,
            BlockSpec {
                txs: vec![unproposed.clone()],
                ..Default::default()
            },
        )]),
    );
    let fixture = pipeline_app(&chain, StoreSeed::default()).await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "got {json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("C2"), "{message}");
    assert!(message.contains("block 7"), "{message}");
    assert!(message.contains(&tx_hash(&unproposed)), "{message}");
}

#[tokio::test]
async fn test_pipeline_caps_block_txs() {
    // 299 transactions plus the cellbase: 300 in the block.
    let txs: Vec<FixtureTx> = (0..299u32)
        .map(|i| fixture_tx(100 + i, (i % 7) as usize * 50))
        .collect();
    let chain = FixtureChain::build(
        4,
        specs(vec![
            (
                1,
                BlockSpec {
                    proposals: txs.iter().map(short_id).collect(),
                    ..Default::default()
                },
            ),
            (
                3,
                BlockSpec {
                    txs: txs.clone(),
                    ..Default::default()
                },
            ),
        ]),
    );
    let fixture = pipeline_app(&chain, StoreSeed::default()).await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");

    let b3 = block_json(&json, 3);
    assert_eq!(b3["txCount"], 300);
    // A card field is 8 × 5 cells and the cellbase takes the first: 39 txs fit.
    assert_eq!(b3["txs"].as_array().unwrap().len(), 39);
    assert_eq!(b3["omittedTxs"], 260);
    // The cap keeps the largest transactions, largest first.
    let served: Vec<i64> = b3["txs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["size"].as_i64().unwrap())
        .collect();
    let mut expected: Vec<i64> = txs.iter().map(|t| size_in_block(&t.tx)).collect();
    expected.sort_unstable_by(|a, b| b.cmp(a));
    expected.truncate(39);
    assert_eq!(served, expected);
    // Bytes still cover every transaction, kept or not.
    let expected_bytes: i64 = chain.blocks[3]
        .transactions()
        .iter()
        .map(size_in_block)
        .sum();
    assert_eq!(b3["bytes"], expected_bytes);
}

#[tokio::test]
async fn test_pipeline_requires_the_node_db() {
    let chain = FixtureChain::build(3, BTreeMap::new());
    let store = seed_store(&chain, &StoreSeed::default());
    // `test_app_state` opens no CKB node reader.
    let app = gated(create_router_without_warmup(test_config(store)));
    let (status, json) = get_json(&app, "/pipeline").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "got {json}");
    assert!(
        json["message"].as_str().unwrap().contains("ckb_db_path"),
        "{json}"
    );
}

#[tokio::test]
async fn test_pipeline_block_missing_from_node_fails() {
    let chain = FixtureChain::build(6, BTreeMap::new());
    // The node DB lacks block 4 although the store indexed it (C1).
    let node_blocks: Vec<BlockView> = chain
        .blocks
        .iter()
        .filter(|b| b.number() != 4)
        .cloned()
        .collect();
    // The pool agrees with the sync tip, so the snapshot gets as far as the chain.
    let pool = pool_at_tip(&chain, vec![], vec![]);
    let fixture =
        pipeline_app_with(&chain, StoreSeed::default(), &node_blocks, true, Some(pool)).await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "got {json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("C1"), "{message}");
    assert!(message.contains("block 4"), "{message}");
    assert!(message.contains(&chain.hash_hex(4)), "{message}");
}

#[tokio::test]
async fn test_pipeline_block_without_cellbase_fails() {
    let chain = FixtureChain::build(5, BTreeMap::new());
    let fixture = pipeline_app(
        &chain,
        StoreSeed {
            no_cellbase: Some(3),
            ..Default::default()
        },
    )
    .await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "got {json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("C3"), "{message}");
    assert!(message.contains("block 3"), "{message}");
}

#[tokio::test]
async fn test_pipeline_broken_parent_link_fails() {
    let chain = FixtureChain::build(5, BTreeMap::new()).with_broken_parent(4);
    let fixture = pipeline_app(&chain, StoreSeed::default()).await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "got {json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("C5"), "{message}");
    assert!(message.contains("block 4"), "{message}");
}

// ---------------------------------------------------------------------------
// Pool section, NEXT prediction, tip consistency
// ---------------------------------------------------------------------------

/// A pool transaction hash whose proposal short id is `short_id`.
fn pool_hash(short_id: [u8; 10], tail: u8) -> [u8; 32] {
    let mut hash = [tail; 32];
    hash[..10].copy_from_slice(&short_id);
    hash
}

fn pool_entry(hash: [u8; 32], size: u64, fee: u64, cycles: u64, arrived_at_ms: u64) -> PoolRpcTx {
    PoolRpcTx {
        hash: hex32(hash),
        size,
        fee,
        cycles,
        timestamp_ms: arrived_at_ms,
    }
}

fn pool_at_tip(chain: &FixtureChain, pending: Vec<PoolRpcTx>, proposed: Vec<PoolRpcTx>) -> PoolRpc {
    PoolRpc {
        tip_number: chain.tip(),
        tip_hash: chain.hash_hex(chain.tip()),
        pending,
        proposed,
    }
}

fn pool_tx_json(list: &serde_json::Value, hash: [u8; 32]) -> &serde_json::Value {
    let hash = hex32(hash);
    list.as_array()
        .expect("pool list")
        .iter()
        .find(|t| t["hash"] == hash.as_str())
        .unwrap_or_else(|| panic!("pool tx {hash} in {list}"))
}

#[tokio::test]
async fn test_pipeline_pool_tip_mismatch() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    let stray = pool_entry(pool_hash([0xA9; 10], 1), 500, 1_000, 10, 1);
    // Behind by one block; and the same height on another fork.
    for (number, hash) in [(12u64, chain.hash_hex(12)), (13, hex32([0x99; 32]))] {
        let fixture = pipeline_app_with(
            &chain,
            StoreSeed::default(),
            &chain.blocks,
            true,
            Some(PoolRpc {
                tip_number: number,
                tip_hash: hash.clone(),
                pending: vec![stray.clone()],
                proposed: vec![],
            }),
        )
        .await;
        let (status, json) = get_json(&fixture.app, "/pipeline").await;
        assert_eq!(status, StatusCode::OK, "got {json}");
        assert_eq!(
            json["status"], "poolTipMismatch",
            "pool tip {number} {hash}"
        );
        assert_eq!(
            json["poolTip"],
            serde_json::json!({ "number": number, "hash": hash })
        );
        assert_eq!(json["tip"]["number"], 13);
        assert_eq!(json["pool"], serde_json::Value::Null);
        assert_eq!(json["next"], serde_json::Value::Null);
        assert_eq!(
            json["blocks"].as_array().unwrap().len(),
            13,
            "the chain is still served"
        );
    }
}

#[tokio::test]
async fn test_pipeline_pool_stage_from_chain_zones() {
    let gap_id = [0xA1; 10];
    let set_id = [0xA2; 10];
    let uncle_id = [0xA3; 10];
    let fresh_id = [0xA4; 10];
    let chain = FixtureChain::build(
        20,
        specs(vec![
            (
                17,
                BlockSpec {
                    proposals: vec![ProposalShortId::new(set_id)],
                    ..Default::default()
                },
            ),
            (
                18,
                BlockSpec {
                    uncles: vec![vec![ProposalShortId::new(uncle_id)]],
                    ..Default::default()
                },
            ),
            (
                20,
                BlockSpec {
                    proposals: vec![ProposalShortId::new(gap_id)],
                    ..Default::default()
                },
            ),
        ]),
    );
    let gap = pool_entry(pool_hash(gap_id, 1), 400, 4_000, 100, 10);
    let set = pool_entry(pool_hash(set_id, 2), 500, 2_000, 200, 20);
    let uncle = pool_entry(pool_hash(uncle_id, 3), 600, 1_200, 300, 30);
    let fresh = pool_entry(pool_hash(fresh_id, 4), 700, 7_000, 400, 40);
    // The node lists the tip-proposed tx as pending (its "gap"); the chain's
    // zones say it is proposed, just too recent for the next block.
    let pool = pool_at_tip(
        &chain,
        vec![gap.clone(), fresh.clone()],
        vec![set.clone(), uncle.clone()],
    );
    let fixture = pipeline_app_with(
        &chain,
        StoreSeed::default(),
        &chain.blocks,
        true,
        Some(pool),
    )
    .await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["status"], "ok");
    assert_eq!(json["poolTip"], json["tip"]);

    let pool = &json["pool"];
    assert_eq!(pool["pendingTotal"], 1);
    assert_eq!(pool["proposedTotal"], 3);
    let pending = pool_tx_json(&pool["pending"], pool_hash(fresh_id, 4));
    assert_eq!(pending["proposedIn"], serde_json::Value::Null);
    assert_eq!(pending["size"], 700);
    assert_eq!(pending["fee"], "7000");
    assert_eq!(pending["feeRate"], (7_000u64 * 1000 / 700).to_string());
    assert_eq!(pending["cycles"], 400);
    assert_eq!(pending["arrivedAt"], 40);

    // Newest proposal first.
    let order: Vec<&str> = pool["proposed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["hash"].as_str().unwrap())
        .collect();
    assert_eq!(
        order,
        vec![gap.hash.as_str(), uncle.hash.as_str(), set.hash.as_str()]
    );
    assert_eq!(
        pool_tx_json(&pool["proposed"], pool_hash(gap_id, 1))["proposedIn"],
        serde_json::json!({ "block": 20, "uncleIndex": null })
    );
    assert_eq!(
        pool_tx_json(&pool["proposed"], pool_hash(set_id, 2))["proposedIn"],
        serde_json::json!({ "block": 17, "uncleIndex": null })
    );
    assert_eq!(
        pool_tx_json(&pool["proposed"], pool_hash(uncle_id, 3))["proposedIn"],
        serde_json::json!({ "block": 18, "uncleIndex": 0 })
    );

    // The proposal each staged pool tx points at names it.
    let early = proposal_json(block_json(&json, 20), &ProposalShortId::new(gap_id));
    assert_eq!(early["state"], "early");
    assert_eq!(early["txHash"], gap.hash);
    let waiting = proposal_json(block_json(&json, 17), &ProposalShortId::new(set_id));
    assert_eq!(waiting["state"], "waiting");
    assert_eq!(waiting["txHash"], set.hash);
    let carried = proposal_json(block_json(&json, 18), &ProposalShortId::new(uncle_id));
    assert_eq!(carried["uncleIndex"], 0);
    assert_eq!(carried["txHash"], uncle.hash);

    // NEXT may commit only what the window allows: not the gap tx.
    let next: Vec<&str> = json["next"]["txs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["hash"].as_str().unwrap())
        .collect();
    assert_eq!(next.len(), 2, "{json}");
    assert!(next.contains(&set.hash.as_str()) && next.contains(&uncle.hash.as_str()));
    assert_eq!(json["next"]["proposals"], 1, "one unproposed tx to propose");
}

/// Lane Q, second fix round (READ-Q2 Q2-2): T1, short id S, was committed
/// in 10 on 8's proposal; T2, another transaction under S, enters the pool
/// and a later block proposes S again, which stages T2 (RFC 0020: all that
/// share an id are proposed). The ordinary road into a twin. The chip named
/// the first committed transaction as "its" one and P3 demanded the pool's:
/// a 500 on the home page's poll for as long as T2 stayed proposed. The pool
/// transaction a chip names is a fact of its own beside its commitments, and
/// whether the next block may commit a staged transaction is the
/// transaction's own (`committable`), not read from a chip a twin made
/// "committed": staged on 19 it may, staged on the tip (the node's gap,
/// listed pending) it may not.
#[tokio::test]
async fn pipeline_stages_a_pool_transaction_whose_twin_the_chain_committed() {
    let t1 = fixture_tx(21, 10);
    let s: [u8; 10] = short_id(&t1).as_slice().try_into().unwrap();
    let t2 = pool_entry(pool_hash(s, 0x2B), 500, 2_000, 10, 1);
    for (staging, committable) in [(19u64, true), (20, false)] {
        let chain = FixtureChain::build(
            20,
            specs(vec![
                (
                    8,
                    BlockSpec {
                        proposals: vec![short_id(&t1)],
                        ..Default::default()
                    },
                ),
                (
                    10,
                    BlockSpec {
                        txs: vec![t1.clone()],
                        ..Default::default()
                    },
                ),
                (
                    staging,
                    BlockSpec {
                        proposals: vec![short_id(&t1)],
                        ..Default::default()
                    },
                ),
            ]),
        );
        // the node lists a committable entry as proposed, its gap as pending
        let pool = if committable {
            pool_at_tip(&chain, vec![], vec![t2.clone()])
        } else {
            pool_at_tip(&chain, vec![t2.clone()], vec![])
        };
        let fixture = pipeline_app_with(
            &chain,
            StoreSeed::default(),
            &chain.blocks,
            true,
            Some(pool),
        )
        .await;
        let (status, json) = get_json(&fixture.app, "/pipeline").await;
        assert_eq!(status, StatusCode::OK, "staged on {staging}: {json}");
        let chip = proposal_json(block_json(&json, staging), &short_id(&t1));
        assert_eq!(
            chip,
            &serde_json::json!({
                "shortId": short_id_hex(&short_id(&t1)),
                "uncleIndex": null,
                "state": "committed",
                // the chip links to the committed one; the pool's is named beside it
                "txHash": tx_hash(&t1),
                "poolTxHash": t2.hash,
                "commitments": [{
                    "txHash": tx_hash(&t1),
                    "block": 10,
                    "committedOn": { "block": 8, "uncleNumber": null },
                }],
            }),
            "staged on {staging}"
        );
        let staged = pool_tx_json(&json["pool"]["proposed"], pool_hash(s, 0x2B));
        assert_eq!(
            staged["proposedIn"],
            serde_json::json!({ "block": staging, "uncleIndex": null })
        );
        assert_eq!(staged["committable"], committable, "staged on {staging}");
        // 8's own chip: T1 committed inside its window, and T2 named as the pool's
        let own = proposal_json(block_json(&json, 8), &short_id(&t1));
        assert_eq!(own["commitments"][0]["block"], 10, "{own}");
        assert_eq!(own["poolTxHash"], t2.hash, "{own}");
    }
}

#[tokio::test]
async fn test_pipeline_pool_invariant_p1() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    let unproposed = pool_entry(pool_hash([0xB7; 10], 7), 500, 1_000, 10, 1);
    let pool = pool_at_tip(&chain, vec![], vec![unproposed.clone()]);
    let fixture = pipeline_app_with(
        &chain,
        StoreSeed::default(),
        &chain.blocks,
        true,
        Some(pool),
    )
    .await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "got {json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("P1"), "{message}");
    assert!(message.contains(&unproposed.hash), "{message}");
    assert!(message.contains("tip 13"), "{message}");
}

/// A node without `[block_assembler]` never moves pool entries out of pending
/// (ckb v0.209 `tx-pool/src/process.rs` `_update_tx_pool_for_reorg`, `mine_mode`), so
/// its pending label says nothing about proposals. The stage comes from the chain.
/// Live mainnet regression: a 500 "P2: the node lists .. as pending" on a non-mining node.
#[tokio::test]
async fn test_pipeline_pool_stage_ignores_non_mining_pending_label() {
    let id = [0xB8; 10];
    let chain = FixtureChain::build(
        13,
        specs(vec![(
            10,
            BlockSpec {
                proposals: vec![ProposalShortId::new(id)],
                ..Default::default()
            },
        )]),
    );
    // Proposed at tip - 3, committable — and the non-mining node still calls it pending.
    let tx = pool_entry(pool_hash(id, 8), 500, 1_000, 10, 1);
    let pool = pool_at_tip(&chain, vec![tx.clone()], vec![]);
    let fixture = pipeline_app_with(
        &chain,
        StoreSeed::default(),
        &chain.blocks,
        true,
        Some(pool),
    )
    .await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(
        json["pool"]["pending"].as_array().unwrap().len(),
        0,
        "{json}"
    );
    let proposed = json["pool"]["proposed"].as_array().unwrap();
    assert_eq!(proposed.len(), 1, "{json}");
    assert_eq!(proposed[0]["hash"], tx.hash);
    assert_eq!(proposed[0]["proposedIn"]["block"], 10);
    let next: Vec<&str> = json["next"]["txs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["hash"].as_str().unwrap())
        .collect();
    assert_eq!(next, vec![tx.hash.as_str()], "the next block may commit it");
}

#[tokio::test]
async fn test_pipeline_next_prediction() {
    let ids: Vec<[u8; 10]> = (0..5u8).map(|i| [0xD0 + i; 10]).collect();
    let gap_id = [0xDA; 10];
    let chain = FixtureChain::build(
        20,
        specs(vec![
            (
                18,
                BlockSpec {
                    proposals: ids.iter().map(|id| ProposalShortId::new(*id)).collect(),
                    ..Default::default()
                },
            ),
            (
                20,
                BlockSpec {
                    proposals: vec![ProposalShortId::new(gap_id)],
                    ..Default::default()
                },
            ),
        ]),
    );
    // feeRate = fee * 1000 / size.
    let best = pool_entry(pool_hash(ids[0], 1), 300_000, 300_000_000, 1_000, 50); // 1_000_000
    let too_big = pool_entry(pool_hash(ids[1], 2), 300_000, 240_000_000, 1_000, 10); // 800_000, no room left
    let early_arrival = pool_entry(pool_hash(ids[2], 3), 2_000, 1_000_000, 2_000, 5); // 500_000
    let late_arrival = pool_entry(pool_hash(ids[3], 4), 1_000, 500_000, 3_000, 60); // 500_000
    let cycle_heavy = pool_entry(pool_hash(ids[4], 5), 500, 100_000, 3_500_000_000, 1); // 200_000, cycles overflow
    let gap = pool_entry(pool_hash(gap_id, 6), 100, 1_000_000, 10, 1); // best rate, but too early
    let fresh = pool_entry(pool_hash([0xDF; 10], 7), 100, 1_000_000, 10, 1);
    let pool = pool_at_tip(
        &chain,
        vec![gap.clone(), fresh.clone()],
        vec![
            best.clone(),
            too_big.clone(),
            early_arrival.clone(),
            late_arrival.clone(),
            cycle_heavy.clone(),
        ],
    );
    let fixture = pipeline_app_with(
        &chain,
        StoreSeed::default(),
        &chain.blocks,
        true,
        Some(pool),
    )
    .await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");

    let next = &json["next"];
    assert_eq!(
        next["txs"],
        serde_json::json!([
            { "hash": best.hash, "size": 300_000 },
            { "hash": early_arrival.hash, "size": 2_000 },
            { "hash": late_arrival.hash, "size": 1_000 },
        ]),
        "greedy by fee rate within maxBlockBytes / maxBlockCycles, served largest first"
    );
    assert_eq!(next["omittedTxs"], 0);
    assert_eq!(next["bytes"], 303_000);
    assert_eq!(next["cycles"], 6_000);
    // min(unproposed pool txs, maxBlockProposals): the gap tx is already proposed.
    assert_eq!(next["proposals"], 1);
}

#[tokio::test]
async fn test_pipeline_pool_caps_and_totals() {
    let proposed_ids: Vec<[u8; 10]> = (0..210u16)
        .map(|i| {
            let mut id = [0xC0; 10];
            id[1..3].copy_from_slice(&i.to_be_bytes());
            id
        })
        .collect();
    let chain = FixtureChain::build(
        20,
        specs(vec![(
            19,
            BlockSpec {
                proposals: proposed_ids
                    .iter()
                    .map(|id| ProposalShortId::new(*id))
                    .collect(),
                ..Default::default()
            },
        )]),
    );
    let pending: Vec<PoolRpcTx> = (0..150u16)
        .map(|i| {
            let mut id = [0xE0; 10];
            id[1..3].copy_from_slice(&i.to_be_bytes());
            pool_entry(pool_hash(id, 1), 300, 1_000, 10, u64::from(i))
        })
        .collect();
    let proposed: Vec<PoolRpcTx> = proposed_ids
        .iter()
        .enumerate()
        .map(|(i, id)| pool_entry(pool_hash(*id, 2), 300, 1_000, 10, i as u64))
        .collect();
    let pool = pool_at_tip(&chain, pending, proposed);
    let fixture = pipeline_app_with(
        &chain,
        StoreSeed::default(),
        &chain.blocks,
        true,
        Some(pool),
    )
    .await;
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");

    let pool = &json["pool"];
    // Each pool card's body is 8 × 7 cells: 56 txs fit.
    assert_eq!(pool["pending"].as_array().unwrap().len(), 56);
    assert_eq!(pool["pendingTotal"], 150);
    assert_eq!(pool["proposed"].as_array().unwrap().len(), 56);
    assert_eq!(pool["proposedTotal"], 210);
    // The oldest pending arrivals are the ones kept.
    assert_eq!(pool["pending"][0]["arrivedAt"], 0);
    assert_eq!(pool["pending"][55]["arrivedAt"], 55);
    // The pool grids truncate only what they draw: NEXT predicts from every committable tx and
    // lists as many as its card can draw (the block cap), counting the rest.
    assert_eq!(json["next"]["txs"].as_array().unwrap().len(), 39);
    assert_eq!(json["next"]["omittedTxs"], 171);
}

/// The node's tx-pool sizes an entry as `tx.data().serialized_size_in_block()`
/// (molecule + 4) — the convention the store's committed sizes are served in.
/// Served side by side, the same transaction must report one size whether it
/// sits in the pool or in a block. The node-side convention is asserted here
/// from fixture bytes; it is to be confirmed against a live node (plan Task 12).
#[tokio::test]
async fn test_pool_size_matches_committed_size_convention() {
    let tx = fixture_tx(77, 123);
    let node_pool_size = tx.tx.data().serialized_size_in_block() as u64;

    // Committed in block 5 (proposed in 3).
    let committed_chain = FixtureChain::build(
        6,
        specs(vec![
            (
                3,
                BlockSpec {
                    proposals: vec![short_id(&tx)],
                    ..Default::default()
                },
            ),
            (
                5,
                BlockSpec {
                    txs: vec![tx.clone()],
                    ..Default::default()
                },
            ),
        ]),
    );
    let committed = pipeline_app(&committed_chain, StoreSeed::default()).await;
    let (status, json) = get_json(&committed.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    let committed_size = tx_json(block_json(&json, 5), &tx_hash(&tx))["size"].clone();

    // In the pool, proposed in block 5 of another chain at tip 6.
    let pool_chain = FixtureChain::build(
        6,
        specs(vec![(
            5,
            BlockSpec {
                proposals: vec![short_id(&tx)],
                ..Default::default()
            },
        )]),
    );
    let hash: [u8; 32] = tx.tx.hash().unpack();
    let pool = pool_at_tip(
        &pool_chain,
        vec![],
        vec![pool_entry(hash, node_pool_size, 1_000, 10, 1)],
    );
    let pooled = pipeline_app_with(
        &pool_chain,
        StoreSeed::default(),
        &pool_chain.blocks,
        true,
        Some(pool),
    )
    .await;
    let (status, json) = get_json(&pooled.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    let pooled_size = pool_tx_json(&json["pool"]["proposed"], hash)["size"].clone();

    assert_eq!(pooled_size, committed_size);
    assert_eq!(committed_size, size_in_block(&tx.tx));
}

/// The node's tip moved between the two `tx_pool_info` reads that bracket the
/// verbose pool: the pool may belong to either tip, so it is not served
/// against the chain the snapshot shows.
#[tokio::test]
async fn test_pipeline_pool_read_straddling_a_block_is_a_mismatch() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    let fixture = pipeline_app_with(&chain, StoreSeed::default(), &chain.blocks, true, None).await;
    let next_tip = hex32([0x14; 32]);
    let info = |number: u64, hash: &str| {
        ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": {
                "tip_hash": hash,
                "tip_number": format!("0x{number:x}"),
                "last_txs_updated_at": "0x1",
                "pending": "0x0",
                "proposed": "0x0",
                "orphan": "0x0"
            }
        }))
    };
    // First read: ckbadger's tip. Every later read: the next block.
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({ "method": "tx_pool_info" }),
        ))
        .respond_with(info(13, &chain.hash_hex(13)))
        .up_to_n_times(1)
        .mount(&fixture.server)
        .await;
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({ "method": "tx_pool_info" }),
        ))
        .respond_with(info(14, &next_tip))
        .mount(&fixture.server)
        .await;
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({ "method": "get_raw_tx_pool" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": { "pending": {}, "proposed": {} }
        })))
        .mount(&fixture.server)
        .await;

    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["status"], "poolTipMismatch");
    assert_eq!(
        json["poolTip"],
        serde_json::json!({ "number": 14, "hash": next_tip })
    );
    assert_eq!(json["pool"], serde_json::Value::Null);
    assert_eq!(json["next"], serde_json::Value::Null);
}

// ---------------------------------------------------------------------------
// Waiting for the two tips to agree
// ---------------------------------------------------------------------------

/// `tx_pool_info` naming `(number, hash)` as the node's tip.
fn pool_info_at(number: u64, hash: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "tip_hash": hash,
            "tip_number": format!("0x{number:x}"),
            "last_txs_updated_at": "0x1",
            "pending": "0x0",
            "proposed": "0x0",
            "orphan": "0x0"
        }
    }))
}

async fn tx_pool_info_calls(server: &MockServer) -> usize {
    server
        .received_requests()
        .await
        .expect("wiremock records requests")
        .iter()
        .filter(|request| {
            let body: serde_json::Value =
                serde_json::from_slice(&request.body).expect("node RPC request bodies are JSON");
            body["method"] == "tx_pool_info"
        })
        .count()
}

/// How long [`first_pool_tip_read`] gives a request to make its first node
/// call before calling it hung. Not a latency bound: a gated request first
/// queues for its [`REQUESTS`] permit, and the one exclusive holder waits for
/// every request in flight to finish — the request-log tests' run for seconds
/// on purpose, longer on a loaded host — then holds the gate itself.
const FIRST_POOL_READ_BOUND: Duration = Duration::from_secs(30);

/// Wait (bounded) until the handler has read the node's pool tip at least once.
async fn first_pool_tip_read(server: &MockServer) {
    let started = std::time::Instant::now();
    while tx_pool_info_calls(server).await == 0 {
        assert!(
            started.elapsed() < FIRST_POOL_READ_BOUND,
            "the request never read the node's pool tip"
        );
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

/// The node has block 14 a moment before ckbadger's indexer writes it (live
/// mainnet: 1–2 s, on 20–40% of blocks). The request waits for the store and
/// serves one coherent snapshot instead of blanking its pool and NEXT.
#[tokio::test]
async fn test_pipeline_waits_for_the_store_to_reach_the_pool_tip() {
    let chain = FixtureChain::build(14, BTreeMap::new());
    let pending = pool_entry(pool_hash([0xC1; 10], 1), 500, 1_000, 10, 1);
    let fixture = pipeline_app_with(
        &chain,
        StoreSeed {
            indexed_tip: Some(13),
            ..Default::default()
        },
        &chain.blocks,
        true,
        Some(pool_at_tip(&chain, vec![pending.clone()], vec![])),
    )
    .await;

    let app = fixture.app.clone();
    let request = tokio::spawn(async move { get_json(&app, "/pipeline").await });
    // The handler has seen the node at 14 and the store at 13; a moment later
    // the indexer writes block 14.
    first_pool_tip_read(&fixture.server).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    index_block(&fixture.store, &chain, 14);

    let (status, json) = request.await.unwrap();
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["status"], "ok", "{json}");
    assert_eq!(
        json["tip"],
        serde_json::json!({ "number": 14, "hash": chain.hash_hex(14) })
    );
    assert_eq!(json["poolTip"], json["tip"]);
    assert_eq!(
        json["blocks"][0]["number"], 14,
        "the chain section is at the tip it waited for"
    );
    assert_eq!(json["pool"]["pendingTotal"], 1, "{json}");
    assert_eq!(json["pool"]["pending"][0]["hash"], pending.hash);
    assert!(json["next"].is_object(), "{json}");
}

/// ckb updates its tx pool asynchronously after attaching a block, so the pool
/// can still name the previous tip after ckbadger has indexed the new one.
#[tokio::test]
async fn test_pipeline_waits_for_the_pool_to_reach_the_sync_tip() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    let fixture = pipeline_app_with(&chain, StoreSeed::default(), &chain.blocks, true, None).await;
    // The node's first two pool reads still name block 12; every later one, 13.
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({ "method": "tx_pool_info" }),
        ))
        .respond_with(pool_info_at(12, &chain.hash_hex(12)))
        .up_to_n_times(2)
        .mount(&fixture.server)
        .await;
    let pending = pool_entry(pool_hash([0xC2; 10], 2), 500, 1_000, 10, 1);
    mount_tx_pool_rpc_at(
        &fixture.server,
        &pool_at_tip(&chain, vec![pending.clone()], vec![]),
    )
    .await;

    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["status"], "ok", "{json}");
    assert_eq!(json["tip"]["number"], 13);
    assert_eq!(json["poolTip"], json["tip"]);
    assert_eq!(json["pool"]["pendingTotal"], 1, "{json}");
    assert_eq!(json["pool"]["pending"][0]["hash"], pending.hash);
    assert_eq!(
        tx_pool_info_calls(&fixture.server).await,
        4,
        "two reads at block 12, then the bracketed read at 13"
    );
}

/// Past the bound the indexer really is behind: the chain is served alone.
///
/// Real time, not paused: while a request waits on wiremock's real socket, a
/// paused clock auto-advances to the next pending timer (the API's 1 s
/// catch-up loop, then reqwest's own 15 s request timeout), so node calls
/// would time out spuriously. The bound's exact virtual-time behaviour is
/// pinned against the scripted pool source by the unit test
/// `routes::pipeline::tests::tip_wait_gives_up_at_its_deadline`.
#[tokio::test]
async fn test_pipeline_still_behind_at_the_deadline_is_a_mismatch() {
    let chain = FixtureChain::build(6, BTreeMap::new());
    let fixture = pipeline_app_with(
        &chain,
        StoreSeed {
            indexed_tip: Some(5),
            ..Default::default()
        },
        &chain.blocks,
        true,
        Some(pool_at_tip(&chain, vec![], vec![])),
    )
    .await;

    let started = std::time::Instant::now();
    let (status, json) = get_json(&fixture.app, "/pipeline").await;
    let waited = started.elapsed();

    assert_eq!(status, StatusCode::OK, "got {json}");
    assert!(
        waited >= PIPELINE_TIP_WAIT,
        "answered after {waited:?}, before the {PIPELINE_TIP_WAIT:?} bound"
    );
    assert_eq!(json["status"], "poolTipMismatch", "{json}");
    assert_eq!(
        json["poolTip"],
        serde_json::json!({ "number": 6, "hash": chain.hash_hex(6) })
    );
    assert_eq!(json["tip"]["number"], 5);
    assert_eq!(json["pool"], serde_json::Value::Null);
    assert_eq!(json["next"], serde_json::Value::Null);
    assert_eq!(json["blocks"].as_array().unwrap().len(), 5);
    assert!(
        tx_pool_info_calls(&fixture.server).await > 1,
        "it re-read the node while waiting"
    );
}

/// A waiting request must not hold a read view: a pinned view blocks the very
/// catch-up that would let the store reach the node's tip.
#[tokio::test]
async fn test_pipeline_holds_no_read_view_while_it_waits() {
    let chain = FixtureChain::build(14, BTreeMap::new());
    let fixture = pipeline_app_with(
        &chain,
        StoreSeed {
            indexed_tip: Some(13),
            ..Default::default()
        },
        &chain.blocks,
        true,
        Some(pool_at_tip(&chain, vec![], vec![])),
    )
    .await;

    // No other test's request runs while this one counts pinned views.
    let exclusive = REQUESTS.write().await;
    let app = fixture.ungated_app.clone();
    let request = tokio::spawn(async move { get_json(&app, "/pipeline").await });

    // After its first read (store 13, node 14) the handler waits. Well inside
    // the bound, the process must show no pinned view.
    first_pool_tip_read(&fixture.server).await;
    let started = std::time::Instant::now();
    while ckbadger_store::read_view::pinned_read_scopes() != 0 {
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "the waiting request keeps a read view pinned ({} pinned)",
            ckbadger_store::read_view::pinned_read_scopes()
        );
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert!(
        !request.is_finished(),
        "the request is still waiting for the indexer"
    );
    drop(exclusive);

    index_block(&fixture.store, &chain, 14);
    let (status, json) = request.await.unwrap();
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["status"], "ok", "{json}");
    assert_eq!(json["tip"]["number"], 14);
}

// ---------------------------------------------------------------------------
// Request log: the tip wait is not slowness
// ---------------------------------------------------------------------------

/// The slow-request threshold the request-log tests run under.
///
/// What a request does outside its sleeps is the test host's to decide (a
/// fixture snapshot costs milliseconds, ~0.7 s at load average 200), so no
/// assertion depends on it. It only has to stay under this threshold where a
/// test claims "not slow".
const SLOW_MS: u64 = 1_500;

/// How long the request-log tests keep the store one block behind the node
/// after the handler's first pool read. The handler cannot answer `ok` before
/// the store reaches the node, so the request lasts at least this long in wall
/// time: the threshold, whatever the host's load. Well inside
/// [`PIPELINE_TIP_WAIT`], so the wait ends at the tip, not at its deadline.
const STAGED_WAIT: Duration = Duration::from_millis(SLOW_MS);

/// The `http_request` span field naming this endpoint in a log line.
const PIPELINE_LOG_PATH: &str = "path=\"/api/v1/pipeline\"";

/// A request that waits on purpose for the store to reach the node's pool tip
/// is not slow: the wait is what it is for. Live mainnet logged ~2,400 "slow
/// request" warnings for `/pipeline` in 15 h, each a 1–3 s tip wait.
#[tokio::test]
async fn test_pipeline_tip_wait_is_not_a_slow_request() {
    let chain = FixtureChain::build(14, BTreeMap::new());
    let fixture = pipeline_app_configured(
        &chain,
        StoreSeed {
            indexed_tip: Some(13),
            ..Default::default()
        },
        &chain.blocks,
        true,
        Some(pool_at_tip(&chain, vec![], vec![])),
        |config| config.slow_request_threshold_ms = SLOW_MS,
    )
    .await;
    let logs = LogCapture::start();

    assert!(STAGED_WAIT < PIPELINE_TIP_WAIT);
    let app = fixture.app.clone();
    let request = tokio::spawn(async move { get_json(&app, "/pipeline").await });
    // The handler waits for the store (13) to reach the node (14); the indexer
    // writes block 14 a whole threshold after the handler's first read.
    first_pool_tip_read(&fixture.server).await;
    tokio::time::sleep(STAGED_WAIT).await;
    index_block(&fixture.store, &chain, 14);
    let (status, json) = request.await.unwrap();
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["status"], "ok", "{json}");

    assert!(
        logs.lines_with(&[PIPELINE_LOG_PATH, "slow request"])
            .is_empty(),
        "the tip wait was logged as a slow request: {:#?}",
        logs.lines_with(&[PIPELINE_LOG_PATH])
    );
    let completed = logs.lines_with(&[PIPELINE_LOG_PATH, "completed"]);
    assert_eq!(completed.len(), 1, "{completed:#?}");
    let latency_ms = LogCapture::field(&completed[0], "latency_ms");
    let waited_ms = LogCapture::field(&completed[0], "waited_ms");
    // In wall time the request reached the threshold (it began before the
    // first read and ended after block 14 was indexed) ...
    assert!(
        latency_ms >= SLOW_MS,
        "the request outlasted the threshold: {}",
        completed[0]
    );
    // ... and part of it was the deliberate wait: the first attempt saw the
    // store at 13, so the handler slept at least once.
    assert!(
        waited_ms > 0 && waited_ms <= latency_ms,
        "the log reports the wait within the latency: {}",
        completed[0]
    );
}

/// Waiting does not hide slowness: a request whose own work (here the node's
/// `get_block_economic_state`, after the wait) passes the threshold is still
/// a slow request, though it also waited on purpose.
#[tokio::test]
async fn test_pipeline_slow_work_is_a_slow_request_although_it_also_waited() {
    let chain = FixtureChain::build(14, BTreeMap::new());
    let fixture = pipeline_app_configured(
        &chain,
        StoreSeed {
            indexed_tip: Some(13),
            ..Default::default()
        },
        &chain.blocks,
        false,
        Some(pool_at_tip(&chain, vec![], vec![])),
        |config| config.slow_request_threshold_ms = SLOW_MS,
    )
    .await;
    // Three reward targets (blocks 12, 13, 14 pay 1, 2, 3), each answered
    // slowly, one after another once the wait is over: together half the
    // threshold past it, however fast the rest of the request is.
    let per_call = Duration::from_millis(SLOW_MS / 2);
    for x in 12..=chain.tip() {
        mount_block_economic_state_rpc_delayed(
            &fixture.server,
            &[(&chain.hash_hex(x - 11), &chain.hash_hex(x))],
            per_call,
        )
        .await;
    }
    let logs = LogCapture::start();

    let app = fixture.app.clone();
    let request = tokio::spawn(async move { get_json(&app, "/pipeline").await });
    first_pool_tip_read(&fixture.server).await;
    tokio::time::sleep(STAGED_WAIT).await;
    index_block(&fixture.store, &chain, 14);
    let (status, json) = request.await.unwrap();
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["status"], "ok", "{json}");

    let slow = logs.lines_with(&[PIPELINE_LOG_PATH, "slow request"]);
    assert_eq!(
        slow.len(),
        1,
        "slow work after the wait must be reported: {:#?}",
        logs.lines_with(&[PIPELINE_LOG_PATH])
    );
    let latency_ms = LogCapture::field(&slow[0], "latency_ms");
    let waited_ms = LogCapture::field(&slow[0], "waited_ms");
    let slow_calls_ms = 3 * per_call.as_millis() as u64;
    assert!(
        latency_ms >= SLOW_MS + slow_calls_ms,
        "the staged wait, then the three slow calls: {}",
        slow[0]
    );
    // It did wait (its first attempt saw the store at 13), and what it did
    // besides waiting includes the three slow calls.
    assert!(waited_ms > 0, "the log reports the wait: {}", slow[0]);
    assert!(
        latency_ms
            .checked_sub(waited_ms)
            .is_some_and(|work_ms| work_ms >= slow_calls_ms),
        "the slow calls are work, not wait: {}",
        slow[0]
    );
}

// ---------------------------------------------------------------------------
// A router's node connections and the runtime that drives them
// ---------------------------------------------------------------------------

/// The node's answer to the one request its mock matches, sent only once the
/// test releases it: until then the node has the request and the caller waits
/// for the response.
struct HeldAnswer {
    answer: ResponseTemplate,
    arrived: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}

impl wiremock::Respond for HeldAnswer {
    fn respond(&self, _request: &wiremock::Request) -> ResponseTemplate {
        if let Some(arrived) = self.arrived.lock().unwrap().take() {
            let _ = arrived.send(());
        }
        // Blocks the mock node's own thread; it serves this test only.
        let _ = self.release.lock().unwrap().recv();
        self.answer.clone()
    }
}

/// Two routers, each on its own runtime, asking one node: what two tests of
/// this binary are when the second is handed the first one's mock node
/// (wiremock gives a dropped server, port and open connections with it, to
/// the next test that starts one), and the first test goes on running.
///
/// Router A answers `/pipeline` on runtime `first`. Router B, on its own
/// thread and runtime, then asks the same node for `/pipeline`; the node holds
/// B's first request matching `held` (answering `answer` once released) while
/// `first` runs on, and `first` ends, as a test's runtime ends when the test
/// returns, before the node answers. Router B owes nothing to router A's
/// runtime, so it must answer as if router A had never been. Returns router
/// B's answer.
fn pipeline_after_another_routers_runtime_ends(
    held: serde_json::Value,
    answer: ResponseTemplate,
) -> (StatusCode, serde_json::Value) {
    let chain = FixtureChain::build(13, BTreeMap::new());
    let first = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let a = first.block_on(pipeline_app(&chain, StoreSeed::default()));
    let (status, body) = first.block_on(get_json(&a.app, "/pipeline"));
    assert_eq!(status, StatusCode::OK, "router A: {body}");
    // `first` has its next turn, as it has in any test that goes on after a
    // request: what was left of router A's request is done.
    first.block_on(tokio::task::yield_now());

    let (arrived_tx, arrived) = tokio::sync::oneshot::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    first.block_on(
        Mock::given(method("POST"))
            .and(body_partial_json(held))
            .respond_with(HeldAnswer {
                answer,
                arrived: std::sync::Mutex::new(Some(arrived_tx)),
                release: std::sync::Mutex::new(release_rx),
            })
            .up_to_n_times(1)
            .with_priority(1)
            .mount(&a.server),
    );

    let node = a.server.uri();
    let (b_done_tx, b_done) = tokio::sync::oneshot::channel::<()>();
    let b = std::thread::spawn(move || {
        let answer = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                // The same chain in router B's own stores; its own mock node
                // stays unused: router B asks router A's.
                let chain = FixtureChain::build(13, BTreeMap::new());
                let fixture = pipeline_app_configured(
                    &chain,
                    StoreSeed::default(),
                    &chain.blocks,
                    false,
                    None,
                    |config| config.ckb_rpc_url = node,
                )
                .await;
                get_json(&fixture.app, "/pipeline").await
            });
        let _ = b_done_tx.send(());
        answer
    });

    // `first` runs on until the node has router B's held request (or router B
    // has answered without it: then the test cannot say anything and fails).
    let held = first.block_on(async {
        tokio::select! {
            arrived = arrived => arrived.is_ok(),
            _ = b_done => false,
        }
    });
    drop(first);
    release.send(()).unwrap();
    let (status, body) = b.join().unwrap();
    assert!(
        held,
        "router B answered before the node had its held request: {status} {body}"
    );
    (status, body)
}

/// The cellbase reward lookup (`get_block_economic_state`): the call
/// `r3_pipeline_deep_fork_dispatch_stops_above_the_fork_point` met failing
/// now and then in a whole run ("error sending request" to its own node).
#[test]
fn a_routers_reward_lookup_outlives_another_routers_runtime() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    // Block 13 pays block 2's reward.
    let (status, body) = pipeline_after_another_routers_runtime_ends(
        serde_json::json!({
            "method": "get_block_economic_state",
            "params": [chain.hash_hex(2)]
        }),
        block_economic_state_answer(&chain.hash_hex(13), MOCK_MINER_REWARD),
    );
    assert_eq!(status, StatusCode::OK, "router B: {body}");
    assert_eq!(body["status"], "ok", "{body}");
}

/// The tx-pool read (`tx_pool_info`), through the pool source's own client.
#[test]
fn a_routers_pool_read_outlives_another_routers_runtime() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    let (status, body) = pipeline_after_another_routers_runtime_ends(
        serde_json::json!({ "method": "tx_pool_info" }),
        tx_pool_info_answer(&pool_at_tip(&chain, vec![], vec![])),
    );
    assert_eq!(status, StatusCode::OK, "router B: {body}");
    assert_eq!(body["status"], "ok", "{body}");
}

// ---------------------------------------------------------------------------
// Round 2 after the gate, lane A2, N3: no read view pinned while the node is
// asked
// ---------------------------------------------------------------------------

/// How long the node holds each answer in the tests below: long enough for
/// the test to count the pinned views while the request waits for it.
const NODE_HOLDS: Duration = Duration::from_millis(1_500);

/// Wait (bounded) until the process shows no pinned read view, while
/// `request` still waits for the node's held answer.
async fn assert_no_view_pinned_while_the_node_answers(
    request: &tokio::task::JoinHandle<(StatusCode, serde_json::Value)>,
    asked: &str,
) {
    let started = std::time::Instant::now();
    while ckbadger_store::read_view::pinned_read_scopes() != 0 {
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "the request keeps a read view pinned while the node answers {asked} ({} pinned)",
            ckbadger_store::read_view::pinned_read_scopes()
        );
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert!(
        !request.is_finished(),
        "the node has not answered {asked} yet"
    );
}

/// `/pipeline` asks the node for its pool (`tx_pool_info`, then the verbose
/// pool, then `tx_pool_info` again) with no read view pinned: catch-up is
/// exclusive with pinned scopes, so a node that accepts the call and does not
/// answer held the whole API's view (2026-12-06: the `api_pipeline` binary
/// hung 46 minutes on that, a test's runtime drop waiting for a catch-up that
/// waited for this view). The node holds each `tx_pool_info` answer.
#[tokio::test]
async fn pipeline_holds_no_read_view_while_the_node_reads_its_pool() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    let pool = pool_at_tip(&chain, vec![], vec![]);
    let fixture = pipeline_app_with(
        &chain,
        StoreSeed::default(),
        &chain.blocks,
        true,
        Some(pool.clone()),
    )
    .await;
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({ "method": "tx_pool_info" }),
        ))
        .respond_with(tx_pool_info_answer(&pool).set_delay(NODE_HOLDS))
        .with_priority(1)
        .mount(&fixture.server)
        .await;

    // No other test's request runs while this one counts pinned views.
    let exclusive = REQUESTS.write().await;
    let app = fixture.ungated_app.clone();
    let request = tokio::spawn(async move { get_json(&app, "/pipeline").await });
    first_pool_tip_read(&fixture.server).await;
    assert_no_view_pinned_while_the_node_answers(&request, "tx_pool_info").await;
    drop(exclusive);

    let (status, json) = request.await.unwrap();
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["status"], "ok", "{json}");
    assert_eq!(json["tip"]["number"], 13, "{json}");
}

/// `/pipeline` asks the node for each shown block's reward target
/// (`get_block_economic_state`) with no read view pinned. The node holds each
/// answer; the pool is answered at once.
#[tokio::test]
async fn pipeline_holds_no_read_view_while_the_node_is_asked_a_reward() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    let fixture = pipeline_app_with(
        &chain,
        StoreSeed::default(),
        &chain.blocks,
        false,
        Some(pool_at_tip(&chain, vec![], vec![])),
    )
    .await;
    let pairs: Vec<(String, String)> = (FINALIZATION_DELAY + 1..=chain.tip())
        .map(|x| (chain.hash_hex(x - FINALIZATION_DELAY), chain.hash_hex(x)))
        .collect();
    let pairs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(target, finalized_at)| (target.as_str(), finalized_at.as_str()))
        .collect();
    mount_block_economic_state_rpc_delayed(&fixture.server, &pairs, NODE_HOLDS).await;

    // No other test's request runs while this one counts pinned views.
    let exclusive = REQUESTS.write().await;
    let app = fixture.ungated_app.clone();
    let request = tokio::spawn(async move { get_json(&app, "/pipeline").await });
    let started = std::time::Instant::now();
    while economic_state_calls(&fixture.server).await == 0 {
        assert!(
            started.elapsed() < FIRST_POOL_READ_BOUND,
            "the node was never asked a reward"
        );
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert_no_view_pinned_while_the_node_answers(&request, "get_block_economic_state").await;
    drop(exclusive);

    let (status, json) = request.await.unwrap();
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["status"], "ok", "{json}");
    assert_eq!(
        block_json(&json, 13)["cellbase"]["pays"]["number"],
        2,
        "{json}"
    );
}

// ---------------------------------------------------------------------------
// Round 3 after the gate, lane A3: no handler asks the node with a read view
// pinned
// ---------------------------------------------------------------------------

/// The node-RPC requests for `rpc` the node received.
async fn rpc_calls(server: &MockServer, rpc: &str) -> usize {
    server
        .received_requests()
        .await
        .expect("wiremock records requests")
        .iter()
        .filter(|request| {
            let body: serde_json::Value =
                serde_json::from_slice(&request.body).expect("node RPC request bodies are JSON");
            body["method"] == rpc
        })
        .count()
}

/// `path` asks the node `rpc` with no read view pinned: the node holds its
/// `answer` for [`NODE_HOLDS`] (a mock of the first priority, before every
/// other of the fixture's), and while it does the process shows no pinned
/// view. Returns the route's answer once the node has answered.
async fn asks_the_node_unpinned(
    fixture: &PipelineApp,
    path: &str,
    rpc: &str,
    answer: ResponseTemplate,
) -> (StatusCode, serde_json::Value) {
    Mock::given(method("POST"))
        .and(body_partial_json(serde_json::json!({ "method": rpc })))
        .respond_with(answer.set_delay(NODE_HOLDS))
        .with_priority(1)
        .mount(&fixture.server)
        .await;
    // No other test's request runs while this one counts pinned views.
    let exclusive = REQUESTS.write().await;
    let app = fixture.ungated_app.clone();
    let request_path = path.to_string();
    let request = tokio::spawn(async move { get_json(&app, &request_path).await });
    let started = std::time::Instant::now();
    while rpc_calls(&fixture.server, rpc).await == 0 {
        assert!(
            started.elapsed() < FIRST_POOL_READ_BOUND,
            "{path} never asked the node {rpc}"
        );
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert_no_view_pinned_while_the_node_answers(&request, &format!("{rpc} for {path}")).await;
    drop(exclusive);
    request.await.unwrap()
}

/// A node answer: `result` as its JSON-RPC result.
fn rpc_answer(result: serde_json::Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": result
    }))
}

/// A transaction hash no store and no node holds.
const UNKNOWN_TX: &str = "0x7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a";

/// The node-only `/mempool` routes ask with no view pinned.
#[tokio::test]
async fn the_mempool_routes_hold_no_read_view_while_the_node_answers() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    let info = serde_json::json!({
        "tip_hash": chain.hash_hex(13),
        "tip_number": "0xd",
        "last_txs_updated_at": "0x1",
        "pending": "0x0",
        "proposed": "0x0",
        "orphan": "0x0",
        "total_tx_size": "0x0",
        "total_tx_cycles": "0x0",
        "min_fee_rate": "0x3e8"
    });
    let empty_pool = serde_json::json!({ "pending": {}, "proposed": {} });
    for (path, rpc, result) in [
        ("/mempool/info", "tx_pool_info", info),
        (
            "/mempool/transactions",
            "get_raw_tx_pool",
            empty_pool.clone(),
        ),
        ("/mempool/blocks", "get_raw_tx_pool", empty_pool),
    ] {
        let fixture = pipeline_app(&chain, StoreSeed::default()).await;
        let (status, json) = asks_the_node_unpinned(&fixture, path, rpc, rpc_answer(result)).await;
        assert_eq!(status, StatusCode::OK, "{path}: {json}");
    }
}

/// A block's detail and the block list ask the node for each block's reward
/// (`get_block_economic_state`) with no view pinned.
#[tokio::test]
async fn the_block_routes_hold_no_read_view_while_the_node_is_asked_a_reward() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    for path in ["/blocks/2", "/blocks?cursor=3&limit=3"] {
        let fixture = pipeline_app(&chain, StoreSeed::default()).await;
        let (status, json) = asks_the_node_unpinned(
            &fixture,
            path,
            "get_block_economic_state",
            block_economic_state_answer(&chain.hash_hex(13), MOCK_MINER_REWARD),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{path}: {json}");
    }
}

/// Every route that asks the node about a transaction the store does not
/// hold (`get_transaction`) asks with no view pinned.
#[tokio::test]
async fn the_transaction_lookups_hold_no_read_view_while_the_node_answers() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    for (path, expected) in [
        (
            format!("/graph/transaction/{UNKNOWN_TX}"),
            StatusCode::NOT_FOUND,
        ),
        (format!("/search?q={UNKNOWN_TX}"), StatusCode::OK),
        (
            format!("/transactions/{UNKNOWN_TX}/detail"),
            StatusCode::NOT_FOUND,
        ),
        (
            format!("/transactions/{UNKNOWN_TX}/lifecycle"),
            StatusCode::OK,
        ),
    ] {
        let fixture = pipeline_app(&chain, StoreSeed::default()).await;
        let (status, json) = asks_the_node_unpinned(
            &fixture,
            &path,
            "get_transaction",
            rpc_answer(serde_json::Value::Null),
        )
        .await;
        assert_eq!(status, expected, "{path}: {json}");
    }
}

/// The hard-fork routes ask the node for its consensus features
/// (`get_consensus`, on every request) with no view pinned.
#[tokio::test]
async fn the_hardfork_routes_hold_no_read_view_while_the_node_answers() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    for path in ["/hardforks", "/hardforks/events"] {
        let fixture = pipeline_app(&chain, StoreSeed::default()).await;
        let (status, json) = asks_the_node_unpinned(
            &fixture,
            path,
            "get_consensus",
            rpc_answer(mainnet_get_consensus_result()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{path}: {json}");
    }
}

/// The network statistics ask the node for its tip (`get_tip_block_number`)
/// with no view pinned.
#[tokio::test]
async fn the_network_statistics_hold_no_read_view_while_the_node_answers() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    let fixture = pipeline_app(&chain, StoreSeed::default()).await;
    let (status, json) = asks_the_node_unpinned(
        &fixture,
        "/statistics/network",
        "get_tip_block_number",
        rpc_answer(serde_json::json!("0xd")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
}

/// The pipeline fixture over `chain` whose router has its consensus
/// parameters `loaded`, or loads them from the node on first use. For the
/// proposal fees (`fees`), the node's reward for block 2 has a proposal part
/// of 0: block 2 proposes nothing (the proposal fees' own test's node).
async fn consensus_fixture(chain: &FixtureChain, fees: bool, loaded: bool) -> PipelineApp {
    let fixture = pipeline_app_configured(
        chain,
        StoreSeed::default(),
        &chain.blocks,
        !fees,
        Some(pool_at_tip(chain, vec![], vec![])),
        |config| {
            if !loaded {
                config.consensus = None;
            }
        },
    )
    .await;
    if fees {
        mount_block_economic_state_rpc_with(
            &fixture.server,
            &[(&chain.hash_hex(2), &chain.hash_hex(13))],
            MockMinerReward {
                proposal: 0,
                ..MOCK_MINER_REWARD
            },
            Duration::ZERO,
        )
        .await;
    }
    fixture
}

/// The first `state.consensus()` of a router asks the node (`get_consensus`)
/// with no view pinned, from every route that reads the consensus
/// parameters: each route on a router that has not loaded them yet. Its
/// answer is the one the same route gives on a router whose parameters are
/// loaded (asks the node nothing): what a client sees does not change, an
/// error of this fixture (no cell payloads for the transaction routes)
/// included.
#[tokio::test]
async fn the_first_consensus_load_holds_no_read_view_while_the_node_answers() {
    let chain = FixtureChain::build(13, BTreeMap::new());
    let cellbase = format!(
        "0x{}",
        hex::encode(chain.blocks[2].transactions()[0].hash().as_slice())
    );
    for path in [
        "/blocks/2".to_string(),
        "/blocks?cursor=3&limit=3".to_string(),
        "/blocks/2/proposals".to_string(),
        "/blocks/2/proposal-fees".to_string(),
        "/graph/proposals/2".to_string(),
        "/charts/epoch-time-length".to_string(),
        "/charts/uncle-rate".to_string(),
        "/transactions?limit=5".to_string(),
        format!("/transactions/{cellbase}"),
        format!("/transactions/{cellbase}/detail"),
        format!("/transactions/{cellbase}/lifecycle"),
        "/mempool/blocks".to_string(),
        "/pipeline".to_string(),
    ] {
        // The proposal fees check the node's proposal reward against the
        // fees they count: block 2 proposes nothing, so its reward's
        // proposal part is 0 (the proposal fees' own test's node).
        let fees = path.ends_with("/proposal-fees");
        let loaded = consensus_fixture(&chain, fees, true).await;
        let expected = get_json(&loaded.app, &path).await;
        let fixture = consensus_fixture(&chain, fees, false).await;
        let answered = asks_the_node_unpinned(
            &fixture,
            &path,
            "get_consensus",
            rpc_answer(mainnet_get_consensus_result()),
        )
        .await;
        assert_eq!(answered, expected, "{path}");
    }
}
