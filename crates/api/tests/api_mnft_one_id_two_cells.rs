//! Re-sync round C, round 2, R1: one m-NFT token id with two live cells, a
//! chain shape anyone can make (the token binary under its registered data
//! hash pair beside the `type` pair in one transaction; two class cells of one
//! class id each issuing the token). The index keeps ONE row an id; the API's
//! routes of the token and of its class answer 200 after every block, written
//! by the live path block by block, and over a store the bulk sync built.

use crate::api_layout_pins::{
    lock_hash, node_block, plain, typed, Chain, FUND, GENESIS_C, GENESIS_CELLBASE,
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
