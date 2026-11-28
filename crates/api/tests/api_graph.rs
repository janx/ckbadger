use crate::common::*;

// ---------------------------------------------------------------------------
// `/graph/proposals/{block_number}` must render the block's WHOLE proposal
// zone. CKB consensus counts the proposal zones of the uncles a block embeds,
// so a proposal borne by an uncle belongs to the main-chain block that embeds
// it — exactly the rule `/transactions/{hash}/lifecycle` settled on in
// 288730bb. Reading only `block.data().proposals()` dropped those proposals
// from the flow graph and undercounted `totalProposals`.
//
// The fixture reproduces the shape of mainnet block 19596440
// (0xa40ca5a66d10144a83f6494108ecb327ef6302590584b85074b44e751c70b2be): own
// proposal zone 0x9fd3b290a9560daa255d + 0x2fbd66af676621b0e1f9, plus the
// embedded uncle 19596438
// (0x0761f11409d71fa7b57c5207089ce01a6dd4740a982fea69c9b7c04e0815bab9) whose
// zone carries 0x7bee57b10784cafcdadf + 0xb7a46a33fedaa8d75a0a. All four
// commit two blocks later, in 19596442.
//
// The short ids themselves are derived from the fixture transactions rather
// than pasted from mainnet: `CkbChainReader::get_block` rebuilds the block
// through `packed::Block::into_view()`, which recomputes every transaction
// hash from its body, so a stored hash cannot be faked. The structure — which
// zone carries which id, and which block commits it — is what this endpoint
// gets wrong, and that is preserved exactly.
// ---------------------------------------------------------------------------

const SOURCE_BLOCK: u64 = 19_596_440;
const UNCLE_BLOCK: u64 = 19_596_438;
const COMMIT_BLOCK: u64 = 19_596_442;

/// Distinct fixture transactions for the commit block, index 0 standing in for
/// the cellbase (no proposal points at it).
///
/// The distinguishing field must live in `raw` — a transaction hash is the
/// hash of `raw` only, so varying witnesses alone yields five identical hashes
/// and therefore one collapsed proposal short id.
fn committed_transactions() -> Vec<ckb_types::core::TransactionView> {
    (0u8..5)
        .map(|i| {
            ckb_types::core::TransactionBuilder::default()
                .header_dep(ckb_types::packed::Byte32::new([i; 32]))
                .build()
        })
        .collect()
}

fn short_id_hex(tx: &ckb_types::core::TransactionView) -> String {
    use ckb_types::prelude::*;
    format!("0x{}", hex::encode(tx.proposal_short_id().as_slice()))
}

fn tx_hash_hex(tx: &ckb_types::core::TransactionView) -> String {
    use ckb_types::prelude::*;
    let hash: [u8; 32] = tx.hash().unpack();
    format!("0x{}", hex::encode(hash))
}

/// One block of the fixture chain: proposal zone, embedded uncles (each with
/// its own proposal zone), and committed transactions.
struct FixtureBlock {
    number: u64,
    proposals: Vec<ckb_types::packed::ProposalShortId>,
    uncles: Vec<(u64, Vec<ckb_types::packed::ProposalShortId>)>,
    transactions: Vec<ckb_types::core::TransactionView>,
}

fn build_fixture_block(spec: &FixtureBlock) -> ckb_types::core::BlockView {
    use ckb_types::core::{BlockBuilder, EpochNumberWithFraction};
    use ckb_types::prelude::*;

    // Non-genesis headers must carry a well-formed epoch (length > index).
    let epoch = EpochNumberWithFraction::new(1, 0, 1800);

    let mut uncle_views = Vec::new();
    for (uncle_number, uncle_proposals) in &spec.uncles {
        let mut uncle = BlockBuilder::default()
            .number(uncle_number.pack())
            .epoch(epoch.pack());
        for id in uncle_proposals {
            uncle = uncle.proposal(id.clone());
        }
        uncle_views.push(uncle.build().as_uncle());
    }

    // Lane Q fix round: a block's first transaction is its cellbase, as on chain (the resolver
    // the graph reads tells a cellbase from a proposed transaction by its index 0).
    let mut builder = BlockBuilder::default()
        .number(spec.number.pack())
        .epoch(epoch.pack())
        .transaction(
            ckb_types::core::TransactionBuilder::default()
                .input(ckb_types::packed::CellInput::new_cellbase_input(
                    spec.number,
                ))
                .build(),
        );
    for id in &spec.proposals {
        builder = builder.proposal(id.clone());
    }
    for uncle in uncle_views {
        builder = builder.uncle(uncle);
    }
    for tx in &spec.transactions {
        builder = builder.transaction(tx.clone());
    }
    builder.build()
}

/// Seed the fixture chain as the indexer leaves it: every height from ten below
/// the first fixture block to the last exists (an empty block where no fixture
/// is), in the store (header, transaction index and hash map) and in a
/// CKB-node-format RocksDB. Lane Q fix round (READ-Q Q3): the graph reads the
/// one resolver, which finds a proposal's transactions in the store's hash map
/// and reads every block of a commitment's proposal range; the fixture held
/// only the named blocks, in the node and as headers.
fn seed_proposal_fixture(specs: &[FixtureBlock]) -> (std::sync::Arc<CkbadgerStore>, TestCkbChain) {
    use ckb_types::prelude::*;

    let store = test_store();
    let first = specs.iter().map(|b| b.number).min().unwrap();
    let last = specs.iter().map(|b| b.number).max().unwrap();
    let blocks: Vec<ckb_types::core::BlockView> = (first.saturating_sub(10).max(1)..=last)
        .map(|number| match specs.iter().find(|b| b.number == number) {
            Some(spec) => build_fixture_block(spec),
            None => build_fixture_block(&FixtureBlock {
                number,
                proposals: vec![],
                uncles: vec![],
                transactions: vec![],
            }),
        })
        .collect();

    let mut batch = StoreBatch::new(store.as_ref());
    for block in &blocks {
        let hash: [u8; 32] = block.hash().unpack();
        let number = block.number() as i64;
        batch.put_block_header(
            number,
            &CachedBlockHeader {
                hash: hash.to_vec(),
                timestamp: 1_700_000_000_000 + number,
                epoch_number: 1,
                epoch_index: 0,
                epoch_length: 1800,
                dao: vec![0; 32],
                transactions_count: block.transactions().len() as i32,
                uncles_count: block.uncles().hashes().len() as i32,
                proposals_count: block.data().proposals().len() as i32,
                compact_target: 0,
                miner_lock_hash: None,
                cycles: None,
                chain_time_ms: 1_700_000_000_000 + number,
            },
        );
        for (index, tx) in block.transactions().iter().enumerate() {
            let tx_hash: [u8; 32] = tx.hash().unpack();
            batch.put_tx_index(
                number,
                index as i32,
                &TxIndexEntry {
                    tx_hash,
                    is_cellbase: index == 0,
                    timestamp: 1_700_000_000_000 + number,
                    inputs_count: tx.inputs().len() as i16,
                    outputs_count: tx.outputs().len() as i16,
                    fee: 0,
                    tx_size: tx.data().as_slice().len() as i32,
                    cycles: None,
                    semantic_tags: 0,
                },
            );
            batch.put_tx_hash_map(&tx_hash, number, index as i32);
        }
    }
    batch.commit().unwrap();

    let chain = seed_ckb_chain(&blocks);
    (store, chain)
}

async fn proposal_graph(specs: &[FixtureBlock], block_number: u64) -> serde_json::Value {
    let (store, chain) = seed_proposal_fixture(specs);
    let config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/graph/proposals/{block_number}")).await;
    assert_eq!(status, StatusCode::OK);
    json
}

fn proposal_nodes(json: &serde_json::Value) -> Vec<&serde_json::Value> {
    json["nodes"]
        .as_array()
        .expect("nodes array")
        .iter()
        .filter(|n| n["nodeType"] == "proposal")
        .collect()
}

fn proposal_node<'a>(json: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
    proposal_nodes(json)
        .into_iter()
        .find(|n| n["data"]["proposalId"] == id)
        .unwrap_or_else(|| panic!("no proposal node for {id} in {json}"))
}

#[tokio::test]
async fn test_proposal_graph_honours_uncle_proposal_zone() {
    let txs = committed_transactions();
    // Mirrors mainnet: two ids proposed directly, two carried by the uncle.
    let main_zone = vec![txs[1].proposal_short_id(), txs[3].proposal_short_id()];
    let uncle_zone = vec![txs[2].proposal_short_id(), txs[4].proposal_short_id()];

    let specs = vec![
        FixtureBlock {
            number: SOURCE_BLOCK,
            proposals: main_zone,
            uncles: vec![(UNCLE_BLOCK, uncle_zone)],
            transactions: vec![],
        },
        FixtureBlock {
            number: COMMIT_BLOCK,
            proposals: vec![],
            uncles: vec![],
            transactions: txs.clone(),
        },
    ];
    let json = proposal_graph(&specs, SOURCE_BLOCK).await;

    assert_eq!(
        json["metadata"]["totalProposals"], 4,
        "the block's proposal zone is its own 2 ids plus the 2 its uncle carries, got {json}"
    );
    assert_eq!(json["metadata"]["committedCount"], 4);
    assert_eq!(proposal_nodes(&json).len(), 4);

    // Uncle-borne proposals are attributed to the embedding main-chain block,
    // with the uncle named explicitly.
    let uncle_borne = proposal_node(&json, &short_id_hex(&txs[2]));
    // re-pinned (lane Q fix round, READ-Q Q3): a proposal node lists every transaction its id
    // names (`commitments`), the one resolver's; the values are the ones the node held
    let commitment = &uncle_borne["data"]["commitments"][0];
    assert_eq!(commitment["txHash"], tx_hash_hex(&txs[2]));
    assert_eq!(commitment["commitBlock"], COMMIT_BLOCK);
    assert_eq!(commitment["distance"], (COMMIT_BLOCK - SOURCE_BLOCK) as i64);
    assert_eq!(commitment["inWindow"], true);
    assert_eq!(commitment["committedOn"], serde_json::Value::Null);
    assert_eq!(
        uncle_borne["data"]["proposedInUncle"]["blockNumber"],
        UNCLE_BLOCK
    );

    // Directly proposed ids carry no uncle attribution.
    assert_eq!(
        proposal_node(&json, &short_id_hex(&txs[1]))["data"]["proposedInUncle"],
        serde_json::Value::Null,
        "a directly proposed id must not name an uncle"
    );

    assert_eq!(
        json["nodes"][0]["data"]["proposalsCount"], 4,
        "the source-block node must count the whole zone"
    );

    // Every proposal links out of the source block and into the commit block.
    let links = json["links"].as_array().expect("links array");
    assert_eq!(
        links.iter().filter(|l| l["linkType"] == "proposes").count(),
        4
    );
    assert_eq!(
        links.iter().filter(|l| l["linkType"] == "commits").count(),
        4
    );
    let commit_node = json["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["nodeType"] == "commit_block")
        .expect("commit block node");
    assert_eq!(commit_node["data"]["committedCount"], 4);
}

#[tokio::test]
async fn test_proposal_graph_prefers_main_zone_over_uncle_for_same_id() {
    // A block may propose an id directly AND embed an uncle that proposes it.
    // The block's own zone owns the attribution, and the id renders once.
    let txs = committed_transactions();
    let id = txs[1].proposal_short_id();

    let specs = vec![
        FixtureBlock {
            number: SOURCE_BLOCK,
            proposals: vec![id.clone()],
            uncles: vec![(UNCLE_BLOCK, vec![id])],
            transactions: vec![],
        },
        FixtureBlock {
            number: COMMIT_BLOCK,
            proposals: vec![],
            uncles: vec![],
            transactions: txs.clone(),
        },
    ];
    let json = proposal_graph(&specs, SOURCE_BLOCK).await;

    assert_eq!(json["metadata"]["totalProposals"], 1);
    assert_eq!(proposal_nodes(&json).len(), 1);
    assert_eq!(
        proposal_node(&json, &short_id_hex(&txs[1]))["data"]["proposedInUncle"],
        serde_json::Value::Null
    );
}

#[tokio::test]
async fn test_proposal_graph_dedups_ids_shared_by_two_uncles() {
    // Two embedded uncles can carry the same short id. It is one proposal in
    // the block's zone; the first uncle in embedding order names it.
    let txs = committed_transactions();
    let id = txs[2].proposal_short_id();

    let specs = vec![
        FixtureBlock {
            number: SOURCE_BLOCK,
            proposals: vec![],
            uncles: vec![(UNCLE_BLOCK, vec![id.clone()]), (UNCLE_BLOCK - 1, vec![id])],
            transactions: vec![],
        },
        FixtureBlock {
            number: COMMIT_BLOCK,
            proposals: vec![],
            uncles: vec![],
            transactions: txs.clone(),
        },
    ];
    let json = proposal_graph(&specs, SOURCE_BLOCK).await;

    assert_eq!(json["metadata"]["totalProposals"], 1);
    assert_eq!(proposal_nodes(&json).len(), 1);
    assert_eq!(
        proposal_node(&json, &short_id_hex(&txs[2]))["data"]["proposedInUncle"]["blockNumber"],
        UNCLE_BLOCK
    );
}

#[tokio::test]
async fn test_proposal_graph_without_uncles_is_unchanged() {
    // Control: the ordinary uncle-free case keeps reporting exactly the block's
    // own proposal zone, and passes on both revisions.
    let txs = committed_transactions();
    let specs = vec![
        FixtureBlock {
            number: SOURCE_BLOCK,
            proposals: vec![txs[1].proposal_short_id(), txs[3].proposal_short_id()],
            uncles: vec![],
            transactions: vec![],
        },
        FixtureBlock {
            number: COMMIT_BLOCK,
            proposals: vec![],
            uncles: vec![],
            transactions: txs.clone(),
        },
    ];
    let json = proposal_graph(&specs, SOURCE_BLOCK).await;

    assert_eq!(json["metadata"]["totalProposals"], 2);
    assert_eq!(json["metadata"]["committedCount"], 2);
    assert_eq!(proposal_nodes(&json).len(), 2);
}

// ---------------------------------------------------------------------------
// The graph on the one resolver (lane Q fix round, READ-Q Q3; POSTMORTEM
// API-012): a proposal node states every transaction its id names, inside the
// window or outside it, and on which other block's proposal, as the block
// page's rows do; only commitments inside the +2..=+10 window are linked to
// commit blocks and counted in `committedCount`.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn proposal_graph_links_the_commitments_inside_the_window_and_states_the_others() {
    // Lane Q fix round (READ-Q Q3): the graph reads the one resolver. It pinned the window scan's
    // own rules (first match in the window wins, a gap skipped, the same transaction committed
    // twice, transactions at +1 and +11 that no block in their range proposed): states no chain
    // holds, the scan gone. On a chain that holds: 440 proposes a, b, c and d; a and b commit in
    // 443, inside its window; d was proposed by 439 too and commits in 441, before 440's window
    // opened; c is proposed again by 445 and commits in 451, after the window closed.
    let txs = committed_transactions();
    let (tx_a, tx_b, tx_c, tx_d) = (&txs[1], &txs[2], &txs[3], &txs[4]);
    let block = |number: u64, proposals: Vec<_>, transactions: Vec<_>| FixtureBlock {
        number,
        proposals,
        uncles: vec![],
        transactions,
    };
    let specs = vec![
        block(439, vec![tx_d.proposal_short_id()], vec![]),
        block(
            440,
            vec![
                tx_a.proposal_short_id(),
                tx_b.proposal_short_id(),
                tx_c.proposal_short_id(),
                tx_d.proposal_short_id(),
            ],
            vec![],
        ),
        block(441, vec![], vec![tx_d.clone()]),
        block(443, vec![], vec![tx_a.clone(), tx_b.clone()]),
        block(445, vec![tx_c.proposal_short_id()], vec![]),
        block(451, vec![], vec![tx_c.clone()]),
    ];
    let json = proposal_graph(&specs, 440).await;

    assert_eq!(json["metadata"]["totalProposals"], 4, "got {json}");
    assert_eq!(
        json["metadata"]["committedCount"], 2,
        "only tx_a and tx_b commit inside the +2..=+10 window, got {json}"
    );
    assert_eq!(
        json["metadata"]["commitmentWindow"]["earliestCommitBlock"],
        442
    );
    assert_eq!(
        json["metadata"]["commitmentWindow"]["latestCommitBlock"],
        450
    );

    let commitments = |tx: &ckb_types::core::TransactionView| {
        proposal_node(&json, &short_id_hex(tx))["data"]["commitments"].clone()
    };
    let inside = |tx, block: i64, distance: i64| {
        serde_json::json!([{
            "txHash": tx_hash_hex(tx), "commitBlock": block, "distance": distance,
            "inWindow": true, "committedOn": null,
        }])
    };
    assert_eq!(commitments(tx_a), inside(tx_a, 443, 3));
    assert_eq!(commitments(tx_b), inside(tx_b, 443, 3));
    // committed outside the window, each on the other block's proposal, as the block page says
    assert_eq!(
        commitments(tx_d),
        serde_json::json!([{
            "txHash": tx_hash_hex(tx_d), "commitBlock": 441, "distance": 1, "inWindow": false,
            "committedOn": { "blockNumber": 439, "uncle": null },
        }])
    );
    assert_eq!(
        commitments(tx_c),
        serde_json::json!([{
            "txHash": tx_hash_hex(tx_c), "commitBlock": 451, "distance": 11, "inWindow": false,
            "committedOn": { "blockNumber": 445, "uncle": null },
        }])
    );
    assert_eq!(proposal_nodes(&json).len(), 4);

    // Exactly one commit-block node (443), carrying the two commitments inside the window.
    let commit_nodes: Vec<_> = json["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["nodeType"] == "commit_block")
        .collect();
    assert_eq!(commit_nodes.len(), 1, "got {json}");
    assert_eq!(commit_nodes[0]["data"]["blockNumber"], 443);
    assert_eq!(commit_nodes[0]["data"]["committedCount"], 2);
}

// ---------------------------------------------------------------------------
// The commitment window is the chain's consensus `tx_proposal_window`, read
// from the node's `get_consensus` — not a mainnet constant. A chain whose
// window differs (devnet / custom spec) must see its own window.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_proposal_graph_window_comes_from_node_consensus() {
    let txs = committed_transactions();
    let specs = vec![FixtureBlock {
        number: SOURCE_BLOCK,
        proposals: vec![txs[1].proposal_short_id()],
        uncles: vec![],
        transactions: vec![],
    }];
    let (store, chain) = seed_proposal_fixture(&specs);
    let server = MockServer::start().await;
    let mut consensus = mainnet_get_consensus_result();
    consensus["tx_proposal_window"] = serde_json::json!({ "closest": "0x3", "farthest": "0xc" });
    mount_consensus_rpc(&server, consensus).await;

    let mut config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    config.ckb_rpc_url = server.uri();
    // Production wiring: nothing preloaded, the API asks the node.
    config.consensus = None;
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/graph/proposals/{SOURCE_BLOCK}")).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    let window = &json["metadata"]["commitmentWindow"];
    assert_eq!(window["close"], 3);
    assert_eq!(window["far"], 12);
    assert_eq!(window["earliestCommitBlock"], SOURCE_BLOCK + 3);
    assert_eq!(window["latestCommitBlock"], SOURCE_BLOCK + 12);
}

#[tokio::test]
async fn test_proposal_graph_fails_when_node_cannot_report_consensus() {
    let specs = vec![FixtureBlock {
        number: SOURCE_BLOCK,
        proposals: vec![],
        uncles: vec![],
        transactions: vec![],
    }];
    let (store, chain) = seed_proposal_fixture(&specs);
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({ "method": "get_consensus" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": { "code": -32000, "message": "node is starting" }
        })))
        .mount(&server)
        .await;

    let mut config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    config.ckb_rpc_url = server.uri();
    config.consensus = None;
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/graph/proposals/{SOURCE_BLOCK}")).await;
    assert_eq!(
        status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "no hardcoded window may stand in for the node's, got {json}"
    );
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("get_consensus"), "{message}");
}

/// Fix round, finding 8: a transaction the index holds but the node store
/// does not is a broken invariant. The transaction graph answers an internal
/// error naming it, as every other node store caller does; before, it drew
/// the transaction with no inputs and no outputs.
#[tokio::test]
async fn tx_graph_fails_when_the_node_lacks_an_indexed_transaction() {
    let tx_hash = [0x77; 32];
    let store = test_store();
    insert_committed_transaction(&store, &tx_hash);
    let chain = seed_ckb_chain(&[]);
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path,
        Some(chain.cleanup),
    ))
    .await;

    let (status, json) = get_json(
        &app,
        &format!("/graph/transaction/0x{}", hex::encode(tx_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    assert!(
        message.contains(&format!(
            "transaction 0x{} is indexed but not in the node DB",
            hex::encode(tx_hash)
        )),
        "{message}"
    );
}

/// Fix round, finding 11: a block the graph reads whose node number-index row
/// cannot be read fails the proposals graph (it was the window block 443;
/// with the one resolver the commitment is the store's, and the node blocks
/// read are those of its proposal range).
#[tokio::test]
async fn proposal_graph_fails_on_an_unreadable_window_block_index_row() {
    let txs = committed_transactions();
    let tx_a = &txs[1];
    let specs = vec![
        FixtureBlock {
            number: 440,
            proposals: vec![tx_a.proposal_short_id()],
            uncles: vec![],
            transactions: vec![],
        },
        FixtureBlock {
            number: 443,
            proposals: vec![],
            uncles: vec![],
            transactions: vec![tx_a.clone()],
        },
    ];
    let (store, chain) = seed_proposal_fixture(&specs);
    let hash_441 = store.get_block_header(441).unwrap().unwrap().hash;
    {
        let mut options = Options::default();
        options.create_missing_column_families(true);
        let descriptors: Vec<ColumnFamilyDescriptor> = (0..=18)
            .map(|index| ColumnFamilyDescriptor::new(index.to_string(), Options::default()))
            .collect();
        let db = DB::open_cf_descriptors(&options, &chain.path, descriptors).unwrap();
        let proposals = db.cf_handle("7").unwrap();
        // re-pinned (lane Q fix round): the commitment of tx_a in 443 is the store's; the node's
        // blocks read are those of its proposal range, 433..=441, 441 the one made unreadable.
        // Re-pinned again (second fix round, READ-Q2 Q2-7): a range block is read by the store's
        // hash, never through the node's number index, so the row made unreadable is the one the
        // read touches, 441's proposals row
        db.put_cf(&proposals, &hash_441, [1, 2, 3]).unwrap();
        db.flush_cf(&proposals).unwrap();
    }
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    ))
    .await;

    let (status, json) = get_json(&app, "/graph/proposals/440").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    assert!(
        message.contains("canonical block 441: CKB node store read failed"),
        "{message}"
    );
}

/// Lane Q, second fix round (READ-Q2 Q2-4): without the node reader a
/// block's proposal zone is unknown, and unknown is not zero: the graph
/// answers the error the three other proposal routes answer, naming the
/// configuration, where it answered 200 with `totalProposals: 0` and no
/// proposal (POSTMORTEM API-012, API-013).
#[tokio::test]
async fn proposal_graph_without_the_node_reader_names_the_missing_configuration() {
    let store = test_store();
    seed_block_headers_at(&store, &[(SOURCE_BLOCK as i64, 1_700_000_000_000)]);
    let app = create_router_without_warmup(test_config(store));
    let (status, json) = get_json(&app, &format!("/graph/proposals/{SOURCE_BLOCK}")).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("configure ckb_db_path"), "{message}");
    assert!(message.contains(&SOURCE_BLOCK.to_string()), "{message}");
}
