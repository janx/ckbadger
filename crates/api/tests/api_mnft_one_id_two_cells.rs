//! Re-sync round C, round 2, R1: one m-NFT token id with two live cells, a
//! chain shape anyone can make (the token binary under its registered data
//! hash pair beside the `type` pair in one transaction; two class cells of one
//! class id each issuing the token). The index keeps ONE row an id; the API's
//! routes of the token and of its class answer 200 after every block, written
//! by the live path block by block, and over a store the bulk sync built.

use crate::api_layout_pins::{
    hex32, lock_hash, node_block, plain, typed, Chain, FUND, GENESIS_C, GENESIS_CELLBASE,
    SECONDARY_EPOCH_REWARD,
};
use crate::common::*;
use ckbadger_indexer::rpc::{BlockResponseWithCycles, Script};
use ckbadger_indexer::sync::live_test_support::{restart, write_live_batch};

/// The m-NFT token binary by its data hash (`data1`), mainnet
/// (`docs/metadata/scripts/m-nft.toml` `version_hash`).
const MNFT_TOKEN_BINARY_MAINNET: &str =
    "0xf677aac8b653741126c760f1c76a24bd9f49e01949cb68f67f998cf62ac350df";

fn class_id(issuer: u8) -> Vec<u8> {
    let mut id = vec![issuer; 20];
    id.extend_from_slice(&0u32.to_be_bytes());
    id
}

fn token_id(issuer: u8) -> Vec<u8> {
    let mut id = class_id(issuer);
    id.extend_from_slice(&0u32.to_be_bytes());
    id
}

fn class_type(issuer: u8) -> Script {
    Script {
        code_hash: ckbadger_indexer::parser::mnft::MNFT_CLASS_CODE_HASH.to_string(),
        hash_type: "type".to_string(),
        args: format!("0x{}", hex::encode(class_id(issuer))),
    }
}

fn token_type(issuer: u8, by_binary: bool) -> Script {
    Script {
        code_hash: if by_binary {
            MNFT_TOKEN_BINARY_MAINNET.to_string()
        } else {
            ckbadger_indexer::parser::mnft::MNFT_TOKEN_CODE_HASH.to_string()
        },
        hash_type: if by_binary { "data1" } else { "type" }.to_string(),
        args: format!("0x{}", hex::encode(token_id(issuer))),
    }
}

/// m-NFT class data: version, total and issued (u32 BE), configure, then
/// name, description and renderer as u16-BE vartexts.
fn class_data(issued: u32) -> Vec<u8> {
    let mut data = vec![0u8];
    data.extend_from_slice(&10u32.to_be_bytes());
    data.extend_from_slice(&issued.to_be_bytes());
    data.push(0);
    for text in ["Twice", "one token id, two cells", ""] {
        data.extend_from_slice(&(text.len() as u16).to_be_bytes());
        data.extend_from_slice(text.as_bytes());
    }
    data
}

fn token_data() -> Vec<u8> {
    let mut data = vec![0u8];
    data.extend_from_slice(&[0x5a; 8]);
    data.extend_from_slice(&[0, 0]);
    data
}

/// Route (a), issuer 0x71: 1 the class; 2 one transaction issues token 0
/// under the `type` pair (owner 0x03) and under the binary by `data1` (owner
/// 0x04); 3 the first token cell spent; 4 the second.
fn route_a() -> Vec<BlockResponseWithCycles> {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let funding = |c: &Chain, index: u32| c.input(GENESIS_CELLBASE, index);
    let f0 = funding(&c, 0);
    let class = c.tx(
        0x0101,
        vec![f0],
        vec![
            typed(500, 0x02, class_type(0x71), &class_data(0)),
            plain(FUND - 501, 0x20),
        ],
    );
    let b1 = c.block(1, 0, vec![class]);
    let (class_in, f1) = (c.input(0x0101, 0), funding(&c, 1));
    let issue = c.tx(
        0x0201,
        vec![class_in, f1],
        vec![
            typed(500, 0x02, class_type(0x71), &class_data(1)),
            typed(500, 0x03, token_type(0x71, false), &token_data()),
            typed(500, 0x04, token_type(0x71, true), &token_data()),
            plain(FUND - 1_001, 0x21),
        ],
    );
    let b2 = c.block(2, 0, vec![issue]);
    let first = c.input(0x0201, 1);
    let spend_first = c.tx(0x0301, vec![first], vec![plain(499, 0x03)]);
    let b3 = c.block(3, 0, vec![spend_first]);
    let second = c.input(0x0201, 2);
    let spend_second = c.tx(0x0401, vec![second], vec![plain(499, 0x04)]);
    let b4 = c.block(4, 0, vec![spend_second]);
    vec![genesis, b1, b2, b3, b4]
}

/// Route (b), issuer 0x72: 1, 2 two class cells of one class id; 3 the first
/// issues token 0 (owner 0x03); 4 the second issues token 0 (owner 0x04);
/// 5 the first token cell spent; 6 the second.
fn route_b() -> Vec<BlockResponseWithCycles> {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let funding = |c: &Chain, index: u32| c.input(GENESIS_CELLBASE, index);
    let mut blocks = vec![genesis];
    for (n, tag) in [(1u64, 0x0101u16), (2, 0x0201)] {
        let f = funding(&c, n as u32 - 1);
        let class = c.tx(
            tag,
            vec![f],
            vec![
                typed(500, 0x02, class_type(0x72), &class_data(0)),
                plain(FUND - 501, 0x20),
            ],
        );
        blocks.push(c.block(n, 0, vec![class]));
    }
    for (n, tag, class_tag, owner) in [
        (3u64, 0x0301u16, 0x0101u16, 0x03u8),
        (4, 0x0401, 0x0201, 0x04),
    ] {
        let (class_in, f) = (c.input(class_tag, 0), funding(&c, n as u32 - 1));
        let issue = c.tx(
            tag,
            vec![class_in, f],
            vec![
                typed(500, 0x02, class_type(0x72), &class_data(1)),
                typed(500, owner, token_type(0x72, false), &token_data()),
                plain(FUND - 501, 0x22),
            ],
        );
        blocks.push(c.block(n, 0, vec![issue]));
    }
    for (n, tag, issue_tag, owner) in [
        (5u64, 0x0501u16, 0x0301u16, 0x03u8),
        (6, 0x0601, 0x0401, 0x04),
    ] {
        let cell = c.input(issue_tag, 1);
        let spend = c.tx(tag, vec![cell], vec![plain(499, owner)]);
        blocks.push(c.block(n, 0, vec![spend]));
    }
    blocks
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

/// The token's and the class's routes, each 200 once the item exists.
async fn assert_routes_answer(app: &axum::Router, issuer: u8, token_exists: bool, when: &str) {
    let class = format!("0x{}", hex::encode(class_id(issuer)));
    let token = format!("0x{}", hex::encode(token_id(issuer)));
    let mut paths = vec![
        format!("/assets/objects/{class}"),
        format!("/assets/objects/{class}/items"),
        format!("/assets/objects/{class}/holders"),
        format!("/assets/objects/{class}/activities"),
    ];
    if token_exists {
        paths.extend([
            format!("/assets/objects/items/{token}"),
            format!("/assets/objects/items/{token}/activities"),
            format!("/assets/objects/items/{token}/protocol"),
            format!("/assets/objects/items/{token}/cell-versions"),
        ]);
    }
    // Re-sync round E, round 2, G1: each holder's cells and holdings. An
    // address's routes describe the CELL (live, its lock the owner) and take
    // from the id's row only what is the id's: the holder of the cell the
    // row was not last written from is answered too.
    for owner in TOKEN_HOLDERS {
        let address = lock_hash(owner);
        paths.extend([
            format!("/addresses/{address}/cells"),
            format!("/addresses/{address}/holdings"),
        ]);
    }
    let mut refused = Vec::new();
    for path in paths {
        let (status, json) = get_json(app, &path).await;
        if status != StatusCode::OK {
            refused.push(format!("{path}: {status} {json}"));
        }
    }
    assert!(refused.is_empty(), "{when}:\n{}", refused.join("\n"));
}

/// The locks of the two token cells of both routes.
const TOKEN_HOLDERS: [u8; 2] = [0x03, 0x04];

/// The live path writes the chain block by block; after each block the API
/// over the store answers the token's and the class's routes.
async fn assert_after_every_block(
    blocks: Vec<BlockResponseWithCycles>,
    issuer: u8,
    issued_at: usize,
) {
    let node = seed_ckb_chain(&blocks.iter().map(node_block).collect::<Vec<_>>());
    let (domain, append, _dirs) = stores();
    let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
    for (number, block) in blocks.iter().enumerate() {
        write_live_batch(&indexer, vec![block.clone()])
            .await
            .unwrap_or_else(|e| panic!("live block {number}: {e:#}"));
        if number == 0 {
            continue;
        }
        let app = create_router(test_config_with_ckb_db_path(
            domain.clone(),
            append.clone(),
            node.path.clone(),
            Some(node.cleanup.clone()),
        ))
        .await;
        assert_routes_answer(
            &app,
            issuer,
            number >= issued_at,
            &format!("live, block {number}"),
        )
        .await;
    }

    let (bulk_domain, bulk_append, _bulk_dirs) = stores();
    ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(
        &bulk_domain,
        &bulk_append,
        &blocks,
    )
    .unwrap_or_else(|e| panic!("bulk build: {e:#}"));
    let app = create_router(test_config_with_ckb_db_path(
        bulk_domain,
        bulk_append,
        node.path.clone(),
        Some(node.cleanup.clone()),
    ))
    .await;
    assert_routes_answer(&app, issuer, true, "the bulk sync, at the tip").await;
}

#[tokio::test]
async fn a_token_issued_twice_in_one_transaction_answers_after_every_block() {
    assert_after_every_block(route_a(), 0x71, 2).await;
}

#[tokio::test]
async fn a_token_issued_by_two_class_cells_answers_after_every_block() {
    assert_after_every_block(route_b(), 0x72, 3).await;
}

/// The two cells' versions: while both live, both are live versions of the
/// token; the row says live (the last creation's owner).
#[tokio::test]
async fn both_live_cells_of_one_token_id_are_its_versions() {
    let blocks = route_a();
    let node = seed_ckb_chain(&blocks.iter().map(node_block).collect::<Vec<_>>());
    let (domain, append, _dirs) = stores();
    let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
    write_live_batch(&indexer, blocks[..=2].to_vec())
        .await
        .unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        domain,
        append,
        node.path.clone(),
        Some(node.cleanup.clone()),
    ))
    .await;
    let token = format!("0x{}", hex::encode(token_id(0x71)));
    let (status, versions) = get_json(
        &app,
        &format!("/assets/objects/items/{token}/cell-versions"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{versions}");
    let live = versions
        .as_array()
        .or_else(|| versions["versions"].as_array())
        .or_else(|| versions["data"].as_array())
        .unwrap_or_else(|| panic!("versions: {versions}"))
        .iter()
        .filter(|version| version["isLive"] == true)
        .count();
    assert_eq!(live, 2, "{versions}");
}

/// Token `n` of issuer `issuer`'s class.
fn token_id_n(issuer: u8, n: u32) -> Vec<u8> {
    let mut id = class_id(issuer);
    id.extend_from_slice(&n.to_be_bytes());
    id
}

fn token_type_n(issuer: u8, n: u32, by_binary: bool) -> Script {
    Script {
        args: format!("0x{}", hex::encode(token_id_n(issuer, n))),
        ..token_type(issuer, by_binary)
    }
}

/// A transaction `make(salt)` builds whose hash `accept`s, the salt being the
/// capacity of its change output: the first salt from 1 that sorts as the
/// test needs, under tags `tag`, `tag + 1`, … (each attempt is finished
/// under its own tag; only the accepted one goes into a block).
fn sorting_tx(
    c: &mut Chain,
    tag: u16,
    accept: impl Fn(&[u8; 32]) -> bool,
    make: impl Fn(
        &Chain,
        u64,
    ) -> (
        Vec<ckbadger_indexer::rpc::CellInput>,
        Vec<(ckbadger_indexer::rpc::CellOutput, String)>,
    ),
) -> (u16, ckbadger_indexer::rpc::TransactionView) {
    for salt in 1..200u64 {
        let attempt = tag + salt as u16;
        let (inputs, outputs) = make(c, salt);
        let tx = c.tx(attempt, inputs, outputs);
        if accept(&c.tx_hash(attempt)) {
            return (attempt, tx);
        }
    }
    panic!("no salt below 200 sorts the transaction as asked")
}

/// One cell of the chains below: its out point and its lock's owner byte.
type Cell = ((u16, i16), u8);

/// H1's list chain, issuer 0x73 (the read of 2b5578f6, section 2):
/// 1 the class (0x0101); 2 T mints token 0 twice, under the `type` pair to
/// 0x03 (T:1) and under the binary by `data1` to 0x04 (T:2); 3 U mints token
/// 1 to 0x05, U's hash sorting BEFORE T's; 4 V mints token 2 to 0x06, V's
/// hash sorting AFTER T's; 5 T:1 spent; 6 T:2 spent; 7 U:1 spent; 8 V:1 spent.
/// Returns the blocks and each token's cells in creation order.
fn list_chain() -> (Vec<BlockResponseWithCycles>, Chain, [Vec<Cell>; 3]) {
    let issuer = 0x73;
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let f = |c: &Chain, index: u32| c.input(GENESIS_CELLBASE, index);
    let class = c.tx(
        0x0101,
        vec![f(&c, 0)],
        vec![
            typed(500, 0x02, class_type(issuer), &class_data(0)),
            plain(FUND - 501, 0x20),
        ],
    );
    let b1 = c.block(1, 0, vec![class]);
    let t = c.tx(
        0x0201,
        vec![c.input(0x0101, 0), f(&c, 1)],
        vec![
            typed(500, 0x02, class_type(issuer), &class_data(1)),
            typed(500, 0x03, token_type_n(issuer, 0, false), &token_data()),
            typed(500, 0x04, token_type_n(issuer, 0, true), &token_data()),
            plain(FUND - 1_501, 0x21),
        ],
    );
    let t_hash = c.tx_hash(0x0201);
    let b2 = c.block(2, 0, vec![t]);
    let (u_tag, u) = sorting_tx(
        &mut c,
        0x0300,
        |hash| hash < &t_hash,
        |c, salt| {
            (
                vec![c.input(0x0201, 0), f(c, 2)],
                vec![
                    typed(500, 0x02, class_type(issuer), &class_data(2)),
                    typed(500, 0x05, token_type_n(issuer, 1, false), &token_data()),
                    plain(FUND - 1_001 - salt, 0x22),
                ],
            )
        },
    );
    let b3 = c.block(3, 0, vec![u]);
    let (v_tag, v) = sorting_tx(
        &mut c,
        0x0400,
        |hash| hash > &t_hash,
        |c, salt| {
            (
                vec![c.input(u_tag, 0), f(c, 3)],
                vec![
                    typed(500, 0x02, class_type(issuer), &class_data(3)),
                    typed(500, 0x06, token_type_n(issuer, 2, false), &token_data()),
                    plain(FUND - 1_001 - salt, 0x23),
                ],
            )
        },
    );
    let b4 = c.block(4, 0, vec![v]);
    let mut blocks = vec![genesis, b1, b2, b3, b4];
    for (n, tag, spent, owner) in [
        (5u64, 0x0501u16, (0x0201u16, 1u32), 0x03u8),
        (6, 0x0601, (0x0201, 2), 0x04),
        (7, 0x0701, (u_tag, 1), 0x05),
        (8, 0x0801, (v_tag, 1), 0x06),
    ] {
        let input = c.input(spent.0, spent.1);
        let spend = c.tx(tag, vec![input], vec![plain(499, owner)]);
        blocks.push(c.block(n, 0, vec![spend]));
    }
    let cells = [
        vec![((0x0201, 1), 0x03), ((0x0201, 2), 0x04)],
        vec![((u_tag, 1), 0x05)],
        vec![((v_tag, 1), 0x06)],
    ];
    (blocks, c, cells)
}

/// H1's detail chain, issuer 0x74 (route (b), the read's section 1): two
/// class cells of one class id (blocks 1, 2); 3 P issues token 0 to 0x03
/// from the first; 4 Q issues token 0 to 0x04 from the second; 5 P:1 spent;
/// 6 Q:1 spent. `q_first`: Q's hash sorts before P's (key order and creation
/// order agree on which comes last: the first in key order is the last
/// created); else after (the first in key order is the one created FIRST,
/// the cell the read of 2b5578f6 stated beside the last one's owner). The
/// order is made by Q's change capacity ([`sorting_tx`]).
fn detail_chain(q_first: bool) -> (Vec<BlockResponseWithCycles>, Chain, [Vec<Cell>; 1]) {
    let issuer = 0x74;
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let f = |c: &Chain, index: u32| c.input(GENESIS_CELLBASE, index);
    let mut blocks = vec![genesis];
    for (n, tag) in [(1u64, 0x0101u16), (2, 0x0201)] {
        let class = c.tx(
            tag,
            vec![f(&c, n as u32 - 1)],
            vec![
                typed(500, 0x02, class_type(issuer), &class_data(0)),
                plain(FUND - 501, 0x20),
            ],
        );
        blocks.push(c.block(n, 0, vec![class]));
    }
    let p = c.tx(
        0x0301,
        vec![c.input(0x0101, 0), f(&c, 2)],
        vec![
            typed(500, 0x02, class_type(issuer), &class_data(1)),
            typed(500, 0x03, token_type_n(issuer, 0, false), &token_data()),
            plain(FUND - 501, 0x22),
        ],
    );
    let p_hash = c.tx_hash(0x0301);
    blocks.push(c.block(3, 0, vec![p]));
    let (q_tag, q) = sorting_tx(
        &mut c,
        0x0400,
        |hash| (hash < &p_hash) == q_first,
        |c, salt| {
            (
                vec![c.input(0x0201, 0), f(c, 3)],
                vec![
                    typed(500, 0x02, class_type(issuer), &class_data(1)),
                    typed(500, 0x04, token_type_n(issuer, 0, false), &token_data()),
                    plain(FUND - 501 - salt, 0x23),
                ],
            )
        },
    );
    blocks.push(c.block(4, 0, vec![q]));
    for (n, tag, spent, owner) in [
        (5u64, 0x0501u16, (0x0301u16, 1u32), 0x03u8),
        (6, 0x0601, (q_tag, 1), 0x04),
    ] {
        let input = c.input(spent.0, spent.1);
        let spend = c.tx(tag, vec![input], vec![plain(499, owner)]);
        blocks.push(c.block(n, 0, vec![spend]));
    }
    (blocks, c, [vec![((0x0301, 1), 0x03), ((q_tag, 1), 0x04)]])
}

/// The block that creates `cell`, up to `block`.
fn created_in(
    blocks: &[BlockResponseWithCycles],
    chain: &Chain,
    cell: (u16, i16),
    block: usize,
) -> Option<usize> {
    let tx = hex32(chain.tx_hash(cell.0));
    blocks[..=block]
        .iter()
        .position(|b| b.block.transactions.iter().any(|t| t.hash == tx))
}

/// The block that spends `cell`, up to `block`.
fn spent_in(
    blocks: &[BlockResponseWithCycles],
    chain: &Chain,
    cell: (u16, i16),
    block: usize,
) -> Option<usize> {
    let tx = hex32(chain.tx_hash(cell.0));
    blocks[..=block].iter().position(|b| {
        b.block.transactions.iter().any(|t| {
            t.inputs.iter().any(|input| {
                input.previous_output.tx_hash == tx
                    && input.previous_output.index == format!("0x{:x}", cell.1)
            })
        })
    })
}

/// What the class's item list and the token's detail state of each token at
/// `block`: a live token's cell is its LAST created live cell, and the owner
/// beside it is that cell's lock (re-sync round E, round 3, H1).
async fn assert_one_cell_and_its_owner(
    app: &axum::Router,
    issuer: u8,
    blocks: &[BlockResponseWithCycles],
    chain: &Chain,
    cells: &[Vec<Cell>],
    block: usize,
    when: &str,
) -> Vec<String> {
    let mut wrong = Vec::new();
    let class = format!("0x{}", hex::encode(class_id(issuer)));
    let path = format!("/assets/objects/{class}/items?limit=50");
    let (status, list) = get_json(app, &path).await;
    if status != StatusCode::OK {
        wrong.push(format!("{when}: {path}: {status} {list}"));
    }
    for (n, token_cells) in cells.iter().enumerate() {
        let id = format!("0x{}", hex::encode(token_id_n(issuer, n as u32)));
        // The id's one row is its last event's (round C, R1): live iff its
        // last event is a creation, and then the cell is the last created
        // one (each block of the chains holds one transaction).
        let Some(last) = token_cells
            .iter()
            .rev()
            .find(|(cell, _)| created_in(blocks, chain, *cell, block).is_some())
        else {
            continue;
        };
        let last_created = created_in(blocks, chain, last.0, block);
        let last_spent = token_cells
            .iter()
            .filter_map(|(cell, _)| spent_in(blocks, chain, *cell, block))
            .max();
        // A transaction spends before it creates: a cell spent and the id
        // re-created in one transaction (a transfer) leaves the row live.
        let expected = (last_spent.map(|b| (b, 0)) < last_created.map(|b| (b, 1))).then(|| {
            (
                serde_json::json!(hex32(chain.tx_hash(last.0 .0))),
                serde_json::json!(last.0 .1),
                serde_json::json!(lock_hash(last.1)),
            )
        });
        let detail_path = format!("/assets/objects/items/{id}");
        let (status, detail) = get_json(app, &detail_path).await;
        if status != StatusCode::OK {
            wrong.push(format!("{when}: {detail_path}: {status} {detail}"));
            continue;
        }
        let stated = |v: &serde_json::Value| {
            (v["isLive"] == true).then(|| {
                (
                    v["txHash"].clone(),
                    v["outputIndex"].clone(),
                    v["ownerLockHash"].clone(),
                )
            })
        };
        if stated(&detail) != expected {
            wrong.push(format!(
                "{when}: token {n}'s detail states {:?}, not {expected:?}",
                stated(&detail)
            ));
        }
        let row = list["data"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["nftId"] == id));
        if status == StatusCode::OK && row.map(stated) != Some(expected.clone()) {
            wrong.push(format!(
                "{when}: token {n}'s list row states {:?}, not {expected:?}",
                row.map(stated)
            ));
        }
    }
    wrong
}

/// `blocks` written by the live path a block a batch and by the bulk sync to
/// each block, the API over each store after each block.
async fn assert_one_cell_at_every_block(
    issuer: u8,
    (blocks, chain, cells): (Vec<BlockResponseWithCycles>, Chain, Vec<Vec<Cell>>),
    name: &str,
) -> Vec<String> {
    let node = seed_ckb_chain(&blocks.iter().map(node_block).collect::<Vec<_>>());
    let mut wrong = Vec::new();
    let (domain, append, _dirs) = stores();
    let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
    for (number, block) in blocks.iter().enumerate() {
        write_live_batch(&indexer, vec![block.clone()])
            .await
            .unwrap_or_else(|e| panic!("{name}: live block {number}: {e:#}"));
        if number == 0 {
            continue;
        }
        let app = create_router(test_config_with_ckb_db_path(
            domain.clone(),
            append.clone(),
            node.path.clone(),
            Some(node.cleanup.clone()),
        ))
        .await;
        wrong.extend(
            assert_one_cell_and_its_owner(
                &app,
                issuer,
                &blocks,
                &chain,
                &cells,
                number,
                &format!("{name}, live, block {number}"),
            )
            .await,
        );
    }
    for number in 1..blocks.len() {
        let (bulk_domain, bulk_append, _bulk_dirs) = stores();
        ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(
            &bulk_domain,
            &bulk_append,
            &blocks[..=number],
        )
        .unwrap_or_else(|e| panic!("{name}: bulk build to {number}: {e:#}"));
        let app = create_router(test_config_with_ckb_db_path(
            bulk_domain,
            bulk_append,
            node.path.clone(),
            Some(node.cleanup.clone()),
        ))
        .await;
        wrong.extend(
            assert_one_cell_and_its_owner(
                &app,
                issuer,
                &blocks,
                &chain,
                &cells,
                number,
                &format!("{name}, bulk to {number}"),
            )
            .await,
        );
    }
    wrong
}

/// Re-sync round E, round 3, H1: of an m-NFT token id's live out points the
/// read answers the one created last (block, transaction index, output
/// index), with no refusal at a second live out point and no stop before the
/// kind's end, so the class's item list answers at every block and the
/// token's detail and its list row state one cell, the one the row's owner
/// owns. Over the live path and the bulk sync, at every block: the list
/// chain (T, U sorting before it, V after it) and the detail chain in both
/// key orders.
#[tokio::test]
async fn a_token_ids_live_out_point_is_its_last_created_cell_at_every_block() {
    let (blocks, chain, cells) = list_chain();
    let mut wrong =
        assert_one_cell_at_every_block(0x73, (blocks, chain, cells.to_vec()), "the list chain")
            .await;
    for q_first in [false, true] {
        let (blocks, chain, cells) = detail_chain(q_first);
        wrong.extend(
            assert_one_cell_at_every_block(
                0x74,
                (blocks, chain, cells.to_vec()),
                &format!("the detail chain (Q's hash first: {q_first})"),
            )
            .await,
        );
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---------------------------------------------------------------------------
// Re-sync round E, round 4, J1: the route sweep over R1's chains
// ---------------------------------------------------------------------------

/// What a swept route's path parameter is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Swept {
    /// `{object_id}`: the m-NFT token's id.
    Token,
    /// `{collection_id}` of `/assets/objects`: the class's id.
    Class,
    /// `{addr}`: a holder's lock hash.
    Address,
    /// `{lock_hash}`: a holder's lock hash.
    LockHash,
    /// `{hash}`: a transaction of the chain.
    Transaction,
    /// `{tx_hash}/{output_index}`: an output of the chain.
    Cell,
}

/// Every GET route of the router whose path takes a token's or a class's
/// id, a holder's address or lock hash, a transaction's hash or a cell's out
/// point, each with what it takes. Held complete against the routes the
/// router declares (`every_route_with_a_swept_parameter_is_in_the_sweep`).
const SWEPT_ROUTES: &[(&str, Swept)] = &[
    ("/assets/objects/items/{object_id}", Swept::Token),
    ("/assets/objects/items/{object_id}/activities", Swept::Token),
    (
        "/assets/objects/items/{object_id}/activity-feed",
        Swept::Token,
    ),
    (
        "/assets/objects/items/{object_id}/cell-versions",
        Swept::Token,
    ),
    ("/assets/objects/items/{object_id}/protocol", Swept::Token),
    (
        "/assets/objects/items/{object_id}/transactions",
        Swept::Token,
    ),
    ("/assets/objects/{collection_id}", Swept::Class),
    ("/assets/objects/{collection_id}/activities", Swept::Class),
    (
        "/assets/objects/{collection_id}/activity-feed",
        Swept::Class,
    ),
    (
        "/assets/objects/{collection_id}/charts/capacity-history",
        Swept::Class,
    ),
    ("/assets/objects/{collection_id}/holders", Swept::Class),
    ("/assets/objects/{collection_id}/insights", Swept::Class),
    ("/assets/objects/{collection_id}/items", Swept::Class),
    ("/assets/objects/{collection_id}/transactions", Swept::Class),
    ("/addresses/{addr}", Swept::Address),
    ("/addresses/{addr}/activities", Swept::Address),
    ("/addresses/{addr}/cells", Swept::Address),
    ("/addresses/{addr}/dotcell-names", Swept::Address),
    ("/addresses/{addr}/fiber/channels", Swept::Address),
    ("/addresses/{addr}/holdings", Swept::Address),
    ("/addresses/{addr}/tokens", Swept::Address),
    ("/addresses/{addr}/transactions", Swept::Address),
    ("/dao/deposits/{lock_hash}", Swept::LockHash),
    ("/dao/summary/{lock_hash}", Swept::LockHash),
    ("/spore/owner/{lock_hash}", Swept::LockHash),
    ("/transactions/{hash}", Swept::Transaction),
    ("/transactions/{hash}/activity", Swept::Transaction),
    ("/transactions/{hash}/cell-deps", Swept::Transaction),
    ("/transactions/{hash}/cycles", Swept::Transaction),
    ("/transactions/{hash}/detail", Swept::Transaction),
    ("/transactions/{hash}/lifecycle", Swept::Transaction),
    ("/graph/transaction/{hash}", Swept::Transaction),
    ("/cells/{tx_hash}/{output_index}", Swept::Cell),
    ("/graph/cell/{tx_hash}/{output_index}", Swept::Cell),
];

/// Routes with a swept parameter's name that the sweep does not ask, and why.
const NOT_SWEPT: &[(&str, &str)] = &[
    (
        "/assets/identities/{collection_id}",
        "an identity collection, no m-NFT",
    ),
    (
        "/assets/identities/{collection_id}/activities",
        "an identity collection, no m-NFT",
    ),
    (
        "/assets/identities/{collection_id}/activity-feed",
        "an identity collection, no m-NFT",
    ),
    (
        "/assets/identities/{collection_id}/holders",
        "an identity collection, no m-NFT",
    ),
    (
        "/assets/identities/{collection_id}/items",
        "an identity collection, no m-NFT",
    ),
    (
        "/assets/identities/{collection_id}/transactions",
        "an identity collection, no m-NFT",
    ),
    (
        "/spore/objects/{spore_id}/media/{hash}",
        "a Spore's media hash",
    ),
    (
        "/transactions/{hash}/calculate-cycles",
        "POST: asks the indexer, writes",
    ),
];

/// The router's routes: every path a `.route("…", …)` in `src/routes`
/// declares (the router is built from these declarations alone).
fn declared_routes() -> std::collections::BTreeSet<String> {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    walk(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/routes"),
        &mut files,
    );
    let mut routes = std::collections::BTreeSet::new();
    for file in files {
        let source = std::fs::read_to_string(&file).unwrap();
        let mut rest = source.as_str();
        while let Some(at) = rest.find(".route(") {
            rest = &rest[at + ".route(".len()..];
            let trimmed = rest.trim_start();
            if let Some(quoted) = trimmed.strip_prefix('"') {
                let end = quoted.find('"').unwrap();
                routes.insert(quoted[..end].to_string());
            }
        }
    }
    routes
}

/// The sweep's table is the router's: every declared route with one of the
/// swept parameters is swept or named with why it is not.
#[test]
fn every_route_with_a_swept_parameter_is_in_the_sweep() {
    let declared = declared_routes();
    let params = [
        "{object_id}",
        "{collection_id}",
        "{addr}",
        "{lock_hash}",
        "{hash}",
        "{tx_hash}",
    ];
    let mut missing = Vec::new();
    for route in &declared {
        if params.iter().any(|param| route.contains(param))
            && !SWEPT_ROUTES.iter().any(|(swept, _)| swept == route)
            && !NOT_SWEPT.iter().any(|(not, _)| not == route)
        {
            missing.push(route.clone());
        }
    }
    for route in SWEPT_ROUTES
        .iter()
        .map(|(route, _)| route)
        .chain(NOT_SWEPT.iter().map(|(route, _)| route))
    {
        assert!(declared.contains(*route), "{route} is no declared route");
    }
    assert!(missing.is_empty(), "routes not in the sweep: {missing:?}");
}

/// One step of a sweep chain, a block of its own.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// The token cells (by creation order) spent together, each to a plain
    /// cell of its owner.
    Spend(&'static [usize]),
    /// A token cell spent and the token re-created under the same pair in
    /// one transaction, owned by the given lock.
    Transfer(usize, u8),
    /// Route (b): the class cell (0 or 1) spent to a plain cell.
    SpendClass(usize),
    /// Route (b): one transaction spends both class cells and re-creates
    /// them, and issues the token again (to 0x05).
    TouchBothClasses,
}

/// A chain of the sweep and what it made.
struct SweepChain {
    blocks: Vec<BlockResponseWithCycles>,
    chain: Chain,
    /// The token's cells in creation order, each with its owner.
    token: Vec<Cell>,
    /// The tags of every transaction in the blocks, by block.
    txs: Vec<(usize, u16)>,
    /// Every output of every transaction of the blocks.
    outputs: Vec<(u16, u32)>,
    owners: Vec<u8>,
}

/// R1's routes with the token's two cells owned by `owners`, then `steps`.
/// Route (a), issuer 0x75: one transaction issues token 0 under the `type`
/// pair and under the binary by `data1`. Route (b), issuer 0x76: two class
/// cells of one id each issue token 0.
fn sweep_chain(route_b: bool, owners: [u8; 2], steps: &[Step]) -> SweepChain {
    let issuer = if route_b { 0x76 } else { 0x75 };
    let mut c = Chain::default();
    let mut blocks = vec![c.block(0, 0, vec![])];
    let mut txs = Vec::new();
    let mut outputs = Vec::new();
    let mut funding = 0u32;
    let mut next_tag = 0x0101u16;
    let push = |c: &mut Chain,
                blocks: &mut Vec<BlockResponseWithCycles>,
                txs: &mut Vec<(usize, u16)>,
                outputs: &mut Vec<(u16, u32)>,
                tag: u16,
                tx: ckbadger_indexer::rpc::TransactionView| {
        let n = blocks.len();
        for index in 0..tx.outputs.len() {
            outputs.push((tag, index as u32));
        }
        txs.push((n, tag));
        blocks.push(c.block(n as u64, 0, vec![tx]));
    };
    // (tag, index, by_binary, owner) of each token cell; class cells (tag, index).
    let mut token: Vec<((u16, i16), u8, bool)> = Vec::new();
    let mut classes: Vec<(u16, u32)> = Vec::new();
    let mut tag = || {
        let t = next_tag;
        next_tag += 0x0100;
        t
    };
    if route_b {
        for _ in 0..2 {
            let t = tag();
            let f = c.input(GENESIS_CELLBASE, funding);
            funding += 1;
            let tx = c.tx(
                t,
                vec![f],
                vec![
                    typed(500, 0x02, class_type(issuer), &class_data(0)),
                    plain(FUND - 501, 0x20),
                ],
            );
            push(&mut c, &mut blocks, &mut txs, &mut outputs, t, tx);
            classes.push((t, 0));
        }
        for (which, owner) in owners.iter().enumerate() {
            let t = tag();
            let class_in = c.input(classes[which].0, classes[which].1);
            let f = c.input(GENESIS_CELLBASE, funding);
            funding += 1;
            let tx = c.tx(
                t,
                vec![class_in, f],
                vec![
                    typed(500, 0x02, class_type(issuer), &class_data(1)),
                    typed(500, *owner, token_type(issuer, false), &token_data()),
                    plain(FUND - 501, 0x22),
                ],
            );
            push(&mut c, &mut blocks, &mut txs, &mut outputs, t, tx);
            classes[which] = (t, 0);
            token.push(((t, 1), *owner, false));
        }
    } else {
        let t = tag();
        let f = c.input(GENESIS_CELLBASE, funding);
        funding += 1;
        let tx = c.tx(
            t,
            vec![f],
            vec![
                typed(500, 0x02, class_type(issuer), &class_data(0)),
                plain(FUND - 501, 0x20),
            ],
        );
        push(&mut c, &mut blocks, &mut txs, &mut outputs, t, tx);
        let class_tag = t;
        let t = tag();
        let class_in = c.input(class_tag, 0);
        let f = c.input(GENESIS_CELLBASE, funding);
        let tx = c.tx(
            t,
            vec![class_in, f],
            vec![
                typed(500, 0x02, class_type(issuer), &class_data(1)),
                typed(500, owners[0], token_type(issuer, false), &token_data()),
                typed(500, owners[1], token_type(issuer, true), &token_data()),
                plain(FUND - 1_501, 0x21),
            ],
        );
        push(&mut c, &mut blocks, &mut txs, &mut outputs, t, tx);
        token.push(((t, 1), owners[0], false));
        token.push(((t, 2), owners[1], true));
    }
    let mut all_owners: Vec<u8> = owners.to_vec();
    for step in steps {
        let t = tag();
        let tx = match *step {
            Step::Spend(cells) => {
                let inputs = cells
                    .iter()
                    .map(|i| c.input(token[*i].0 .0, token[*i].0 .1 as u32))
                    .collect();
                let outs = cells.iter().map(|i| plain(499, token[*i].1)).collect();
                c.tx(t, inputs, outs)
            }
            Step::Transfer(i, owner) => {
                let input = c.input(token[i].0 .0, token[i].0 .1 as u32);
                let by_binary = token[i].2;
                let tx = c.tx(
                    t,
                    vec![input],
                    vec![typed(
                        499,
                        owner,
                        token_type(issuer, by_binary),
                        &token_data(),
                    )],
                );
                token.push(((t, 0), owner, by_binary));
                if !all_owners.contains(&owner) {
                    all_owners.push(owner);
                }
                tx
            }
            Step::SpendClass(which) => {
                let input = c.input(classes[which].0, classes[which].1);
                c.tx(t, vec![input], vec![plain(499, 0x02)])
            }
            Step::TouchBothClasses => {
                // Re-sync round E, round 6, L2: it also issues the token
                // again (to 0x05), so a mint row of the token's feeds stands
                // beside two class outputs of the id.
                let inputs = classes
                    .iter()
                    .map(|(tag, index)| c.input(*tag, *index))
                    .collect();
                let tx = c.tx(
                    t,
                    inputs,
                    vec![
                        typed(330, 0x02, class_type(issuer), &class_data(1)),
                        typed(330, 0x02, class_type(issuer), &class_data(1)),
                        typed(330, 0x05, token_type(issuer, false), &token_data()),
                    ],
                );
                classes = vec![(t, 0), (t, 1)];
                token.push(((t, 2), 0x05, false));
                if !all_owners.contains(&0x05) {
                    all_owners.push(0x05);
                }
                tx
            }
        };
        push(&mut c, &mut blocks, &mut txs, &mut outputs, t, tx);
    }
    SweepChain {
        blocks,
        chain: c,
        token: token
            .iter()
            .map(|(cell, owner, _)| (*cell, *owner))
            .collect(),
        txs,
        outputs,
        owners: all_owners,
    }
}

/// Every swept route of `sweep` at `block` answers 200; the token's routes
/// 404 before its first cell (route (b)'s first two blocks). The token's
/// detail and its class's list row name ONE cell, the last created, and its
/// lock is the owner each states (`assert_one_cell_and_its_owner`).
async fn sweep_routes(
    app: &axum::Router,
    issuer: u8,
    sweep: &SweepChain,
    block: usize,
    when: &str,
) -> Vec<String> {
    let mut wrong = Vec::new();
    let token_exists = sweep
        .token
        .iter()
        .any(|(cell, _)| created_in(&sweep.blocks, &sweep.chain, *cell, block).is_some());
    let token = format!("0x{}", hex::encode(token_id_n(issuer, 0)));
    let class = format!("0x{}", hex::encode(class_id(issuer)));
    for (route, swept) in SWEPT_ROUTES {
        let values: Vec<String> = match swept {
            Swept::Token => vec![route.replace("{object_id}", &token)],
            Swept::Class => vec![route.replace("{collection_id}", &class)],
            Swept::Address => sweep
                .owners
                .iter()
                .map(|owner| route.replace("{addr}", &lock_hash(*owner)))
                .collect(),
            Swept::LockHash => sweep
                .owners
                .iter()
                .map(|owner| route.replace("{lock_hash}", &lock_hash(*owner)))
                .collect(),
            Swept::Transaction => sweep
                .txs
                .iter()
                .filter(|(n, _)| *n <= block)
                .map(|(_, tag)| route.replace("{hash}", &hex32(sweep.chain.tx_hash(*tag))))
                .collect(),
            Swept::Cell => sweep
                .outputs
                .iter()
                .filter(|(tag, _)| sweep.txs.iter().any(|(n, t)| t == tag && *n <= block))
                .map(|(tag, index)| {
                    route
                        .replace("{tx_hash}", &hex32(sweep.chain.tx_hash(*tag)))
                        .replace("{output_index}", &index.to_string())
                })
                .collect(),
        };
        for path in values {
            let expected = if *swept == Swept::Token && !token_exists {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::OK
            };
            let (status, body) = get_json(app, &path).await;
            if status != expected {
                wrong.push(format!(
                    "{when}: {path}: {status}, not {expected}: {}",
                    body.to_string().chars().take(300).collect::<String>()
                ));
            }
        }
    }
    wrong.extend(
        assert_one_cell_and_its_owner(
            app,
            issuer,
            &sweep.blocks,
            &sweep.chain,
            std::slice::from_ref(&sweep.token),
            block,
            when,
        )
        .await,
    );
    // Each holder's holdings: its live cells of the token, each counted in
    // `classes.object.cellCount`, the token once in `holdings.object`.
    for owner in &sweep.owners {
        let live_cells = sweep
            .token
            .iter()
            .filter(|(cell, holder)| {
                holder == owner
                    && created_in(&sweep.blocks, &sweep.chain, *cell, block).is_some()
                    && spent_in(&sweep.blocks, &sweep.chain, *cell, block).is_none()
            })
            .count() as i64;
        let path = format!("/addresses/{}/holdings", lock_hash(*owner));
        let (status, body) = get_json(app, &path).await;
        if status == StatusCode::OK {
            // Re-sync round E, round 6, L1: one answer counts items one way:
            // `holdings.object` = the sum of `objectComposition` = the sum of
            // the object groups' `itemCount` = the sum of each group's
            // `compositionCounts`.
            let sum = |value: &serde_json::Value| -> i64 {
                value
                    .as_object()
                    .map(|counts| counts.values().filter_map(|v| v.as_i64()).sum())
                    .unwrap_or(0)
            };
            let groups = body["objectCollections"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let counts = (
                body["holdings"]["object"].as_i64().unwrap_or(-1),
                sum(&body["objectComposition"]),
                groups
                    .iter()
                    .filter_map(|g| g["itemCount"].as_i64())
                    .sum::<i64>(),
                groups
                    .iter()
                    .map(|g| sum(&g["compositionCounts"]))
                    .sum::<i64>(),
            );
            if !(counts.0 == counts.1 && counts.1 == counts.2 && counts.2 == counts.3) {
                wrong.push(format!(
                    "{when}: {path}: (holdings.object, objectComposition, itemCount, compositionCounts) {counts:?}"
                ));
            }
            let stated = (
                body["holdings"]["object"].as_i64(),
                body["classes"]["object"]["cellCount"].as_i64(),
            );
            if stated != (Some(live_cells.min(1)), Some(live_cells)) {
                wrong.push(format!(
                    "{when}: {path}: (items, cells) {stated:?}, not ({}, {live_cells})",
                    live_cells.min(1)
                ));
            }
        }
    }
    // The token's feeds: a transaction that created cells of the id names
    // ONE created cell, the one created last (the highest output index of
    // the transaction).
    if token_exists {
        for feed in ["activity-feed", "transactions"] {
            let path = format!("/assets/objects/items/{token}/{feed}?limit=50");
            let (_, page) = get_json(app, &path).await;
            for row in page["data"].as_array().into_iter().flatten() {
                let hash = row["txHash"]
                    .as_str()
                    .or(row["hash"].as_str())
                    .unwrap_or_default();
                let last = sweep
                    .token
                    .iter()
                    .filter(|((tag, _), _)| hex32(sweep.chain.tx_hash(*tag)) == hash)
                    .map(|((_, index), _)| *index)
                    .max();
                let named = row["itemContext"]["createdCell"]["outputIndex"].as_i64();
                if named != last.map(i64::from) {
                    wrong.push(format!(
                        "{when}: {path}: the row of {hash} names created output {named:?}, not {last:?}"
                    ));
                }
            }
        }
    }
    wrong
}

/// The sweep over the live path a block a batch (after every block) and the
/// bulk sync (at the tip).
async fn sweep_every_block(
    route_b: bool,
    owners: [u8; 2],
    steps: &[Step],
    name: &str,
) -> Vec<String> {
    let issuer = if route_b { 0x76 } else { 0x75 };
    let sweep = sweep_chain(route_b, owners, steps);
    let node = seed_ckb_chain(&sweep.blocks.iter().map(node_block).collect::<Vec<_>>());
    let mut wrong = Vec::new();
    let (domain, append, _dirs) = stores();
    let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
    for (number, block) in sweep.blocks.iter().enumerate() {
        write_live_batch(&indexer, vec![block.clone()])
            .await
            .unwrap_or_else(|e| panic!("{name}: live block {number}: {e:#}"));
        if number == 0 {
            continue;
        }
        let app = create_router(test_config_with_ckb_db_path(
            domain.clone(),
            append.clone(),
            node.path.clone(),
            Some(node.cleanup.clone()),
        ))
        .await;
        wrong.extend(
            sweep_routes(
                &app,
                issuer,
                &sweep,
                number,
                &format!("{name}, live, block {number}"),
            )
            .await,
        );
    }
    let (bulk_domain, bulk_append, _bulk_dirs) = stores();
    ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(
        &bulk_domain,
        &bulk_append,
        &sweep.blocks,
    )
    .unwrap_or_else(|e| panic!("{name}: bulk build: {e:#}"));
    let app = create_router(test_config_with_ckb_db_path(
        bulk_domain,
        bulk_append,
        node.path.clone(),
        Some(node.cleanup.clone()),
    ))
    .await;
    let tip = sweep.blocks.len() - 1;
    wrong.extend(sweep_routes(&app, issuer, &sweep, tip, &format!("{name}, bulk, tip")).await);
    wrong
}

/// Re-sync round E, round 4, J1 (rule M): every GET route of the router that
/// takes the token's id, the class's id, a holder's address or lock hash, a
/// transaction's hash or a cell's out point of the chain answers 200 (the
/// token's routes 404 before its first cell), on R1's two routes and five
/// chain shapes, over the live path after every block and the bulk sync at
/// the tip; the token's detail and its row in the class's list name ONE
/// cell, the last created, beside its lock as the owner.
#[tokio::test]
async fn every_route_answers_on_the_chains_of_one_token_id_with_several_cells() {
    let mut wrong = Vec::new();
    for route_b in [false, true] {
        let r = if route_b { "route (b)" } else { "route (a)" };
        for (shape, owners, steps) in [
            (
                "two holders, each spent",
                [0x03u8, 0x04],
                &[Step::Spend(&[0]), Step::Spend(&[1])][..],
            ),
            (
                "one lock, then one spent",
                [0x03, 0x03],
                &[Step::Spend(&[0])][..],
            ),
            (
                "both spent in one transaction, two owners",
                [0x03, 0x04],
                &[Step::Spend(&[0, 1])][..],
            ),
            (
                "both spent in one transaction, one owner",
                [0x03, 0x03],
                &[Step::Spend(&[0, 1])][..],
            ),
            (
                "one transferred while the other lives",
                [0x03, 0x04],
                &[Step::Transfer(0, 0x05)][..],
            ),
        ] {
            wrong.extend(sweep_every_block(route_b, owners, steps, &format!("{r}, {shape}")).await);
        }
    }
    for (shape, steps) in [
        (
            "both class cells live, then one spent",
            &[Step::SpendClass(0)][..],
        ),
        (
            "a transaction touches both class cells",
            &[Step::TouchBothClasses][..],
        ),
    ] {
        wrong.extend(
            sweep_every_block(true, [0x03, 0x04], steps, &format!("route (b), {shape}")).await,
        );
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// The token page's states on R1's chains (re-sync round E, round 6, L3), by
/// name: (route (a)'s steps from `TOKEN_HOLDERS`, the block).
const PAGE_STATES: &[(&str, &[Step], usize)] = &[
    ("both-live", &[Step::Spend(&[0]), Step::Spend(&[1])], 2),
    ("one-spent-row-live", &[Step::Transfer(0, 0x05)], 3),
    (
        "one-spent-row-not-live",
        &[Step::Spend(&[0]), Step::Spend(&[1])],
        3,
    ),
    ("both-spent", &[Step::Spend(&[0]), Step::Spend(&[1])], 4),
];

/// The frontend's fixtures of the token page are the API's answers: for each
/// state, `{detail, protocol, collection}` as the API answers them over the
/// live path at that block. With `CKBADGER_MNFT_PAGE_FIXTURE_DIR` set the test
/// writes them there; otherwise it fails on a difference from the files in
/// `frontend/__tests__/fixtures/mnft-two-cells/`.
#[tokio::test]
async fn the_token_pages_fixtures_are_the_apis_answers() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../frontend/__tests__/fixtures/mnft-two-cells");
    let write = std::env::var("CKBADGER_MNFT_PAGE_FIXTURE_DIR").ok();
    let mut wrong = Vec::new();
    for (name, steps, block) in PAGE_STATES {
        let issuer = 0x75;
        let sweep = sweep_chain(false, TOKEN_HOLDERS, steps);
        let node = seed_ckb_chain(&sweep.blocks.iter().map(node_block).collect::<Vec<_>>());
        let (domain, append, _dirs) = stores();
        let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
        for b in &sweep.blocks[..=*block] {
            write_live_batch(&indexer, vec![b.clone()]).await.unwrap();
        }
        let app = create_router(test_config_with_ckb_db_path(
            domain.clone(),
            append.clone(),
            node.path.clone(),
            Some(node.cleanup.clone()),
        ))
        .await;
        let token = format!("0x{}", hex::encode(token_id_n(issuer, 0)));
        let class = format!("0x{}", hex::encode(class_id(issuer)));
        let mut answer = serde_json::Map::new();
        for (key, path) in [
            ("detail", format!("/assets/objects/items/{token}")),
            (
                "protocol",
                format!("/assets/objects/items/{token}/protocol"),
            ),
            ("collection", format!("/assets/objects/{class}")),
        ] {
            let (status, body) = get_json(&app, &path).await;
            assert_eq!(status, StatusCode::OK, "{name}: {path}: {body}");
            answer.insert(key.to_string(), body);
        }
        let answer = serde_json::Value::Object(answer);
        let file = format!("{name}.json");
        match &write {
            Some(out) => {
                std::fs::create_dir_all(out).unwrap();
                std::fs::write(
                    std::path::Path::new(out).join(&file),
                    serde_json::to_string_pretty(&answer).unwrap() + "\n",
                )
                .unwrap();
            }
            None => {
                let held: serde_json::Value = serde_json::from_str(
                    &std::fs::read_to_string(dir.join(&file))
                        .unwrap_or_else(|e| panic!("{file}: {e}")),
                )
                .unwrap();
                if held != answer {
                    wrong.push(format!("{file} is not the API's answer"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
