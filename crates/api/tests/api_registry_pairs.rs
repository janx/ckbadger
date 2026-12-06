//! Re-sync round E: a pair is a protocol's only on the network that deploys
//! it, and only where the protocol's contract validates the cell.
//!
//! Rule 1, through the API. A lock runs only when its cell is spent, so
//! anyone can create a cell here whose lock names the OTHER network's Type
//! ID: it runs no code here and can never be spent. Every reader of the
//! registry asks it for the store's network, so such a cell is no protocol's
//! on any page: the cell page names no protocol for its lock and gives no
//! hint of one, the transaction's activity carries no action for it, and a
//! standard lock of the other network is a lock the transaction calls, whose
//! args no layout decodes. The chain is written by the bulk sync and, apart,
//! by the live path, on each network, and the API answers alike over both
//! stores.
//!
//! Rule 2, through the API. A cell under a binary's data-hash pair is the
//! protocol's only where the protocol's contract validates the cell. The
//! did-cell-type contract (`.bit Cell`) checks only the cells under its Type
//! ID, and the RGB++ lock reads its config from the transaction holding the
//! code cell its own pair names: a `.bit Cell`-shaped cell under the binary
//! by `data1` is no identity on any page, and a cell under the RGB++ binary
//! names no protocol and makes no action.

use crate::api_layout_pins::{
    hex32, lock, lock_hash, node_block, plain, Chain, FUND, GENESIS_C, GENESIS_CELLBASE,
    SECONDARY_EPOCH_REWARD,
};
use crate::common::*;
use ckbadger_indexer::rpc::{BlockResponseWithCycles, CellOutput, Script};
use ckbadger_indexer::sync::live_test_support::{restart, write_live_batch};

/// Transaction tags of [`network_fixture`]'s block 1.
const RGBPP: u16 = 0x0101;
const JOYID: u16 = 0x0102;
const SALE: u16 = 0x0103;

const RGBPP_MAINNET: &str = "0xbc6c568a1a0d0a09f6844dc9d74ddb4343c32143ff25f727c59edf4fb72d6936";
const RGBPP_TESTNET3: &str = "0x61ca7a4796a4eb19ca4f0d065cb9b10ddcf002f10f7cbb810c706cb6bb5c3248";
const JOYID_MAINNET: &str = "0xd00c84f0ec8fd441c38bc3f87a371f547190f2fcff88e642bc5bf54b9e318323";
const JOYID_TESTNET: &str = "0xd23761b364210735c19c60561d213fb3beae2fd6172743719eff6920e020baac";
const SALE_LOCK_MAINNET: &str =
    "0x086c8f4e9d4272e3dfbaca399792f730e6604591e87931ee6d67047a3c900879";
const SALE_LOCK_TESTNET: &str =
    "0x498ab6b49b6b25b3c47fcea74bd8a4447bc4efda6417809152a846e058ad0ae4";
const XUDT_DATA1: &str = "0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95";

/// `(own, other)`: the network's own reference of a lock and the other
/// network's.
fn pair(
    network: &str,
    mainnet: &'static str,
    testnet: &'static str,
) -> (&'static str, &'static str) {
    if network == "mainnet" {
        (mainnet, testnet)
    } else {
        (testnet, mainnet)
    }
}

fn by_type(code_hash: &str, args: &[u8]) -> Script {
    Script {
        code_hash: code_hash.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode(args)),
    }
}

fn locked(
    capacity_ckb: u64,
    lock: Script,
    type_: Option<Script>,
    data: &[u8],
) -> (CellOutput, String) {
    (
        CellOutput {
            capacity: format!("0x{:x}", capacity_ckb * 100_000_000),
            lock,
            type_,
        },
        format!("0x{}", hex::encode(data)),
    )
}

fn xudt(seed: u8) -> Script {
    Script {
        code_hash: XUDT_DATA1.to_string(),
        hash_type: "data1".to_string(),
        args: format!("0x{}", hex::encode([seed; 32])),
    }
}

fn rgbpp_args(seed: u8) -> Vec<u8> {
    let mut args = 1u32.to_le_bytes().to_vec();
    args.extend([seed; 32]);
    args
}

fn sale_args(seed: u8) -> Vec<u8> {
    let mut args = vec![seed; 32];
    args.extend(1_000_000_000_000u64.to_le_bytes());
    args
}

/// Block 1 on `network`: each transaction makes a cell under the network's
/// own reference of a lock (output 0) beside one under the other network's
/// (output 1): two xUDT cells under the RGB++ lock (`RGBPP`), two plain
/// cells under JoyID with its 22-byte args (`JOYID`), two `.cell` offer
/// cells under the sale lock (`SALE`).
fn network_fixture(network: &str) -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let (rgbpp_own, rgbpp_other) = pair(network, RGBPP_MAINNET, RGBPP_TESTNET3);
    let (joyid_own, joyid_other) = pair(network, JOYID_MAINNET, JOYID_TESTNET);
    let (sale_own, sale_other) = pair(network, SALE_LOCK_MAINNET, SALE_LOCK_TESTNET);
    let amount = 10u128.to_le_bytes();
    let rgbpp = c.tx(
        RGBPP,
        vec![c.input(GENESIS_CELLBASE, 0)],
        vec![
            locked(
                500,
                by_type(rgbpp_own, &rgbpp_args(1)),
                Some(xudt(0x41)),
                &amount,
            ),
            locked(
                500,
                by_type(rgbpp_other, &rgbpp_args(2)),
                Some(xudt(0x42)),
                &amount,
            ),
            plain(FUND - 1_001, 0x20),
        ],
    );
    let joyid = c.tx(
        JOYID,
        vec![c.input(GENESIS_CELLBASE, 1)],
        vec![
            locked(500, by_type(joyid_own, &[0x01; 22]), None, &[]),
            locked(500, by_type(joyid_other, &[0x02; 22]), None, &[]),
            plain(FUND - 1_001, 0x21),
        ],
    );
    let sale = c.tx(
        SALE,
        vec![c.input(GENESIS_CELLBASE, 2)],
        vec![
            locked(500, by_type(sale_own, &sale_args(0x03)), None, &[]),
            locked(500, by_type(sale_other, &sale_args(0x04)), None, &[]),
            plain(FUND - 1_001, 0x22),
        ],
    );
    let b1 = c.block(1, 0, vec![rgbpp, joyid, sale]);
    (c, vec![genesis, b1])
}

/// Which sync path writes the store the API reads.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Written {
    /// The bulk sync, then a restart of the indexer.
    Bulk,
    /// The live path, a block a batch.
    Live,
}

pub(crate) struct App {
    pub(crate) app: axum::Router,
    pub(crate) chain: Chain,
    /// The domain store the API reads (lane "protocol drift", V: the tx-pool
    /// mirror of `api_dotcell_layouts` runs over it).
    pub(crate) domain: Arc<CkbadgerStore>,
    _rpc: MockServer,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    _node: TestCkbChain,
}

/// `fixture`'s blocks written by `written` on a store of `network`, and the
/// API of that network over the stores and the node database.
pub(crate) async fn app_on(
    network: &str,
    written: Written,
    fixture: (Chain, Vec<BlockResponseWithCycles>),
) -> App {
    app_on_seeded(network, written, fixture, &|_| {}).await
}

/// [`app_on`], with `seed` run on the domain store after the sync and before
/// the API is built (what a fixture's chain cannot carry: lane X binds the
/// default lock's Type ID, which a real genesis deploys).
pub(crate) async fn app_on_seeded(
    network: &str,
    written: Written,
    (chain, blocks): (Chain, Vec<BlockResponseWithCycles>),
    seed: &dyn Fn(&CkbadgerStore),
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
    let network_value = match network {
        "mainnet" => ckbadger_indexer::parser::registry::Network::Mainnet,
        _ => ckbadger_indexer::parser::registry::Network::Testnet,
    };
    match written {
        Written::Bulk => {
            ckbadger_indexer::sync::bulk_build_into_stores_on_network_for_test(
                &domain,
                &append,
                &blocks,
                network_value,
            )
            .unwrap_or_else(|e| panic!("the bulk sync stopped: {e:#}"));
            drop(restart(domain.clone(), append.clone(), network).unwrap());
        }
        Written::Live => {
            let indexer = restart(domain.clone(), append.clone(), network).unwrap();
            for block in &blocks {
                write_live_batch(&indexer, vec![block.clone()])
                    .await
                    .unwrap_or_else(|e| panic!("the live path stopped: {e:#}"));
            }
        }
    }
    seed(&domain);
    let api_domain = domain.clone();
    let node = seed_ckb_chain(&blocks.iter().map(node_block).collect::<Vec<_>>());
    let rpc = MockServer::start().await;
    mount_block_economic_state_not_finalized(&rpc).await;
    let mut config = AppConfig {
        ckb_rpc_url: rpc.uri(),
        ..test_config_with_ckb_db_path(
            domain,
            append,
            node.path.clone(),
            Some(node.cleanup.clone()),
        )
    };
    config.ckb_network = network.to_string();
    let app = create_router(config).await;
    App {
        app,
        chain,
        domain: api_domain,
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

/// The cell page of output `index` of `tag`: its lock's protocol slug, and
/// the reasons of its script hints.
async fn cell_lock_reading(
    app: &App,
    tag: u16,
    index: u32,
    wrong: &mut Vec<String>,
) -> Option<(serde_json::Value, Vec<String>)> {
    let path = format!("/cells/{}/{index}", hex32(app.chain.tx_hash(tag)));
    let body = answer(app, &path, wrong).await?;
    let hints = body["dataAnalysis"]["heuristicGuesses"]
        .as_array()
        .map(|guesses| {
            guesses
                .iter()
                .filter(|guess| guess["kind"] == "script_hint")
                .map(|guess| guess["reason"].as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default();
    Some((body["protocolScript"]["lock"].clone(), hints))
}

/// The activity of transaction `tag`: its protocol actions as
/// `(protocol, action)`, and its called locks as `(code hash, decoded)`.
async fn activity_reading(
    app: &App,
    tag: u16,
    wrong: &mut Vec<String>,
) -> Option<(Vec<(String, String)>, Vec<(String, serde_json::Value)>)> {
    let path = format!("/transactions/{}", hex32(app.chain.tx_hash(tag)));
    let body = answer(app, &path, wrong).await?;
    let activity = &body["activity"];
    let actions = activity["protocolActions"]
        .as_array()
        .unwrap_or_else(|| panic!("{path}: no protocolActions in {body}"))
        .iter()
        .map(|action| {
            (
                action["protocol"].as_str().unwrap().to_string(),
                action["action"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let calls = activity["lockCalls"]
        .as_array()
        .unwrap_or_else(|| panic!("{path}: no lockCalls in {body}"))
        .iter()
        .map(|call| {
            (
                call["lockCodeHash"].as_str().unwrap().to_string(),
                call["decoded"].clone(),
            )
        })
        .collect();
    Some((actions, calls))
}

/// Re-sync round E, rule 1, through the API on each network over either sync
/// path: the cell under the other network's RGB++ Type ID names no protocol
/// on its cell page and makes no `receive` (the network's own does both);
/// the other network's `.cell` sale-lock offer cell names no protocol and
/// gives no sale-lock hint (the network's own does); the other network's
/// JoyID cell is a lock the transaction calls, whose args nothing decodes
/// (the network's own JoyID is a standard lock, no call).
#[tokio::test]
async fn a_lock_under_the_other_networks_type_id_is_no_protocols_through_the_api() {
    let mut wrong = Vec::new();
    for network in ["mainnet", "testnet"] {
        let (_, joyid_other) = pair(network, JOYID_MAINNET, JOYID_TESTNET);
        let (_, rgbpp_other) = pair(network, RGBPP_MAINNET, RGBPP_TESTNET3);
        let (_, sale_other) = pair(network, SALE_LOCK_MAINNET, SALE_LOCK_TESTNET);
        for written in [Written::Bulk, Written::Live] {
            let what = format!("{network}, {written:?}");
            let app = app_on(network, written, network_fixture(network)).await;
            let sale_hint = |hints: &[String]| {
                hints
                    .iter()
                    .any(|hint| hint.starts_with("Lock script indicates Cells Sale Lock"))
            };
            if let Some((slug, hints)) = cell_lock_reading(&app, RGBPP, 0, &mut wrong).await {
                if slug != "rgb" || !hints.is_empty() {
                    wrong.push(format!("{what}: the own RGB++ cell: {slug} {hints:?}"));
                }
            }
            if let Some((slug, hints)) = cell_lock_reading(&app, RGBPP, 1, &mut wrong).await {
                if !slug.is_null() || !hints.is_empty() {
                    wrong.push(format!(
                        "{what}: the other network's RGB++ cell: {slug} {hints:?}"
                    ));
                }
            }
            if let Some((slug, hints)) = cell_lock_reading(&app, SALE, 0, &mut wrong).await {
                if slug != "dotcell-sale-lock" || !sale_hint(&hints) {
                    wrong.push(format!("{what}: the own offer cell: {slug} {hints:?}"));
                }
            }
            if let Some((slug, hints)) = cell_lock_reading(&app, SALE, 1, &mut wrong).await {
                if !slug.is_null() || sale_hint(&hints) {
                    wrong.push(format!(
                        "{what}: the other network's offer cell: {slug} {hints:?}"
                    ));
                }
            }
            if let Some((actions, calls)) = activity_reading(&app, RGBPP, &mut wrong).await {
                let expected = vec![("rgbpp".to_string(), "receive".to_string())];
                if actions != expected {
                    wrong.push(format!("{what}: the RGB++ actions {actions:?}"));
                }
                if !calls.iter().any(|(code, _)| code == rgbpp_other) {
                    wrong.push(format!("{what}: the RGB++ lock calls {calls:?}"));
                }
            }
            if let Some((actions, calls)) = activity_reading(&app, JOYID, &mut wrong).await {
                let expected = vec![(joyid_other.to_string(), serde_json::Value::Null)];
                if !actions.is_empty() || calls != expected {
                    wrong.push(format!("{what}: the JoyID activity {actions:?} {calls:?}"));
                }
            }
            if let Some((actions, calls)) = activity_reading(&app, SALE, &mut wrong).await {
                if !actions.is_empty() || !calls.iter().any(|(code, _)| code == sale_other) {
                    wrong.push(format!("{what}: the sale activity {actions:?} {calls:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Transaction tags of [`binary_fixture`]'s block 1.
const BINARY_BIT_CELL: u16 = 0x0201;
const BINARY_RGBPP: u16 = 0x0202;

const BIT_CELL_BINARY_MAINNET: &str =
    "0x45721f0b3b48458087f4316410c4118d4d58b20b9de408073f8f59c745e1d6cd";
const RGBPP_BINARY_MAINNET: &str =
    "0x1c629e18b5b072b44c8befe045ce78ea662bac8dafe614e89629e6b688601324";
/// A current mainnet `.bit Cell` (`888899.bit`): its type args and data.
const REAL_BIT_CELL_ARGS: &str = "006d5680998ef5d153b1f07f1c13f5f0d910ceaa28f8954906476551f61ff026";
const REAL_BIT_CELL_DATA: &str = "6400000010000000140000004000000000000000280000000001ffd4c1648c7831e9751abc387717ac92ccd8bb4bb268eb69000000003838383839392e62697420000000cff856f49d7a01d48c6a167b5f1bf974d31c375548eea3cf63145a233929f938";

/// A script under a binary's data-hash pair (`data1`).
fn binary_pair(version_hash: &str, args: &[u8]) -> Script {
    Script {
        code_hash: version_hash.to_string(),
        hash_type: "data1".to_string(),
        args: format!("0x{}", hex::encode(args)),
    }
}

/// Block 1 on mainnet: a `.bit Cell`-shaped cell (a real cell's args and
/// data) under the did-cell-type binary by `data1`, owner 0x30
/// (`BINARY_BIT_CELL`); an xUDT cell under the RGB++ lock binary by `data1`
/// (`BINARY_RGBPP`).
fn binary_fixture() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let bit_cell = c.tx(
        BINARY_BIT_CELL,
        vec![c.input(GENESIS_CELLBASE, 0)],
        vec![
            locked(
                500,
                lock(0x30),
                Some(binary_pair(
                    BIT_CELL_BINARY_MAINNET,
                    &hex::decode(REAL_BIT_CELL_ARGS).unwrap(),
                )),
                &hex::decode(REAL_BIT_CELL_DATA).unwrap(),
            ),
            plain(FUND - 501, 0x20),
        ],
    );
    let rgbpp = c.tx(
        BINARY_RGBPP,
        vec![c.input(GENESIS_CELLBASE, 1)],
        vec![
            locked(
                500,
                binary_pair(RGBPP_BINARY_MAINNET, &rgbpp_args(3)),
                Some(xudt(0x43)),
                &10u128.to_le_bytes(),
            ),
            plain(FUND - 501, 0x21),
        ],
    );
    let b1 = c.block(1, 0, vec![bit_cell, rgbpp]);
    (c, vec![genesis, b1])
}

/// (The fixture uses each binary by `data1`; by `data`, `data2` and the other
/// network's binaries the pairs are held by the registry's pin,
/// `crates/indexer/tests/layout_rows.rs`; re-sync round E, round 5, K5.)
///
/// Re-sync round E, rule 2, through the API on mainnet over either sync
/// path: the `.bit Cell`-shaped cell under the binary's data-hash pair has no
/// protocol and no display on its cell page and is its owner's `script`
/// cell (a cell under a type nothing registers), not an identity; the cell
/// under the RGB++ lock binary names no protocol and its transaction makes
/// no action.
#[tokio::test]
async fn a_cell_under_a_binary_its_contract_does_not_validate_is_no_protocols_through_the_api() {
    let mut wrong = Vec::new();
    for written in [Written::Bulk, Written::Live] {
        let app = app_on("mainnet", written, binary_fixture()).await;
        let path = format!("/cells/{}/0", hex32(app.chain.tx_hash(BINARY_BIT_CELL)));
        if let Some(body) = answer(&app, &path, &mut wrong).await {
            if !body["protocolScript"]["type"].is_null() || !body["display"].is_null() {
                wrong.push(format!(
                    "{written:?}: the binary-pair .bit Cell: {} {}",
                    body["protocolScript"], body["display"]
                ));
            }
        }
        let path = format!("/addresses/{}/cells", lock_hash(0x30));
        if let Some(body) = answer(&app, &path, &mut wrong).await {
            let classes: Vec<serde_json::Value> = body["data"]
                .as_array()
                .unwrap_or_else(|| panic!("{path}: {body}"))
                .iter()
                .map(|row| row["class"].clone())
                .collect();
            if classes != vec![serde_json::json!("script")] {
                wrong.push(format!("{written:?}: the owner's cells {classes:?}"));
            }
        }
        if let Some((slug, _)) = cell_lock_reading(&app, BINARY_RGBPP, 0, &mut wrong).await {
            if !slug.is_null() {
                wrong.push(format!("{written:?}: the RGB++ binary cell's lock: {slug}"));
            }
        }
        if let Some((actions, _)) = activity_reading(&app, BINARY_RGBPP, &mut wrong).await {
            if !actions.is_empty() {
                wrong.push(format!("{written:?}: the RGB++ binary actions {actions:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

const UNREAD_JOYID: u16 = 0x0301;
const UNREAD_SPEND: u16 = 0x0302;
/// The JoyID binary (`joyid.toml`, an `unread` version) and the Shadow
/// Lock's binary, which is also its deployment's canonical reference by
/// `data1` (`shadow-lock.toml`).
const JOYID_BINARY_MAINNET: &str =
    "0x7e1baf1e2c98959b3b2972b57942cd6977afce520551913a6ff4933037848d0a";
const SHADOW_LOCK: &str = "0x6361d4b20d845953d9c9431bbba08905573005a71e2a2432e7e0e7c685666f24";

/// Block 1 on mainnet: a cell under the JoyID binary by `data1` and one under
/// the Shadow Lock's reference by `data1` (`UNREAD_JOYID`); block 2 spends
/// both (`UNREAD_SPEND`).
fn unread_fixture() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let mut shadow_args = vec![0x01];
    shadow_args.extend_from_slice(&[0x5d; 32]);
    let created = c.tx(
        UNREAD_JOYID,
        vec![c.input(GENESIS_CELLBASE, 0)],
        vec![
            locked(
                500,
                binary_pair(JOYID_BINARY_MAINNET, &[0x4a; 22]),
                None,
                &[],
            ),
            locked(500, binary_pair(SHADOW_LOCK, &shadow_args), None, &[]),
            plain(FUND - 1_001, 0x20),
        ],
    );
    let b1 = c.block(1, 0, vec![created]);
    let spend = c.tx(
        UNREAD_SPEND,
        vec![c.input(UNREAD_JOYID, 0), c.input(UNREAD_JOYID, 1)],
        vec![plain(999, 0x21)],
    );
    let b2 = c.block(2, 0, vec![spend]);
    (c, vec![genesis, b1, b2])
}

/// Re-sync round E, round 5, K1, through the API on mainnet over either sync
/// path: the cell under the JoyID binary by `data1` (an `unread` version, no
/// pair of JoyID's now) is a lock the creating transaction calls, its args
/// decoded by nothing; the cell under the Shadow Lock's canonical `data1`
/// reference (its deployment's own, whatever its version says) is still the
/// Shadow Lock's: its call's args read by its layout.
#[tokio::test]
async fn a_lock_under_an_unread_binary_is_a_lock_the_transaction_calls() {
    let mut wrong = Vec::new();
    for written in [Written::Bulk, Written::Live] {
        let app = app_on("mainnet", written, unread_fixture()).await;
        // A transaction calls a non-standard lock it creates a cell under
        // (`lock_calls`, the senders' activity).
        if let Some((actions, calls)) = activity_reading(&app, UNREAD_JOYID, &mut wrong).await {
            let joyid = calls.iter().find(|(code, _)| code == JOYID_BINARY_MAINNET);
            let shadow = calls.iter().find(|(code, _)| code == SHADOW_LOCK);
            if !actions.is_empty()
                || joyid.is_none_or(|(_, decoded)| !decoded.is_null())
                || shadow.is_none_or(|(_, decoded)| decoded.is_null())
            {
                wrong.push(format!("{written:?}: actions {actions:?}, calls {calls:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Re-sync round E, round 6, M1: the Shadow Lock's testnet deployment, as
/// the chain shows it (the same binary under the same `data1` reference as
/// mainnet's: 440 live cells since block 15,002,682, the lead's census at
/// testnet tip 23,176,817). On a testnet store, over either sync path, a cell
/// under it is the Shadow Lock's: the creating transaction's call of it has
/// its args read by the lock's layout. (The registry held this before the
/// metadata listed the testnet deployment: a canonical data-hash reference is
/// a binary pair, both networks'; the import, the store's name and family of
/// it, is what testnet lacked: `label_import`'s
/// `the_bundled_testnet_import_holds_the_shadow_locks_deployment`.)
#[tokio::test]
async fn the_shadow_lock_s_testnet_deployment_is_the_shadow_lock() {
    let mut wrong = Vec::new();
    for written in [Written::Bulk, Written::Live] {
        let app = app_on("testnet", written, unread_fixture()).await;
        if let Some((_, calls)) = activity_reading(&app, UNREAD_JOYID, &mut wrong).await {
            let shadow = calls.iter().find(|(code, _)| code == SHADOW_LOCK);
            if shadow.is_none_or(|(_, decoded)| decoded.is_null()) {
                wrong.push(format!("{written:?}: calls {calls:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
