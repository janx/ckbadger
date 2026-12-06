//! Lane "protocol drift", U, step 3: an item whose successor the read cannot
//! read is frozen by the indexer (store layout 15, lane T): its row keeps the
//! last state the read read and carries the unread mark; its collection's
//! aggregate counts it. Every answer that shows such an item says so, at the
//! item: the details carry the mark with its transaction and the cells the
//! read refused (with why), the list rows the mark, the collections how many
//! of their items are unread; the item's feed reads the freezing transaction
//! as what it is (the item passed out of the read there), never a burn or a
//! recycle, and a re-reading transaction as the indexer recorded it.
//!
//! One chain on mainnet's registry: block 1 mints a cluster, two Spores in
//! it, an m-NFT class and token, a `.bit Cell` and a `.cell` name; block 2
//! consumes four of them (the second Spore too) and creates, under each one's
//! type script, a cell the read refuses (a Spore's data that is no SporeData,
//! an m-NFT token's data too short, a `.bit Cell`'s data that names no
//! account, a `.cell` name whose first byte the read does not know: 0x05,
//! re-pointed by lane "protocol drift", V, from data layout 4's 0x04, the
//! testnet case of 2026-11-29, which the read reads now);
//! block 3 (the live path) spends the second Spore's unreadable cell and
//! creates it readable again, held by another lock. Blocks 0 to 2 are
//! bulk-synced.

use crate::api_layout_pins::{
    lock_hash, node_block, plain, typed, Chain, FUND, GENESIS_C, GENESIS_CELLBASE,
    SECONDARY_EPOCH_REWARD,
};
use crate::api_unreadable_protocol_cells::{
    class_data, class_id, cluster_data, cluster_type, dotcell_name_of_layout, ok_json,
    records_witness, spore_data, spore_type, token_data, token_id, tx_with_witnesses, type_script,
    BIT_CELL_ARGS, BIT_CELL_DATA, HOLDER,
};
use crate::common::*;
use ckbadger_indexer::rpc::BlockResponseWithCycles;
use ckbadger_indexer::sync::live_test_support::{restart, write_live_batch};

/// The holder the re-read moves the second Spore to.
const OTHER: u8 = 0x0b;

const MINT: u16 = 0x0101;
const FREEZE: u16 = 0x0201;
const REREAD: u16 = 0x0301;

const CLUSTER: [u8; 32] = [0xa1; 32];
const FROZEN_SPORE: [u8; 32] = [0xa2; 32];
const REREAD_SPORE: [u8; 32] = [0xa3; 32];

/// The outputs of [`MINT`] its other transactions spend (0 is the cluster,
/// 3 the m-NFT class).
mod mint {
    pub const FROZEN_SPORE: u32 = 1;
    pub const REREAD_SPORE: u32 = 2;
    pub const TOKEN: u32 = 4;
    pub const BIT_CELL: u32 = 5;
    pub const NAME: u32 = 6;
}

/// The outputs of [`FREEZE`]: each the unreadable successor of an item.
mod freeze {
    pub const SPORE: u32 = 0;
    pub const TOKEN: u32 = 1;
    pub const BIT_CELL: u32 = 2;
    pub const NAME: u32 = 3;
    pub const REREAD_SPORE: u32 = 4;
}

fn mnft_token_type() -> ckbadger_indexer::rpc::Script {
    type_script(
        ckbadger_indexer::parser::mnft::MNFT_TOKEN_CODE_HASH,
        &token_id(),
    )
}

fn bit_cell_type() -> ckbadger_indexer::rpc::Script {
    type_script(
        ckbadger_indexer::parser::bit_cell::BIT_CELL_CODE_HASH_MAINNET,
        &hex::decode(BIT_CELL_ARGS).unwrap(),
    )
}

fn fixture() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let funding = |c: &Chain, index: u32| c.input(GENESIS_CELLBASE, index);

    let mut outputs = vec![
        typed(
            500,
            HOLDER,
            cluster_type(&CLUSTER),
            &cluster_data("Cluster of a frozen Spore"),
        ),
        typed(
            500,
            HOLDER,
            spore_type(&FROZEN_SPORE),
            &spore_data(b"frozen", Some(&CLUSTER)),
        ),
        typed(
            500,
            HOLDER,
            spore_type(&REREAD_SPORE),
            &spore_data(b"read again", Some(&CLUSTER)),
        ),
        typed(
            500,
            HOLDER,
            type_script(
                ckbadger_indexer::parser::mnft::MNFT_CLASS_CODE_HASH,
                &class_id(0),
            ),
            &class_data("Class of a frozen token"),
        ),
        typed(500, HOLDER, mnft_token_type(), &token_data()),
        typed(
            500,
            HOLDER,
            bit_cell_type(),
            &hex::decode(BIT_CELL_DATA).unwrap(),
        ),
        dotcell_name_of_layout("frozen", 3),
    ];
    outputs.push(plain(FUND - 500 * outputs.len() as u64 - 1, 0x20));
    let mut witnesses = vec!["0x".to_string(); mint::NAME as usize + 1];
    witnesses[mint::NAME as usize] = records_witness();
    let mint_funding = funding(&c, 0);
    let mint_tx = tx_with_witnesses(&mut c, MINT, vec![mint_funding], outputs, witnesses);
    let b1 = c.block(1, 0, vec![mint_tx]);

    let freeze_inputs = vec![
        c.input(MINT, mint::FROZEN_SPORE),
        c.input(MINT, mint::TOKEN),
        c.input(MINT, mint::BIT_CELL),
        c.input(MINT, mint::NAME),
        c.input(MINT, mint::REREAD_SPORE),
        funding(&c, 1),
    ];
    let mut freeze_witnesses = vec!["0x".to_string(); freeze::NAME as usize + 1];
    freeze_witnesses[freeze::NAME as usize] = records_witness();
    let freeze_tx = tx_with_witnesses(
        &mut c,
        FREEZE,
        freeze_inputs,
        vec![
            typed(500, HOLDER, spore_type(&FROZEN_SPORE), b"no spore"),
            typed(500, HOLDER, mnft_token_type(), &[0x01]),
            typed(500, HOLDER, bit_cell_type(), &[1, 2, 3]),
            // Re-pointed (lane "protocol drift", V): 0x05, a first byte the
            // read does not know (it was 4, layout 4's, which it reads now).
            dotcell_name_of_layout("frozen", 0x05),
            typed(500, HOLDER, spore_type(&REREAD_SPORE), b"no spore"),
            plain(FUND - 1, 0x21),
        ],
        freeze_witnesses,
    );
    let b2 = c.block(2, 0, vec![freeze_tx]);

    let reread = c.tx(
        REREAD,
        vec![c.input(FREEZE, freeze::REREAD_SPORE), funding(&c, 2)],
        vec![
            typed(
                500,
                OTHER,
                spore_type(&REREAD_SPORE),
                &spore_data(b"read again", Some(&CLUSTER)),
            ),
            plain(FUND - 1, 0x22),
        ],
    );
    let b3 = c.block(3, 0, vec![reread]);
    (c, vec![genesis, b1, b2, b3])
}

struct Synced {
    app: axum::Router,
    chain: Chain,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    _node: TestCkbChain,
}

/// Blocks 0 to 2 bulk-synced, block 3 written by the live path that takes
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
        &blocks[..3],
    )
    .unwrap();
    let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
    write_live_batch(&indexer, vec![blocks[3].clone()])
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

fn hex(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(bytes))
}

/// The `.bit Cell`'s identity id (its type args).
fn bit_cell_id() -> String {
    format!("0x{BIT_CELL_ARGS}")
}

/// The mark a list row carries: the freezing transaction by block and position.
fn row_mark() -> serde_json::Value {
    serde_json::json!({ "blockNumber": 2, "txIndex": 1 })
}

/// The mark a detail carries: the freezing transaction, and every output of
/// it the read refused, with why.
fn detail_mark(chain: &Chain) -> serde_json::Value {
    let tx = hex(&chain.tx_hash(FREEZE));
    let cell = |index: u32,
                protocol_code: u8,
                protocol: &str,
                reason_code: u8,
                detail: u64,
                reason: &str| {
        serde_json::json!({
            "txHash": tx,
            "outputIndex": index,
            "protocolCode": protocol_code,
            "protocol": protocol,
            "reasonCode": reason_code,
            "detail": detail,
            "reason": reason,
        })
    };
    serde_json::json!({
        "blockNumber": 2,
        "txIndex": 1,
        "txHash": tx,
        "cells": [
            cell(freeze::SPORE, 1, "Spore", 2, 8, "data (8 bytes) is not a SporeData table"),
            cell(freeze::TOKEN, 5, "m-NFT token", 11, 1, "data (1 bytes) is not m-NFT token data"),
            cell(freeze::BIT_CELL, 7, ".bit Cell", 14, 3, "data (3 bytes) names no .bit account"),
            cell(freeze::NAME, 9, ".cell name", 22, 5, "dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)"),
            cell(freeze::REREAD_SPORE, 1, "Spore", 2, 8, "data (8 bytes) is not a SporeData table"),
        ],
    })
}

/// Every item answer of a frozen item answers, and says it is at its last
/// readable state, with the transaction and the cells the read refused; the
/// item read again says nothing of it.
#[tokio::test]
async fn every_answer_of_a_frozen_item_carries_its_mark() {
    let synced = synced().await;
    let app = &synced.app;
    let mark = detail_mark(&synced.chain);

    let spore = ok_json(app, &format!("/spore/objects/{}", hex(&FROZEN_SPORE)), None).await;
    assert_eq!(spore["unread"], mark, "{spore}");
    assert_eq!(spore["isLive"], true, "the last readable state: {spore}");
    assert_eq!(spore["ownerLockHash"], lock_hash(HOLDER), "{spore}");

    let reread = ok_json(app, &format!("/spore/objects/{}", hex(&REREAD_SPORE)), None).await;
    assert!(reread["unread"].is_null(), "{reread}");
    assert_eq!(reread["ownerLockHash"], lock_hash(OTHER), "{reread}");

    let token = ok_json(
        app,
        &format!("/assets/objects/items/{}", hex(&token_id())),
        None,
    )
    .await;
    assert_eq!(token["unread"], mark, "{token}");
    assert_eq!(token["isLive"], true, "{token}");

    let bit_cell = ok_json(
        app,
        &format!("/assets/identities/bit-cell/items/{}", bit_cell_id()),
        None,
    )
    .await;
    assert_eq!(bit_cell["unread"], mark, "{bit_cell}");

    let name = ok_json(app, "/assets/identities/dotcell/items/frozen.cell", None).await;
    assert_eq!(name["unread"], mark, "{name}");
    assert_eq!(name["isLive"], true, "{name}");
    assert_eq!(name["layoutVersion"], 3, "the last readable state: {name}");

    // The collections: the cluster item and the class item themselves are
    // not frozen; their aggregates count their frozen items.
    let cluster = ok_json(app, &format!("/spore/clusters/{}", hex(&CLUSTER)), None).await;
    assert_eq!(cluster["unreadCount"], 1, "{cluster}");
    assert!(cluster["unread"].is_null(), "{cluster}");
    for (collection, unread) in [(hex(&CLUSTER), 1), (hex(&class_id(0)), 1)] {
        let detail = ok_json(app, &format!("/assets/objects/{collection}"), None).await;
        assert_eq!(detail["unreadCount"], unread, "{collection}: {detail}");
        assert!(detail["unread"].is_null(), "{collection}: {detail}");
    }
    for (collection, unread) in [("dotcell", 1), ("bit-cell", 1)] {
        let detail = ok_json(app, &format!("/assets/identities/{collection}"), None).await;
        assert_eq!(detail["unreadCount"], unread, "{collection}: {detail}");
    }
}

/// Every list row of a frozen item carries the mark as its row holds it.
#[tokio::test]
async fn every_list_row_of_a_frozen_item_carries_its_mark() {
    let synced = synced().await;
    let app = &synced.app;
    let row = |rows: &serde_json::Value, key: &str, id: &str| {
        rows.as_array()
            .unwrap_or_else(|| panic!("rows: {rows}"))
            .iter()
            .find(|row| {
                row[key]
                    .as_str()
                    .is_some_and(|value| value.eq_ignore_ascii_case(id))
            })
            .unwrap_or_else(|| panic!("{id} in {rows}"))
            .clone()
    };

    let spores = ok_json(
        app,
        &format!("/spore/clusters/{}/spores?limit=100", hex(&CLUSTER)),
        None,
    )
    .await;
    assert_eq!(
        row(&spores["data"], "sporeId", &hex(&FROZEN_SPORE))["unread"],
        row_mark()
    );
    assert!(row(&spores["data"], "sporeId", &hex(&REREAD_SPORE))["unread"].is_null());
    let all = ok_json(app, "/spore/objects?limit=100", None).await;
    assert_eq!(
        row(&all["data"], "sporeId", &hex(&FROZEN_SPORE))["unread"],
        row_mark()
    );

    let items = ok_json(
        app,
        &format!("/assets/objects/{}/items?limit=100", hex(&CLUSTER)),
        None,
    )
    .await;
    assert_eq!(
        row(&items["data"], "nftId", &hex(&FROZEN_SPORE))["unread"],
        row_mark()
    );
    assert!(row(&items["data"], "nftId", &hex(&REREAD_SPORE))["unread"].is_null());
    let tokens = ok_json(
        app,
        &format!("/assets/objects/{}/items?limit=100", hex(&class_id(0))),
        None,
    )
    .await;
    assert_eq!(
        row(&tokens["data"], "nftId", &hex(&token_id()))["unread"],
        row_mark()
    );
    let names = ok_json(app, "/assets/identities/dotcell/items?limit=100", None).await;
    assert_eq!(
        row(&names["data"], "name", "frozen.cell")["unread"],
        row_mark()
    );
    let bit_cells = ok_json(app, "/assets/identities/bit-cell/items?limit=100", None).await;
    assert_eq!(
        row(&bit_cells["data"], "nftId", &bit_cell_id())["unread"],
        row_mark()
    );
    // An address's `.cell` names (lane U, third dispatch, item 8): the owner
    // index keeps the frozen name under its last read owner (the name's
    // owner is the first 20 bytes of a lock hash), and its row says so.
    let owner = format!("0x{}", hex::encode([HOLDER; 32]));
    let owned = ok_json(
        app,
        &format!("/addresses/{owner}/dotcell-names?limit=100"),
        None,
    )
    .await;
    assert_eq!(
        row(&owned["data"], "name", "frozen.cell")["unread"],
        row_mark()
    );

    // An address's cells: the frozen items' unreadable successors it holds
    // say what they are (the frozen items themselves have no live cell).
    let cells = ok_json(
        app,
        &format!("/addresses/{}/cells?limit=100", lock_hash(HOLDER)),
        None,
    )
    .await;
    let freeze = hex(&synced.chain.tx_hash(FREEZE));
    let held = |index: u32| {
        cells["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|cell| cell["txHash"] == freeze.as_str() && cell["outputIndex"] == index)
            .unwrap_or_else(|| panic!("{freeze}:{index} in {cells}"))
            .clone()
    };
    for (index, reason) in [
        (freeze::SPORE, "data (8 bytes) is not a SporeData table"),
        (freeze::TOKEN, "data (1 bytes) is not m-NFT token data"),
        (freeze::BIT_CELL, "data (3 bytes) names no .bit account"),
    ] {
        let cell = held(index);
        assert_eq!(cell["unreadable"]["reason"], reason, "{cell}");
        assert!(cell["display"].is_null(), "{cell}");
    }
}

/// The item feed reads the freezing transaction as the item passing out of
/// the read (`unread`), never a burn or a recycle; and the re-reading
/// transaction as the indexer recorded it (a transfer of the frozen state:
/// the same two cells as if the unreadable one were readable), never a mint.
#[tokio::test]
async fn an_item_feed_reads_the_freeze_and_the_reread_as_the_indexer_recorded_them() {
    let synced = synced().await;
    let app = &synced.app;
    let actions = |feed: &serde_json::Value| -> Vec<(i64, String)> {
        feed["data"]
            .as_array()
            .unwrap_or_else(|| panic!("feed: {feed}"))
            .iter()
            .map(|row| {
                (
                    row["blockNumber"].as_i64().unwrap(),
                    row["actions"][0].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let feed = ok_json(
        app,
        &format!("/assets/objects/items/{}/activities", hex(&token_id())),
        None,
    )
    .await;
    assert_eq!(
        actions(&feed),
        vec![(2, "unread".to_string()), (1, "mint".to_string())]
    );
    let feed = ok_json(
        app,
        &format!(
            "/assets/identities/bit-cell/items/{}/activities",
            bit_cell_id()
        ),
        None,
    )
    .await;
    assert_eq!(
        actions(&feed),
        vec![(2, "unread".to_string()), (1, "mint".to_string())]
    );
    let feed = ok_json(
        app,
        &format!("/spore/objects/{}/activities", hex(&FROZEN_SPORE)),
        None,
    )
    .await;
    assert_eq!(
        actions(&feed),
        vec![(2, "unread".to_string()), (1, "mint".to_string())]
    );
    let feed = ok_json(
        app,
        &format!("/spore/objects/{}/activities", hex(&REREAD_SPORE)),
        None,
    )
    .await;
    assert_eq!(
        actions(&feed),
        vec![
            (3, "transfer".to_string()),
            (2, "unread".to_string()),
            (1, "mint".to_string())
        ]
    );
    let feed = ok_json(
        app,
        "/assets/identities/dotcell/items/frozen.cell/activities",
        None,
    )
    .await;
    assert_eq!(
        actions(&feed),
        vec![(2, "unread".to_string()), (1, "mint".to_string())]
    );
    // The activity feeds: an item's `itemContext` and a collection's
    // `collectionContext` read the freeze as `unread` and the re-read as a
    // transfer.
    let context = |feed: &serde_json::Value, block: i64, key: &str| {
        feed["data"]
            .as_array()
            .unwrap_or_else(|| panic!("feed: {feed}"))
            .iter()
            .find(|row| row["blockNumber"] == block)
            .unwrap_or_else(|| panic!("block {block} in {feed}"))[key]["action"]
            .clone()
    };
    let spore = ok_json(
        app,
        &format!(
            "/spore/objects/{}/activity-feed?limit=50",
            hex(&FROZEN_SPORE)
        ),
        None,
    )
    .await;
    assert_eq!(context(&spore, 2, "itemContext"), "unread", "{spore}");
    let names = ok_json(
        app,
        "/assets/identities/dotcell/activity-feed?limit=50",
        None,
    )
    .await;
    assert_eq!(context(&names, 2, "collectionContext"), "unread", "{names}");
    let cluster = ok_json(
        app,
        &format!("/spore/clusters/{}/activity-feed?limit=50", hex(&CLUSTER)),
        None,
    )
    .await;
    assert_eq!(
        context(&cluster, 3, "collectionContext"),
        "transfer",
        "{cluster}"
    );
    // The identity collection feed lists the indexer's recorded collection
    // action, which for `dotcell:unread` is `update` (lane T,
    // `dotcell_asset_action`; its question 1 to the owner).
    let recorded = ok_json(app, "/assets/identities/dotcell/activities?limit=50", None).await;
    let row = recorded["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["blockNumber"] == 2)
        .unwrap_or_else(|| panic!("{recorded}"))
        .clone();
    assert_eq!(row["actions"], serde_json::json!(["update"]), "{row}");
}

/// Lane U, third dispatch, item 9: the gallery of a cluster that holds a
/// frozen Spore and a Spore read again answers (it was a 500 for the whole
/// page, "live gallery item has no live cell"): the frozen Spore stays in
/// the list, its row marked, and states the last cell the read read (the
/// mint's output, which the freeze spent); the Spore read again states its
/// live cell. The other routes of the frozen Spore that ask its canonical
/// versions answer too.
#[tokio::test]
async fn a_clusters_gallery_keeps_a_frozen_spore_at_the_last_cell_it_read() {
    let synced = synced().await;
    let app = &synced.app;
    let gallery = ok_json(
        app,
        &format!("/spore/clusters/{}/gallery?limit=100", hex(&CLUSTER)),
        None,
    )
    .await;
    let row = |id: &[u8; 32]| {
        gallery["data"]
            .as_array()
            .unwrap_or_else(|| panic!("gallery: {gallery}"))
            .iter()
            .find(|row| {
                row["sporeId"]
                    .as_str()
                    .is_some_and(|value| value.eq_ignore_ascii_case(&hex(id)))
            })
            .unwrap_or_else(|| panic!("{} in {gallery}", hex(id)))
            .clone()
    };
    assert_eq!(gallery["total"], 2, "{gallery}");
    let frozen = row(&FROZEN_SPORE);
    assert_eq!(frozen["unread"], row_mark(), "{frozen}");
    assert_eq!(
        frozen["txHash"],
        hex(&synced.chain.tx_hash(MINT)).as_str(),
        "the last cell the read read: {frozen}"
    );
    assert_eq!(frozen["outputIndex"], mint::FROZEN_SPORE, "{frozen}");
    let read = row(&REREAD_SPORE);
    assert!(read["unread"].is_null(), "{read}");
    assert_eq!(
        read["txHash"],
        hex(&synced.chain.tx_hash(REREAD)).as_str(),
        "its live cell: {read}"
    );
    assert_eq!(read["outputIndex"], 0, "{read}");
    for route in [
        "cell-versions",
        "protocol",
        "genetics",
        "activity-feed?limit=50",
    ] {
        ok_json(
            app,
            &format!("/spore/objects/{}/{route}", hex(&FROZEN_SPORE)),
            None,
        )
        .await;
    }
    ok_json(
        app,
        &format!("/spore/clusters/{}/insights", hex(&CLUSTER)),
        None,
    )
    .await;
}

/// `/protocol-reads` counts the cells each read refused and the items it has
/// not read since: the Spore read again is not.
#[tokio::test]
async fn the_protocol_reads_count_the_unread_items() {
    let synced = synced().await;
    let app = &synced.app;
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
    for (family, unread, total, live) in [
        ("spore", serde_json::json!(1), 2, 1),
        ("m-nft", serde_json::json!(1), 1, 1),
        ("bit-cell", serde_json::json!(1), 1, 1),
        ("dotcell-account", serde_json::json!(1), 1, 1),
        ("spore-cluster", serde_json::Value::Null, 0, 0),
        ("m-nft-class", serde_json::Value::Null, 0, 0),
    ] {
        let protocol = protocol(family);
        assert_eq!(protocol["unreadItems"], unread, "{family}");
        assert_eq!(protocol["unreadableCells"]["total"], total, "{family}");
        assert_eq!(protocol["unreadableCells"]["live"], live, "{family}");
    }
    assert_eq!(
        protocol("dotcell-account")["unreadableCells"]["first"]["reason"],
        "dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)"
    );
}
