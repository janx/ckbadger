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
    /// No parameter: a list or a count over the whole chain, which holds the
    /// token's rows or counts it (re-sync round E, round 6, L4).
    Plain,
    /// `{id}` of `/blocks`: each block of the chain by its number.
    Block,
    /// `/search?q=`: the token's id and the class's id.
    Search,
}

/// The routes the sweep asks, each with what it takes: every route whose
/// path takes a token's or a class's id, a holder's address or lock hash, a
/// transaction's hash or a cell's out point, and the routes with no such
/// parameter whose answer can hold the token's rows or count it (`Plain`,
/// `Block`, `Search`; round 6, L4). With `NOT_SWEPT`, a partition of the
/// routes the router declares (`every_declared_route_is_in_the_sweep_or_named_with_why_not`).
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
    ("/activities", Swept::Plain),
    ("/activities/latest", Swept::Plain),
    ("/assets", Swept::Plain),
    ("/assets/summary", Swept::Plain),
    ("/transactions", Swept::Plain),
    ("/blocks", Swept::Plain),
    ("/statistics/asset-ecosystem", Swept::Plain),
    ("/cells/live-summary", Swept::Plain),
    ("/blocks/{id}", Swept::Block),
    ("/search", Swept::Search),
];

// Why a route is not swept (re-sync round E, round 6, L4): each reason says
// what the route answers and why no m-NFT token id with several cells reaches
// it, or what it takes that the sweep's chains do not make.
const IDENTITY: &str =
    "an identity's route (did:ckb, .bit, .bit Cell, .cell): no m-NFT id reaches it";
const SPORE: &str = "a Spore's or a Cluster's route: no m-NFT id reaches it";
const UDT: &str = "a UDT's route: an m-NFT cell is no token cell";
const CHART: &str =
    "a chart: figures by day (or by asset or script) the indexer derives, no item row";
const DAO: &str = "the Nervos DAO's figures and deposits: no item row";
const NETWORK: &str = "the network store's p2p observations: no chain row";
const FIBER: &str = "Fiber channels and their network: no m-NFT row";
const FORK: &str = "a fork's or a hard fork's record: no item row";
const POOL: &str = "the node's pool or the pipeline to it, read by RPC: no committed item row";
const SCRIPT: &str = "a script's deployments, code cells or usage figures: by script, no item row";
const STATS: &str =
    "a chain-wide total, a recent-block list or activity counts: counts, no item row";
const VERIFY: &str = "the verifier's raw export of stored rows: no answer built from them";
const ADDRESS_LIST: &str = "a list of addresses by balance or activity (warmup cache): no item row";
const PREFIX: &str =
    "takes a 20-byte lock-hash prefix a protocol named without a cell; the sweep's \
     holders hold cells (their transactions are `/addresses/{addr}/transactions`, swept)";
const BLOCK_FIGURES: &str =
    "a block's fee, proposal or uncle figures, or a day's block list: no item row";
const CELL_LIST: &str = "a cell list that takes a lock or type script the sweep does not name: \
     cells, each once, no item row";

/// Every other declared route, and why the sweep does not ask it.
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
    ("/addresses/active", ADDRESS_LIST),
    ("/addresses/prefix/{prefix}/transactions", PREFIX),
    ("/addresses/top", ADDRESS_LIST),
    ("/assets/identities/bit-cell/items/{identity_id}", IDENTITY),
    (
        "/assets/identities/bit-cell/items/{identity_id}/activities",
        IDENTITY,
    ),
    (
        "/assets/identities/bit-cell/items/{identity_id}/activity-feed",
        IDENTITY,
    ),
    (
        "/assets/identities/bit-cell/items/{identity_id}/cell-versions",
        IDENTITY,
    ),
    (
        "/assets/identities/bit-cell/items/{identity_id}/protocol",
        IDENTITY,
    ),
    (
        "/assets/identities/bit-cell/items/{identity_id}/transactions",
        IDENTITY,
    ),
    ("/assets/identities/did/items/{identity_id}", IDENTITY),
    (
        "/assets/identities/did/items/{identity_id}/activities",
        IDENTITY,
    ),
    (
        "/assets/identities/did/items/{identity_id}/activity-feed",
        IDENTITY,
    ),
    (
        "/assets/identities/did/items/{identity_id}/cell-versions",
        IDENTITY,
    ),
    (
        "/assets/identities/did/items/{identity_id}/protocol",
        IDENTITY,
    ),
    (
        "/assets/identities/did/items/{identity_id}/transactions",
        IDENTITY,
    ),
    ("/assets/identities/did/pds", IDENTITY),
    ("/assets/identities/dotbit/items/{identity_id}", IDENTITY),
    (
        "/assets/identities/dotbit/items/{identity_id}/activities",
        IDENTITY,
    ),
    (
        "/assets/identities/dotbit/items/{identity_id}/activity-feed",
        IDENTITY,
    ),
    (
        "/assets/identities/dotbit/items/{identity_id}/cell-versions",
        IDENTITY,
    ),
    (
        "/assets/identities/dotbit/items/{identity_id}/protocol",
        IDENTITY,
    ),
    (
        "/assets/identities/dotbit/items/{identity_id}/transactions",
        IDENTITY,
    ),
    ("/assets/identities/dotcell/items/{id_or_name}", IDENTITY),
    (
        "/assets/identities/dotcell/items/{id_or_name}/activities",
        IDENTITY,
    ),
    (
        "/assets/identities/dotcell/items/{id_or_name}/activity-feed",
        IDENTITY,
    ),
    (
        "/assets/identities/dotcell/items/{id_or_name}/cell-versions",
        IDENTITY,
    ),
    (
        "/assets/identities/dotcell/items/{id_or_name}/children",
        IDENTITY,
    ),
    (
        "/assets/identities/dotcell/items/{id_or_name}/protocol",
        IDENTITY,
    ),
    (
        "/assets/identities/dotcell/items/{id_or_name}/transactions",
        IDENTITY,
    ),
    ("/assets/identities/dotcell/ring", IDENTITY),
    ("/blocks/by-day/{date}", BLOCK_FIGURES),
    ("/blocks/{id}/fee-stats", BLOCK_FIGURES),
    ("/blocks/{id}/proposal-fees", BLOCK_FIGURES),
    ("/blocks/{id}/proposals", BLOCK_FIGURES),
    ("/blocks/{id}/uncles/{index}", BLOCK_FIGURES),
    ("/cells/by-script", CELL_LIST),
    ("/cells/live", CELL_LIST),
    ("/charts/address-cohort-retention", CHART),
    ("/charts/average-block-time", CHART),
    ("/charts/block-time-distribution", CHART),
    ("/charts/capacity-turnover-ratio", CHART),
    ("/charts/cell-count", CHART),
    ("/charts/cell-size-distribution", CHART),
    ("/charts/common-knowledge-composition", CHART),
    ("/charts/difficulty", CHART),
    ("/charts/epoch-time-distribution", CHART),
    ("/charts/epoch-time-length", CHART),
    ("/charts/hash-rate", CHART),
    ("/charts/hodl-wave", CHART),
    ("/charts/inflation-rate", CHART),
    ("/charts/knowledge-size", CHART),
    ("/charts/miner-address-distribution", CHART),
    ("/charts/most-utilized-assets", CHART),
    ("/charts/most-utilized-scripts", CHART),
    ("/charts/nominal-apc", CHART),
    ("/charts/secondary-issuance", CHART),
    ("/charts/total-supply", CHART),
    ("/charts/transaction-count", CHART),
    ("/charts/uncle-rate", CHART),
    ("/dao/ar-history", DAO),
    ("/dao/calculator", DAO),
    ("/dao/charts/circulation-ratio", CHART),
    ("/dao/charts/daily-deposit", CHART),
    ("/dao/charts/daily-depositors", CHART),
    ("/dao/charts/ever-depositors", CHART),
    ("/dao/charts/total-deposit", CHART),
    ("/dao/depositors", DAO),
    ("/dao/deposits", DAO),
    ("/dao/evidence", DAO),
    ("/dao/statistics", DAO),
    ("/dao/top-depositors", DAO),
    ("/fiber/channels", FIBER),
    ("/fiber/channels/{channel_id}", FIBER),
    ("/fiber/channels/{channel_id}/evidence", FIBER),
    ("/fiber/network", FIBER),
    ("/fiber/stats", FIBER),
    ("/forks", FORK),
    ("/forks/overview", FORK),
    ("/forks/recent", FORK),
    ("/forks/{fork_point}/{orphan}", FORK),
    ("/graph/proposals/{block_number}", BLOCK_FIGURES),
    ("/hardforks", FORK),
    ("/hardforks/events", FORK),
    ("/mempool/blocks", POOL),
    ("/mempool/info", POOL),
    ("/mempool/pending-proposals", POOL),
    ("/mempool/transactions", POOL),
    ("/network/advertisements", NETWORK),
    ("/network/distributions", NETWORK),
    ("/network/history", NETWORK),
    ("/network/map", NETWORK),
    ("/network/peers", NETWORK),
    ("/network/peers/{peer_id}", NETWORK),
    ("/network/summary", NETWORK),
    ("/pipeline", POOL),
    // the item protocols' registered references and the binaries they run (protocol drift
    // round, lane W): by script, no item row
    ("/protocol-reads", SCRIPT),
    ("/scripts", SCRIPT),
    ("/scripts/charts/capacity-history", SCRIPT),
    ("/scripts/code-cell", SCRIPT),
    ("/scripts/code-cells", SCRIPT),
    ("/scripts/lookup", SCRIPT),
    ("/scripts/{name}", SCRIPT),
    ("/scripts/{name}/charts/capacity-history", SCRIPT),
    ("/scripts/{name}/usage", SCRIPT),
    ("/spore/clusters", SPORE),
    ("/spore/clusters/{cluster_id}", SPORE),
    ("/spore/clusters/{cluster_id}/activities", SPORE),
    ("/spore/clusters/{cluster_id}/activity-feed", SPORE),
    (
        "/spore/clusters/{cluster_id}/charts/capacity-history",
        SPORE,
    ),
    ("/spore/clusters/{cluster_id}/gallery", SPORE),
    ("/spore/clusters/{cluster_id}/holders", SPORE),
    ("/spore/clusters/{cluster_id}/insights", SPORE),
    ("/spore/clusters/{cluster_id}/protocol", SPORE),
    ("/spore/clusters/{cluster_id}/spores", SPORE),
    ("/spore/clusters/{cluster_id}/transactions", SPORE),
    ("/spore/objects", SPORE),
    ("/spore/objects/{spore_id}", SPORE),
    ("/spore/objects/{spore_id}/activities", SPORE),
    ("/spore/objects/{spore_id}/activity-feed", SPORE),
    ("/spore/objects/{spore_id}/cell-versions", SPORE),
    ("/spore/objects/{spore_id}/charts/capacity-history", SPORE),
    ("/spore/objects/{spore_id}/decode", SPORE),
    ("/spore/objects/{spore_id}/genetics", SPORE),
    ("/spore/objects/{spore_id}/protocol", SPORE),
    ("/spore/objects/{spore_id}/render", SPORE),
    ("/spore/objects/{spore_id}/transactions", SPORE),
    ("/statistics/ckbytes-allocation", STATS),
    ("/statistics/network", STATS),
    ("/statistics/recent-blocks", STATS),
    ("/statistics/tx-stats", STATS),
    ("/stats/activity-summary-24h", STATS),
    ("/stats/daily-activities", STATS),
    ("/tokens", UDT),
    ("/tokens/{type_hash}", UDT),
    ("/tokens/{type_hash}/activities", UDT),
    ("/tokens/{type_hash}/activity-feed", UDT),
    ("/tokens/{type_hash}/charts/capacity-history", UDT),
    ("/tokens/{type_hash}/distribution", UDT),
    ("/tokens/{type_hash}/history", UDT),
    ("/tokens/{type_hash}/holders", UDT),
    ("/tokens/{type_hash}/supply-events", UDT),
    ("/tokens/{type_hash}/transactions", UDT),
    ("/tokens/{type_hash}/transfers", UDT),
    ("/transactions/pool", POOL),
    ("/verify/code-cells", VERIFY),
    ("/verify/data-hash-rows", VERIFY),
    ("/verify/entity-statistics", VERIFY),
    ("/verify/live-code-cells", VERIFY),
];

/// The router's routes: every path a `.route("…", …)` in `src/routes`
/// declares (the router is built from these declarations alone), and each
/// `.route(` whose path is not a string literal, by file and line (re-sync
/// round E, round 6, L4: the guard cannot read it, so it fails).
fn declared_routes() -> (std::collections::BTreeSet<String>, Vec<String>) {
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
    let mut unread = Vec::new();
    for file in files {
        let source = std::fs::read_to_string(&file).unwrap();
        let mut from = 0;
        while let Some(at) = source[from..].find(".route(") {
            let start = from + at + ".route(".len();
            from = start;
            let trimmed = source[start..].trim_start();
            match trimmed.strip_prefix('"') {
                Some(quoted) => {
                    let end = quoted.find('"').unwrap();
                    routes.insert(quoted[..end].to_string());
                }
                None => unread.push(format!(
                    "{}:{}: a .route( whose path is not a string literal",
                    file.display(),
                    source[..start].lines().count()
                )),
            }
        }
        // Round 7, P6: a route declared another way passes no partition of
        // `.route(` paths: the guard refuses it until it reads it.
        for other in [".nest(", ".nest_service(", ".route_service("] {
            let mut from = 0;
            while let Some(at) = source[from..].find(other) {
                let start = from + at;
                from = start + other.len();
                unread.push(format!(
                    "{}:{}: a {other} the guard does not read as routes",
                    file.display(),
                    source[..start].lines().count() + 1
                ));
            }
        }
    }
    (routes, unread)
}

/// The sweep's tables are a partition of the router's routes (re-sync round
/// E, round 6, L4): every declared route, whatever its parameters are
/// called, is in `SWEPT_ROUTES` or in `NOT_SWEPT` with why, and in one
/// only; every entry is a declared route; a `.route(` the guard cannot read
/// fails, and so does a `.nest(` / `.nest_service(` / `.route_service(`
/// under `src/routes` (round 7, P6). A new route fails this test until it
/// is classified.
///
/// What the guard does NOT see (round 7, P6): a route declared outside
/// `src/routes` (`lib.rs`'s `/ws`, whose broadcast builds activity rows by the
/// builder the swept routes use) or by `Router::route(r, …)` called as a
/// function; the method (a path is classified once, GET or POST alike:
/// `/scripts/lookup` and `/verify/entity-statistics` are POST). The sweep
/// asks most answers for their status alone (the `Plain`, `Block` and
/// `Search` kinds and every route beyond the agreements `sweep_routes`
/// states), and it holds the live store and the bulk store each to the test's
/// model, never to each other: the parity harness
/// (`crates/indexer/tests/rollback_property.rs`) is where the two paths are
/// held to one store.
#[test]
fn every_declared_route_is_in_the_sweep_or_named_with_why_not() {
    let (declared, unread) = declared_routes();
    assert!(unread.is_empty(), "{}", unread.join("\n"));
    let mut wrong = Vec::new();
    for route in &declared {
        let swept = SWEPT_ROUTES.iter().filter(|(r, _)| r == route).count();
        let not = NOT_SWEPT.iter().filter(|(r, _)| r == route).count();
        if swept + not != 1 {
            wrong.push(format!(
                "{route}: {swept} time(s) in SWEPT_ROUTES, {not} in NOT_SWEPT"
            ));
        }
    }
    for route in SWEPT_ROUTES
        .iter()
        .map(|(route, _)| route)
        .chain(NOT_SWEPT.iter().map(|(route, _)| route))
    {
        if !declared.contains(*route) {
            wrong.push(format!("{route} is no declared route"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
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
    /// Every class cell of the class id the chain creates, with its owner
    /// (round 7, P4: a mint row names the one its transaction created last).
    class_cells: Vec<((u16, u32), u8)>,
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
    let mut class_cells: Vec<((u16, u32), u8)> = Vec::new();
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
            class_cells.push(((t, 0), 0x02));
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
            class_cells.push(((t, 0), 0x02));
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
        class_cells.push(((t, 0), 0x02));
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
        class_cells.push(((t, 0), 0x02));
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
                        // round 7, P4: the two class cells differ (lock and
                        // capacity), so the one a mint row names is told
                        typed(249, 0x02, class_type(issuer), &class_data(1)),
                        typed(250, 0x06, class_type(issuer), &class_data(1)),
                        // as much as a spend's plain output (499), so the
                        // token cell can be spent (round 7, P3)
                        typed(499, 0x05, token_type(issuer, false), &token_data()),
                    ],
                );
                classes = vec![(t, 0), (t, 1)];
                class_cells.push(((t, 0), 0x02));
                class_cells.push(((t, 1), 0x06));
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
        class_cells,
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
            Swept::Plain => vec![route.to_string()],
            Swept::Block => (0..=block)
                .map(|number| route.replace("{id}", &number.to_string()))
                .collect(),
            Swept::Search => vec![format!("{route}?q={token}"), format!("{route}?q={class}")],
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
                // Round 7, P4 (L2): a mint row names the class cell its
                // transaction created last (the highest output index), by
                // its out point's index and its lock. Round 8, T1: a mint
                // row of a transaction that created a cell of the class MUST
                // name it (a row naming none fails), and any row naming one
                // names that one.
                let class_cell = &row["itemContext"]["classCell"];
                let expected = sweep
                    .class_cells
                    .iter()
                    .filter(|((tag, _), _)| hex32(sweep.chain.tx_hash(*tag)) == hash)
                    .max_by_key(|((_, index), _)| *index)
                    .map(|((_, index), owner)| (i64::from(*index), lock_hash(*owner)));
                let mint = row["itemContext"]["action"] == "mint";
                if (mint && expected.is_some()) || !class_cell.is_null() {
                    let stated = class_cell["outputIndex"]
                        .as_i64()
                        .zip(class_cell["lockHash"].as_str().map(str::to_string));
                    if stated != expected {
                        wrong.push(format!(
                            "{when}: {path}: the row of {hash} names class cell {stated:?}, not {expected:?}"
                        ));
                    }
                }
            }
            // Re-sync round E, round 6, L4: the feed's first row is the id's
            // last event; where it created a cell and the detail states a
            // live cell, that cell's lock is the detail's owner.
            let (_, detail) = get_json(app, &format!("/assets/objects/items/{token}")).await;
            let first = &page["data"][0];
            let created_lock = first["itemContext"]["createdCell"]["ownerLockHash"].as_str();
            if detail["isLive"] == true
                && created_lock.is_some()
                && created_lock != detail["ownerLockHash"].as_str()
            {
                wrong.push(format!(
                    "{when}: {path}: the last event's created cell is under {created_lock:?}, the detail's owner {}",
                    detail["ownerLockHash"]
                ));
            }
        }
    }
    // Re-sync round E, round 7, P1: the token page takes its cell from the
    // history answer alone (the last live version, in creation order); the
    // detail's cell IS that version, its out point and its owner, wherever
    // the detail states a live cell.
    if token_exists {
        let (_, detail) = get_json(app, &format!("/assets/objects/items/{token}")).await;
        let (_, protocol) = get_json(app, &format!("/assets/objects/items/{token}/protocol")).await;
        if detail["isLive"] == true {
            let last_live = protocol["versions"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|version| &version["cell"])
                .rfind(|cell| cell["isLive"] == true);
            let stated = (
                &detail["txHash"],
                &detail["outputIndex"],
                &detail["ownerLockHash"],
            );
            let history = last_live.map(|cell| {
                (
                    &cell["txHash"],
                    &cell["outputIndex"],
                    &cell["ownerLockHash"],
                )
            });
            if history != Some(stated) {
                wrong.push(format!(
                    "{when}: the detail's cell {stated:?} is not the history's last live version {history:?}"
                ));
            }
        }
    }
    // Re-sync round E, round 6, L4: the class's detail counts its live items
    // and their holders as the rows of its item list do.
    let (status, detail) = get_json(app, &format!("/assets/objects/{class}")).await;
    let (_, items) = get_json(app, &format!("/assets/objects/{class}/items?limit=100")).await;
    if status == StatusCode::OK {
        let live: Vec<&serde_json::Value> = items["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["isLive"] == true)
            .collect();
        let holders: std::collections::BTreeSet<&str> = live
            .iter()
            .filter_map(|row| row["ownerAddress"].as_str())
            .collect();
        let stated = (
            detail["liveCount"].as_i64(),
            detail["holdersCount"].as_i64(),
        );
        let rows = (Some(live.len() as i64), Some(holders.len() as i64));
        if stated != rows {
            wrong.push(format!(
                "{when}: /assets/objects/{class}: (liveCount, holdersCount) {stated:?}, its item list's live rows and their owners {rows:?}"
            ));
        }
    }
    wrong
}

/// The sweep over the live path a block a batch (after every block) and the
/// bulk sync to every block.
async fn sweep_every_block(
    route_b: bool,
    owners: [u8; 2],
    steps: &[Step],
    name: &str,
) -> Vec<String> {
    let issuer = if route_b { 0x76 } else { 0x75 };
    let sweep = sweep_chain(route_b, owners, steps);
    let node = seed_ckb_chain(&sweep.blocks.iter().map(node_block).collect::<Vec<_>>());
    // Block pages ask the node for the block's economic state; it has not
    // finalized any of these blocks.
    let rpc = MockServer::start().await;
    mount_block_economic_state_not_finalized(&rpc).await;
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
        let app = create_router(AppConfig {
            ckb_rpc_url: rpc.uri(),
            ..test_config_with_ckb_db_path(
                domain.clone(),
                append.clone(),
                node.path.clone(),
                Some(node.cleanup.clone()),
            )
        })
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
    // Re-sync round E, round 6, L4: the bulk store at EVERY block (bulk to
    // block N for each N), so while one lock holds both live cells too.
    for number in 1..sweep.blocks.len() {
        let (bulk_domain, bulk_append, _bulk_dirs) = stores();
        ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(
            &bulk_domain,
            &bulk_append,
            &sweep.blocks[..=number],
        )
        .unwrap_or_else(|e| panic!("{name}: bulk build to block {number}: {e:#}"));
        let app = create_router(AppConfig {
            ckb_rpc_url: rpc.uri(),
            ..test_config_with_ckb_db_path(
                bulk_domain,
                bulk_append,
                node.path.clone(),
                Some(node.cleanup.clone()),
            )
        })
        .await;
        wrong.extend(
            sweep_routes(
                &app,
                issuer,
                &sweep,
                number,
                &format!("{name}, bulk, block {number}"),
            )
            .await,
        );
    }
    wrong
}

/// Re-sync round E, round 4, J1 (rule M): every route of `SWEPT_ROUTES`
/// answers 200 on the chain (the token's routes 404 before its first cell),
/// on R1's two routes and their chain shapes, over the live path after every
/// block and the bulk sync to every block (round 6, L4); the agreements
/// `sweep_routes` states hold (the token's detail and its row in the class's
/// list name ONE cell, the last created, beside its lock as the owner; the
/// counts of one holdings answer; the class's counts against its list; the
/// feeds' created cell and class cell; the detail's cell the history's last
/// live version, round 7, P1).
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

/// One state of the token page on R1's chains: the sweep chain (route (b) or
/// (a), from `TOKEN_HOLDERS`) with its steps, read at `block`.
struct PageState {
    name: &'static str,
    route_b: bool,
    steps: &'static [Step],
    block: usize,
}

/// The token page's states on R1's chains (re-sync round E, round 6, L3), by
/// name. Round 7, P1: "one-transferred-last", the second cell of the id
/// transferred (a detail read before it names a cell this history shows
/// spent); P3: "held-alone", "three-live", "three-one-spent".
const PAGE_STATES: &[PageState] = &[
    PageState {
        name: "both-live",
        route_b: false,
        steps: &[Step::Spend(&[0]), Step::Spend(&[1])],
        block: 2,
    },
    PageState {
        name: "one-spent-row-live",
        route_b: false,
        steps: &[Step::Transfer(0, 0x05)],
        block: 3,
    },
    PageState {
        name: "one-spent-row-not-live",
        route_b: false,
        steps: &[Step::Spend(&[0]), Step::Spend(&[1])],
        block: 3,
    },
    PageState {
        name: "both-spent",
        route_b: false,
        steps: &[Step::Spend(&[0]), Step::Spend(&[1])],
        block: 4,
    },
    PageState {
        name: "one-transferred-last",
        route_b: false,
        steps: &[Step::Transfer(1, 0x05)],
        block: 3,
    },
    // Round 7, P3: the sentence's other forms. One cell left, live (the first
    // spent, the second transferred).
    PageState {
        name: "held-alone",
        route_b: false,
        steps: &[Step::Spend(&[0]), Step::Transfer(1, 0x05)],
        block: 4,
    },
    // Route (b): two class cells issue the token, then a transaction touching
    // both issues it a third time: three live cells.
    PageState {
        name: "three-live",
        route_b: true,
        steps: &[Step::TouchBothClasses, Step::Spend(&[2])],
        block: 5,
    },
    // Then the third spent: the row not live beside two live cells.
    PageState {
        name: "three-one-spent",
        route_b: true,
        steps: &[Step::TouchBothClasses, Step::Spend(&[2])],
        block: 6,
    },
];

/// The frontend's fixtures of the token page are the API's answers: for each
/// state, `{detail, protocol, versions, collection}` as the API answers them over the
/// live path at that block. With `CKBADGER_MNFT_PAGE_FIXTURE_DIR` set a run
/// WRITES every state's file into that directory and compares none; unset, it
/// writes nothing and fails on a difference from the files in
/// `frontend/__tests__/fixtures/mnft-two-cells/`.
#[tokio::test]
async fn the_token_pages_fixtures_are_the_apis_answers() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../frontend/__tests__/fixtures/mnft-two-cells");
    let write = std::env::var("CKBADGER_MNFT_PAGE_FIXTURE_DIR").ok();
    let mut wrong = Vec::new();
    for PageState {
        name,
        route_b,
        steps,
        block,
    } in PAGE_STATES
    {
        let issuer = if *route_b { 0x76 } else { 0x75 };
        let sweep = sweep_chain(*route_b, TOKEN_HOLDERS, steps);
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
            // the page's versions, each with what made it (fix round, READ-M M4)
            (
                "versions",
                format!("/assets/objects/items/{token}/cell-versions"),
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

/// Re-sync round E, round 6, L4: every other kind keeps every refusal that
/// rule M lifts for an m-NFT id. One Spore id, held by a store that
/// contradicts itself (no Spore contract admits it: the test chain is not
/// validated, and two rows are seeded): a transaction creates two Spore cells
/// of the id into a cluster (0x03 and 0x04), 0x04's moves to 0x03, then
/// 0x03 spends the first. Each kept refusal still refuses: a later change
/// that widens the exemption past the m-NFT turns this test red.
#[tokio::test]
async fn every_other_kind_keeps_every_refusal() {
    use crate::api_layout_pins::{molecule_bytes, molecule_table};
    let cluster_id = [0x61u8; 32];
    let spore_id = [0x62u8; 32];
    let cluster_type = Script {
        code_hash: ckbadger_indexer::parser::spore::CLUSTER_CODE_HASH_MAINNET_V2.to_string(),
        hash_type: "data1".to_string(),
        args: hex32(cluster_id),
    };
    let spore_type = Script {
        code_hash: ckbadger_indexer::parser::spore::SPORE_CODE_HASH_MAINNET_V2.to_string(),
        hash_type: "data1".to_string(),
        args: hex32(spore_id),
    };
    let cluster_data =
        molecule_table(&[molecule_bytes(b"Kept"), molecule_bytes(b"{}"), Vec::new()]);
    let spore_data = molecule_table(&[
        molecule_bytes(b"text/plain"),
        molecule_bytes(b"kept"),
        molecule_bytes(&cluster_id),
    ]);
    let mut c = Chain::default();
    let mut blocks = vec![c.block(0, 0, vec![])];
    let tx = c.tx(
        0x0101,
        vec![c.input(GENESIS_CELLBASE, 0)],
        vec![
            typed(1_000, 0x01, cluster_type, &cluster_data),
            plain(FUND - 1_001, 0x20),
        ],
    );
    blocks.push(c.block(1, 0, vec![tx]));
    let tx = c.tx(
        0x0201,
        vec![c.input(GENESIS_CELLBASE, 1)],
        vec![
            typed(1_000, 0x03, spore_type.clone(), &spore_data),
            typed(1_000, 0x04, spore_type.clone(), &spore_data),
            plain(FUND - 2_001, 0x21),
        ],
    );
    blocks.push(c.block(2, 0, vec![tx]));
    let tx = c.tx(
        0x0301,
        vec![c.input(0x0201, 1)],
        vec![typed(999, 0x03, spore_type, &spore_data)],
    );
    blocks.push(c.block(3, 0, vec![tx]));
    let tx = c.tx(0x0401, vec![c.input(0x0201, 0)], vec![plain(999, 0x05)]);
    blocks.push(c.block(4, 0, vec![tx]));
    let node = seed_ckb_chain(&blocks.iter().map(node_block).collect::<Vec<_>>());
    let (domain, append, _dirs) = stores();
    let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
    let app = |domain: &Arc<CkbadgerStore>, append: &Arc<CkbadgerStore>| {
        create_router(test_config_with_ckb_db_path(
            domain.clone(),
            append.clone(),
            node.path.clone(),
            Some(node.cleanup.clone()),
        ))
    };
    let refuses = |status: StatusCode, body: &serde_json::Value, path: &str, words: &str| {
        let message = body["message"].as_str().unwrap_or_default();
        (status != StatusCode::INTERNAL_SERVER_ERROR || !message.contains(words))
            .then(|| format!("{path}: {status} {message:?}, not a refusal saying {words:?}"))
    };
    let mut wrong = Vec::new();
    for block in &blocks[..=3] {
        write_live_batch(&indexer, vec![block.clone()])
            .await
            .unwrap();
    }
    // Block 3: 0x03 holds both cells; the cluster's feed meets the creation.
    let router = app(&domain, &append).await;
    for (path, words) in [
        (
            format!("/addresses/{}/holdings", lock_hash(0x03)),
            "item has multiple current cells",
        ),
        // round 7, P6: the fifth refusal rule M lifts for the token
        // (`asset_history.rs`, the history's own check)
        (
            format!("/spore/objects/{}/activity-feed", hex32(spore_id)),
            "multiple live item cells",
        ),
        (
            format!("/spore/clusters/{}/activity-feed", hex32(cluster_id)),
            "created at outputs 0 and 1",
        ),
    ] {
        let (status, body) = get_json(&router, &path).await;
        wrong.extend(refuses(status, &body, &path, words));
    }
    // Block 4: one cell of the id is live, though the spend of the other
    // made the Spore's row not live; seeded: the row live again, owned as the
    // live cell is, so the Spore's feed meets the transaction that created
    // two of its versions.
    write_live_batch(&indexer, vec![blocks[4].clone()])
        .await
        .unwrap();
    let mut entry = domain.get_spore(&spore_id).unwrap().unwrap();
    entry.is_live = true;
    entry.owner_lock_hash = Some(hex::decode(&lock_hash(0x03)[2..]).unwrap());
    ckbadger_store::commit_journaled_block(domain.as_ref(), 4, |batch| {
        batch.put_spore(&spore_id, &entry);
    })
    .unwrap();
    let router = app(&domain, &append).await;
    let path = format!("/spore/objects/{}/activity-feed", hex32(spore_id));
    let (status, body) = get_json(&router, &path).await;
    wrong.extend(refuses(
        status,
        &body,
        &path,
        "has multiple item cell versions",
    ));
    // Seeded: block 4's spend departs the Spore twice.
    let spend = c.tx_hash(0x0401);
    let (number, index) = domain.get_tx_location(&spend).unwrap().unwrap();
    let mut actions = domain
        .get_tx_actions(number, index, &spend)
        .unwrap()
        .unwrap();
    let departure = actions
        .participants
        .iter()
        .flat_map(|p| p.item_deltas.iter())
        .find(|delta| delta.item_id == spore_id && delta.negative)
        .cloned()
        .expect("block 4's spend departs the Spore");
    actions.participants[0].item_deltas.push(departure);
    ckbadger_store::commit_journaled_block(domain.as_ref(), number, |batch| {
        batch.put_tx_actions(&actions);
    })
    .unwrap();
    let router = app(&domain, &append).await;
    let path = format!("/spore/clusters/{}/activity-feed", hex32(cluster_id));
    let (status, body) = get_json(&router, &path).await;
    wrong.extend(refuses(
        status,
        &body,
        &path,
        "arrived 0 and departed 2 times",
    ));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Re-sync round E, round 7, P4 (L1): the frontend's fixtures of a lock
/// holding both cells of one m-NFT token id are the API's answers, written
/// and held as the token page's are: route (a), one lock (0x03), block 2, its
/// holdings and its one object collection's opened list (`/cells?class=object
/// &collection=…`, the page's first page of ten). With
/// `CKBADGER_HOLDINGS_FIXTURE_DIR` set a run WRITES both files into that
/// directory and compares neither; unset, it writes nothing and fails on a
/// difference from the files in `frontend/__tests__/fixtures/`.
#[tokio::test]
async fn the_holdings_fixtures_are_the_apis_answers() {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../frontend/__tests__/fixtures");
    let write = std::env::var("CKBADGER_HOLDINGS_FIXTURE_DIR").ok();
    let sweep = sweep_chain(false, [0x03, 0x03], &[Step::Spend(&[0])]);
    let node = seed_ckb_chain(&sweep.blocks.iter().map(node_block).collect::<Vec<_>>());
    let (domain, append, _dirs) = stores();
    let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
    for b in &sweep.blocks[..=2] {
        write_live_batch(&indexer, vec![b.clone()]).await.unwrap();
    }
    let app = create_router(test_config_with_ckb_db_path(
        domain.clone(),
        append.clone(),
        node.path.clone(),
        Some(node.cleanup.clone()),
    ))
    .await;
    let lock = lock_hash(0x03);
    let (status, holdings) = get_json(&app, &format!("/addresses/{lock}/holdings")).await;
    assert_eq!(status, StatusCode::OK, "{holdings}");
    let collection = holdings["objectCollections"][0]["id"]
        .as_str()
        .expect("one object collection")
        .to_string();
    let (status, objects) = get_json(
        &app,
        &format!("/addresses/{lock}/cells?class=object&collection={collection}&limit=10"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{objects}");
    let mut wrong = Vec::new();
    for (file, answer) in [
        ("address-holdings-one-token-two-cells.json", &holdings),
        (
            "address-holdings-one-token-two-cells-objects.json",
            &objects,
        ),
    ] {
        match &write {
            Some(out) => std::fs::write(
                std::path::Path::new(out).join(file),
                serde_json::to_string_pretty(answer).unwrap() + "\n",
            )
            .unwrap(),
            None => {
                let held: serde_json::Value = serde_json::from_str(
                    &std::fs::read_to_string(dir.join(file))
                        .unwrap_or_else(|e| panic!("{file}: {e}")),
                )
                .unwrap();
                if &held != answer {
                    wrong.push(format!("{file} is not the API's answer"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
