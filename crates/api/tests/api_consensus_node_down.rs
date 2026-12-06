//! Round 3 after the gate, lane A3, repair: answers with the node down.
//!
//! Item 1 asks the consensus parameters before a route's first store read
//! (their first load is the node's `get_consensus`, asked with no read view
//! pinned). It must not make an answer need them that did not before: with
//! the node down and a router that never loaded them, every route whose ask
//! moved answers exactly what it answers with the parameters loaded, which
//! for these routes and states is what `main`'s code answers (the
//! parameters are used only where `main` used them).

use crate::api_layout_pins::{
    hex32, node_block, plain, Chain, FUND, GENESIS_C, GENESIS_CELLBASE, SECONDARY_EPOCH_REWARD,
};
use crate::common::*;

/// Nothing listens here: the node is down.
const NODE_DOWN: &str = "http://127.0.0.1:9";

/// A transaction hash no store and no node holds.
const UNKNOWN_TX: &str = "0x7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a";

/// Block 1's one transaction (not a cellbase): spends a genesis funding
/// cell into a plain cell.
const SPEND: u16 = 0x0101;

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

/// The API over `domain` with the node down, its consensus parameters
/// `loaded` (asks the node nothing for them) or never loaded.
async fn router(
    domain: &Arc<CkbadgerStore>,
    append: &Arc<CkbadgerStore>,
    node: &TestCkbChain,
    loaded: bool,
) -> axum::Router {
    let mut config = test_config_with_ckb_db_path(
        domain.clone(),
        append.clone(),
        node.path.clone(),
        Some(node.cleanup.clone()),
    );
    config.ckb_rpc_url = NODE_DOWN.to_string();
    if !loaded {
        config.consensus = None;
    }
    create_router(config).await
}

/// With the node down and a router that never loaded the consensus
/// parameters, every route whose ask moved (round 3 after the gate, A3)
/// answers what it answers with them loaded, status and body, in each state
/// where `main`'s code did not use them: a transaction the store lacks
/// (404), a stored transaction's detail that is no cellbase (200), the
/// detail of a transaction the store lacks (the node's lookup fails: 500, the
/// lookup's error), a block, its proposals, its proposal fees and its
/// proposal graph the store lacks (404), and the block list of an empty
/// store (200, no rows). Where `main` used them (a stored transaction, a
/// stored block, the uncle-rate chart computed) it failed with the node
/// down too: not asked here.
#[tokio::test]
async fn with_the_node_down_a_route_needs_the_parameters_only_where_main_did() {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let spend = c.tx(
        SPEND,
        vec![c.input(GENESIS_CELLBASE, 0)],
        vec![plain(FUND - 1, 0x31)],
    );
    let blocks = vec![genesis, c.block(1, 0, vec![spend])];
    let node = seed_ckb_chain(&blocks.iter().map(node_block).collect::<Vec<_>>());
    let (domain, append, _dirs) = stores();
    ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(&domain, &append, &blocks)
        .unwrap();
    let loaded = router(&domain, &append, &node, true).await;
    let never = router(&domain, &append, &node, false).await;
    let stored = hex32(c.tx_hash(SPEND));
    let mut wrong = Vec::new();
    for (path, main_status) in [
        (format!("/transactions/{UNKNOWN_TX}"), StatusCode::NOT_FOUND),
        (format!("/transactions/{stored}/detail"), StatusCode::OK),
        (
            format!("/transactions/{UNKNOWN_TX}/detail"),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
        ("/blocks/999".to_string(), StatusCode::NOT_FOUND),
        ("/blocks/999/proposals".to_string(), StatusCode::NOT_FOUND),
        (
            "/blocks/999/proposal-fees".to_string(),
            StatusCode::NOT_FOUND,
        ),
        ("/graph/proposals/999".to_string(), StatusCode::NOT_FOUND),
    ] {
        let expected = get_json(&loaded, &path).await;
        let answered = get_json(&never, &path).await;
        if expected.0 != main_status {
            wrong.push(format!("{path}: with the parameters loaded: {expected:?}"));
        }
        if answered != expected {
            wrong.push(format!(
                "{path}: never loaded {answered:?}, not main's {expected:?}"
            ));
        }
    }

    // The block list of an empty store.
    let (empty_domain, empty_append, _empty_dirs) = stores();
    let empty_node = seed_ckb_chain(&[]);
    let loaded = router(&empty_domain, &empty_append, &empty_node, true).await;
    let never = router(&empty_domain, &empty_append, &empty_node, false).await;
    let expected = get_json(&loaded, "/blocks?limit=5").await;
    let answered = get_json(&never, "/blocks?limit=5").await;
    if expected.0 != StatusCode::OK {
        wrong.push(format!("/blocks of an empty store, loaded: {expected:?}"));
    }
    if answered != expected {
        wrong.push(format!(
            "/blocks of an empty store: never loaded {answered:?}, not main's {expected:?}"
        ));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
