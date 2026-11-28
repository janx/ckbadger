use crate::common::*;

#[tokio::test]
async fn test_blocks_list_empty_db() {
    let store = test_store();
    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/blocks")
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn block_list_requires_node_evidence_instead_of_zero_header_fields() {
    let store = test_store();
    seed_proposer_header(&store, 440, &[0x44; 32]);
    let app = create_router_without_warmup(test_config(store));
    let (status, json) = get_json(&app, "/blocks").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"].as_str().unwrap().contains("ckb_db_path"),
        "{json}"
    );
}

#[tokio::test]
async fn block_fee_stats_preserve_rates_above_ieee_safe_integer() {
    let store = test_store();
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        7,
        &CachedBlockHeader {
            hash: vec![0x77; 32],
            timestamp: 1_700_000_000_000,
            epoch_number: 1,
            epoch_index: 0,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: 2,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0x1e083126,
            miner_lock_hash: None,
            cycles: Some(100),
            chain_time_ms: 1_700_000_000_000,
        },
    );
    for (index, fee) in [(0, 9_007_199_254_740_993i64), (1, 1i64)] {
        batch.put_tx_index(
            7,
            index,
            &TxIndexEntry {
                tx_hash: [index as u8; 32],
                is_cellbase: false,
                timestamp: 1_700_000_000_000,
                inputs_count: 1,
                outputs_count: 1,
                fee,
                tx_size: 996,
                cycles: Some(50),
                semantic_tags: 0,
            },
        );
    }
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, "/blocks/7/fee-stats").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["maxFeeRate"], "9007199254740993.00");
    assert_eq!(json["minFeeRate"], "1.00");
    assert_eq!(json["avgFeeRate"], "4503599627370497.00");
}

#[tokio::test]
async fn block_fee_stats_without_fee_sample_are_null() {
    let store = test_store();
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        8,
        &CachedBlockHeader {
            hash: vec![0x88; 32],
            timestamp: 1_700_000_000_000,
            epoch_number: 1,
            epoch_index: 0,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0x1e083126,
            miner_lock_hash: None,
            cycles: Some(0),
            chain_time_ms: 1_700_000_000_000,
        },
    );
    batch.put_tx_index(
        8,
        0,
        &TxIndexEntry {
            tx_hash: [0x88; 32],
            is_cellbase: true,
            timestamp: 1_700_000_000_000,
            inputs_count: 0,
            outputs_count: 1,
            fee: 0,
            tx_size: 100,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, "/blocks/8/fee-stats").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(json["avgFeeRate"].is_null());
    assert!(json["minFeeRate"].is_null());
    assert!(json["maxFeeRate"].is_null());
}

#[tokio::test]
async fn test_get_block_includes_hardfork_activation() {
    let core_store = test_store();
    let append_only_store = test_append_only_store();
    core_store
        .put_epoch_stats(
            5414,
            &EpochStats {
                epoch_number: 5414,
                start_block: 8_775_638,
                end_block: None,
                blocks_count: 1800,
                length: 1800,
                start_timestamp: chrono::Utc::now(),
                end_timestamp: None,
                transactions_count: 0,
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(core_store.as_ref());
    batch.put_block_header(
        8_775_638,
        &CachedBlockHeader {
            hash: vec![0x11; 32],
            timestamp: 1_700_000_000_000,
            epoch_number: 5414,
            epoch_index: 7,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_000_000,
        },
    );
    batch.commit().unwrap();

    // The detail asks the node for the block's reward; this fixture block is
    // not finalized there.
    let server = MockServer::start().await;
    mount_block_economic_state_not_finalized(&server).await;
    let mut config = test_config_with_append_only(core_store, append_only_store);
    config.ckb_rpc_url = server.uri();
    let config = attach_block_evidence(config, &[8_775_638]);
    let app = create_router(config).await;
    let request = Request::builder()
        .uri("/api/v1/blocks/8775638")
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["number"], 8_775_638);
    assert_eq!(json["hardforkActivation"]["id"], "mirana-2021");
    assert_eq!(json["hardforkActivation"]["shortName"], "Mirana");
    assert_eq!(json["hardforkActivation"]["activationEpoch"], 5414);
    assert_eq!(
        json["hardforkActivation"]["resources"][0]["label"],
        "CKB2021"
    );
    assert_eq!(
        json["hardforkActivation"]["resources"][0]["url"],
        "https://github.com/nervosnetwork/rfcs/blob/master/rfcs/0037-ckb2021/0037-ckb2021.md"
    );
}

#[tokio::test]
async fn test_blocks_list_includes_hardfork_activation() {
    let core_store = test_store();
    let append_only_store = test_append_only_store();
    core_store
        .put_epoch_stats(
            5414,
            &EpochStats {
                epoch_number: 5414,
                start_block: 8_775_638,
                end_block: None,
                blocks_count: 1800,
                length: 1800,
                start_timestamp: chrono::Utc::now(),
                end_timestamp: None,
                transactions_count: 0,
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(core_store.as_ref());
    batch.put_block_header(
        8_775_639,
        &CachedBlockHeader {
            hash: vec![0x22; 32],
            timestamp: 1_700_000_010_000,
            epoch_number: 5414,
            epoch_index: 8,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: 2,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_010_000,
        },
    );
    batch.put_block_header(
        8_775_638,
        &CachedBlockHeader {
            hash: vec![0x11; 32],
            timestamp: 1_700_000_000_000,
            epoch_number: 5414,
            epoch_index: 7,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_000_000,
        },
    );
    batch.commit().unwrap();

    let server = MockServer::start().await;
    mount_block_economic_state_not_finalized(&server).await;
    let mut config = test_config_with_append_only(core_store, append_only_store);
    config.ckb_rpc_url = server.uri();
    let config = attach_block_evidence(config, &[8_775_638, 8_775_639]);
    let app = create_router(config).await;
    let request = Request::builder()
        .uri("/api/v1/blocks?limit=2")
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let rows = json["data"].as_array().expect("block rows");
    assert_eq!(rows.len(), 2);

    let activation_row = rows
        .iter()
        .find(|row| row["number"].as_i64() == Some(8_775_638))
        .expect("activation block row");
    assert_eq!(activation_row["hardforkActivation"]["id"], "mirana-2021");
    assert_eq!(
        activation_row["hardforkActivation"]["shortName"],
        serde_json::Value::from("Mirana")
    );
    assert_eq!(
        activation_row["hardforkActivation"]["resources"][0]["label"],
        serde_json::Value::from("CKB2021")
    );

    let normal_row = rows
        .iter()
        .find(|row| row["number"].as_i64() == Some(8_775_639))
        .expect("non-activation block row");
    assert_eq!(normal_row["hardforkActivation"], serde_json::Value::Null);
}

#[tokio::test]
async fn test_block_not_found() {
    let store = test_store();
    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/blocks/999999999")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_block_fee_stats_uses_serialized_size_in_block_denominator() {
    let store = test_store();
    // Seeds block 321 with one non-cellbase tx: fee=1234, molecule size=222.
    insert_committed_transaction(&store, &[0xabu8; 32]);
    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/blocks/321/fee-stats")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["blockNumber"], 321);
    assert_eq!(json["transactionCount"], 1);
    // Sizes and fee rates are served on ONE convention: the serialized size in
    // block (molecule + 4), matching the node, explorer, and wallet. Reporting
    // molecule sizes here while dividing by molecule + 4 made `totalSize`
    // disagree with the summed per-tx `txSize` and made every client-side
    // `fee / size` disagree with the served fee rate.
    assert_eq!(json["totalSize"], 226);
    // re-pinned for lane exactness, part B4: 1,234 shannons × 1,000 over 226 bytes is
    // 5,460.176…, cut at two places 5460.17 (it was half up, 5460.18)
    for field in ["avgFeeRate", "minFeeRate", "maxFeeRate"] {
        assert_eq!(
            json[field], "5460.17",
            "{field} must use serialized_size_in_block"
        );
    }
}

// ---------------------------------------------------------------------------
// Audited bug (2026-08-01 night, agent C extremes): /blocks/{id}/proposals
// hardcoded committedTxHash/committedBlockNumber to null while the sibling
// /graph/proposals/{block_number} endpoint resolved the very same commitments
// by scanning the NC-Max commit window (+2..+10). Same fact, two endpoints,
// one lied (mainnet block 11,988,763: 1,500 proposals, 1,410 committed, all
// reported null). Both endpoints must resolve through ONE shared helper.
// ---------------------------------------------------------------------------

/// Distinct fixture transactions (the distinguishing field must live in `raw`:
/// a tx hash covers only `raw`, so witness-only variation would collapse the
/// proposal short ids).
fn proposal_fixture_txs(count: u8) -> Vec<ckb_types::core::TransactionView> {
    (0..count)
        .map(|i| {
            ckb_types::core::TransactionBuilder::default()
                .header_dep(ckb_types::packed::Byte32::new([i; 32]))
                .build()
        })
        .collect()
}

fn build_proposal_block(
    number: u64,
    proposals: &[ckb_types::packed::ProposalShortId],
    transactions: &[ckb_types::core::TransactionView],
) -> ckb_types::core::BlockView {
    use ckb_types::prelude::*;
    let epoch = ckb_types::core::EpochNumberWithFraction::new(1, 0, 1800);
    let mut builder = ckb_types::core::BlockBuilder::default()
        .number(number.pack())
        .epoch(epoch.pack());
    for id in proposals {
        builder = builder.proposal(id.clone());
    }
    for tx in transactions {
        builder = builder.transaction(tx.clone());
    }
    builder.build()
}

#[tokio::test]
async fn test_block_proposals_resolve_commitments_inside_their_window() {
    use ckb_types::prelude::*;

    let txs = proposal_fixture_txs(2);
    let (tx_a, tx_b) = (&txs[0], &txs[1]);
    // A short id no transaction in the window matches: honest null (the window
    // beyond the seeded blocks simply does not exist yet).
    let unknown_id = ckb_types::packed::ProposalShortId::new([0x5A; 10]);

    // Lane Q (polish batch 4): the commitments are the store's canonical
    // transactions, and the proposal range of each is read whole, so the chain
    // is a canonical one, every height from 430 to the tip 445 (it held only
    // the node's 440, 442 and 445 and the store's 440 header). The assertions
    // are as they were.
    let (store, chain) =
        seed_canonical_chain(
            430..=445,
            &Default::default(),
            |number, builder| match number {
                440 => builder
                    .proposal(tx_a.proposal_short_id())
                    .proposal(tx_b.proposal_short_id())
                    .proposal(unknown_id.clone()),
                // tx_a commits at the window's close edge (+2), tx_b mid-window (+5).
                442 => builder.transaction(tx_a.clone()),
                445 => builder.transaction(tx_b.clone()),
                _ => builder,
            },
        );
    let app = canonical_chain_router(store, chain).await;

    let (status, json) = get_json(&app, "/blocks/440/proposals").await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    let proposals = json["proposals"].as_array().expect("proposals array");
    assert_eq!(proposals.len(), 3);

    let tx_a_hash: [u8; 32] = tx_a.hash().unpack();
    let tx_b_hash: [u8; 32] = tx_b.hash().unpack();

    assert_eq!(proposals[0]["proposalIndex"], 0);
    assert_eq!(
        proposals[0]["proposalId"],
        format!("0x{}", hex::encode(tx_a.proposal_short_id().as_slice()))
    );
    // re-pinned (lane Q fix round, READ-Q Q1): a row lists every transaction its id names
    // (`commitments`), each with its block and whether inside the window; the values are the
    // ones the old fields held
    assert_eq!(
        proposals[0]["commitments"],
        serde_json::json!([commitment(&tx_a_hash, 442, true, serde_json::Value::Null)]),
        "the commit-window resolution must populate this row, got {json}"
    );

    assert_eq!(proposals[1]["proposalIndex"], 1);
    assert_eq!(
        proposals[1]["commitments"],
        serde_json::json!([commitment(&tx_b_hash, 445, true, serde_json::Value::Null)])
    );

    assert_eq!(proposals[2]["proposalIndex"], 2);
    assert_eq!(
        proposals[2]["proposalId"],
        format!("0x{}", hex::encode([0x5A; 10]))
    );
    assert_eq!(
        proposals[2]["commitments"],
        serde_json::json!([]),
        "a proposal no indexed transaction committed lists none — honest data, not a fallback"
    );
}

// ---------------------------------------------------------------------------
// /blocks/{id}/proposals must serve the block's WHOLE proposal zone — its own
// proposals plus those of the uncles it embeds, exactly what CKB consensus
// (`BlockView::union_proposal_ids`) and `/graph/proposals` count — and must
// fail fast instead of answering `[]` when it cannot read the zone.
// ---------------------------------------------------------------------------

fn seed_proposer_header(store: &Arc<CkbadgerStore>, number: i64, hash: &[u8]) {
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        number,
        &CachedBlockHeader {
            hash: hash.to_vec(),
            timestamp: 1_700_000_000_000,
            epoch_number: 1,
            epoch_index: 0,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: 0,
            uncles_count: 1,
            proposals_count: 1,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_000_000,
        },
    );
    batch.commit().unwrap();
}

#[tokio::test]
async fn test_block_proposals_include_uncle_proposals() {
    use ckb_types::prelude::*;

    let txs = proposal_fixture_txs(2);
    let (tx_own, tx_uncle) = (&txs[0], &txs[1]);
    let uncle_unknown = ckb_types::packed::ProposalShortId::new([0x6B; 10]);

    // Lane Q (polish batch 4): a canonical chain 430..=445 in the node and the
    // store, as the route reads it (see the test above); assertions as they were.
    let uncle = uncle_carrying(439, &[tx_uncle.proposal_short_id(), uncle_unknown]);
    let uncle_hash: [u8; 32] = uncle.hash().unpack();
    let (store, chain) =
        seed_canonical_chain(
            430..=445,
            &Default::default(),
            |number, builder| match number {
                440 => builder
                    .proposal(tx_own.proposal_short_id())
                    .uncle(uncle.clone()),
                443 => builder
                    .transaction(tx_own.clone())
                    .transaction(tx_uncle.clone()),
                _ => builder,
            },
        );
    let app = canonical_chain_router(store, chain).await;

    let (status, json) = get_json(&app, "/blocks/440/proposals").await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    let proposals = json["proposals"].as_array().expect("proposals array");
    assert_eq!(
        proposals.len(),
        3,
        "the zone is the block's own proposal plus the uncle's two, got {json}"
    );

    assert_eq!(proposals[0]["proposalIndex"], 0);
    assert_eq!(proposals[0]["uncle"], serde_json::Value::Null);
    assert_eq!(proposals[0]["commitments"][0]["blockNumber"], 443);

    let uncle =
        serde_json::json!({ "number": 439, "hash": format!("0x{}", hex::encode(uncle_hash)) });
    assert_eq!(proposals[1]["proposalIndex"], 1);
    assert_eq!(
        proposals[1]["proposalId"],
        format!("0x{}", hex::encode(tx_uncle.proposal_short_id().as_slice()))
    );
    assert_eq!(proposals[1]["uncle"], uncle);
    let tx_uncle_hash: [u8; 32] = tx_uncle.hash().unpack();
    assert_eq!(
        proposals[1]["commitments"],
        serde_json::json!([commitment(
            &tx_uncle_hash,
            443,
            true,
            serde_json::Value::Null
        )])
    );

    assert_eq!(proposals[2]["proposalIndex"], 2);
    assert_eq!(proposals[2]["uncle"], uncle);
    assert_eq!(proposals[2]["commitments"], serde_json::json!([]));
}

#[tokio::test]
async fn test_block_proposals_fail_without_chain_reader() {
    let store = test_store();
    seed_proposer_header(&store, 440, &[0x44; 32]);
    // `test_app_state` opens no CKB node reader.
    let app = create_router_without_warmup(test_config(store));

    let (status, json) = get_json(&app, "/blocks/440/proposals").await;
    assert_eq!(
        status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "without the node DB the proposals are unknown, not empty, got {json}"
    );
    assert!(
        json["message"].as_str().unwrap().contains("ckb_db_path"),
        "{json}"
    );
}

#[tokio::test]
async fn test_block_proposals_fail_when_node_lacks_block() {
    let store = test_store();
    seed_proposer_header(&store, 440, &[0x44; 32]);
    // An (empty) node DB is opened, but it does not hold block 440.
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, "/blocks/440/proposals").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "got {json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("440"), "{message}");
    assert!(
        message.contains(&format!("0x{}", hex::encode([0x44u8; 32]))),
        "{message}"
    );
}

#[tokio::test]
async fn test_block_proposals_unknown_block_is_not_found() {
    let app = create_router(test_config(test_store())).await;
    let (status, json) = get_json(&app, "/blocks/440/proposals").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "got {json}");
}

// ---------------------------------------------------------------------------
// The block detail's mining reward used to swallow every failure into
// `miningRewardTxHash: null`: a malformed `finalized_at`
// (`hex::decode(..).ok()?`), a wrong-length one (`return None`), no node
// reader (`ckb_store?`). A malformed node answer is an error. A valid finalizing
// block not yet indexed is pending; once indexed its cellbase is resolved solely
// through the domain index, independent of the optional node reader.
// ---------------------------------------------------------------------------

/// A block whose cellbase (index 0) pays an earlier block's reward.
fn build_finalizing_block(number: u64) -> ckb_types::core::BlockView {
    use ckb_types::prelude::*;
    let cellbase = ckb_types::core::TransactionBuilder::default()
        .input(ckb_types::packed::CellInput::new_cellbase_input(number))
        .output(ckb_types::packed::CellOutput::new_builder().build())
        .output_data(ckb_types::bytes::Bytes::new().pack())
        .build();
    build_proposal_block(number, &[], &[cellbase])
}

fn seed_finalizing_index(store: &Arc<CkbadgerStore>, block: &ckb_types::core::BlockView) {
    use ckb_types::prelude::*;
    let hash: [u8; 32] = block.hash().unpack();
    seed_proposer_header(store, block.number() as i64, &hash);
    let mut batch = ckbadger_store::StoreBatch::new(store);
    batch.put_tx_index(
        block.number() as i64,
        0,
        &ckbadger_store::TxIndexEntry {
            tx_hash: block.transactions()[0].hash().unpack(),
            is_cellbase: true,
            timestamp: 1_700_000_000_000,
            inputs_count: 0,
            outputs_count: 1,
            fee: 0,
            tx_size: 100,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.commit().unwrap();
}

#[tokio::test]
async fn block_detail_requires_node_evidence_even_when_reward_is_indexed() {
    let finalizing = build_finalizing_block(511);
    let store = test_store();
    seed_proposer_header(&store, 500, &[0x50; 32]);
    seed_finalizing_index(&store, &finalizing);
    let server = MockServer::start().await;
    mount_block_economic_state_rpc(
        &server,
        &[(
            &format!("0x{}", hex::encode([0x50; 32])),
            &format!("0x{}", hex::encode(finalizing.hash().raw_data())),
        )],
    )
    .await;
    let mut config = test_config(store);
    config.ckb_db_path = "/nonexistent/ckbadger-review-node-db".into();
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;
    let (status, json) = get_json(&app, "/blocks/500").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"].as_str().unwrap().contains("ckb_db_path"),
        "{json}"
    );
}

#[tokio::test]
async fn test_mining_reward_names_the_finalizing_cellbase() {
    use ckb_types::prelude::*;

    let finalizing = build_finalizing_block(511);
    let finalizing_hash: [u8; 32] = finalizing.hash().unpack();
    let cellbase_hash: [u8; 32] = finalizing.transactions()[0].hash().unpack();

    let store = test_store();
    seed_proposer_header(&store, 500, &[0x50; 32]);
    seed_finalizing_index(&store, &finalizing);
    let chain = seed_ckb_chain(&[finalizing]);
    let server = MockServer::start().await;
    mount_block_economic_state_rpc(
        &server,
        &[(
            &format!("0x{}", hex::encode([0x50u8; 32])),
            &format!("0x{}", hex::encode(finalizing_hash)),
        )],
    )
    .await;
    let mut config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    config.ckb_rpc_url = server.uri();
    let config = attach_block_evidence(config, &[500]);
    let app = create_router(config).await;

    let (status, json) = get_json(&app, "/blocks/500").await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    // primary + secondary + committed + proposal of the fixture reward.
    assert_eq!(
        json["miningReward"],
        BLOCK_ECONOMIC_STATE_REWARD_TOTAL.to_string()
    );
    assert_eq!(
        json["miningRewardTxHash"],
        format!("0x{}", hex::encode(cellbase_hash))
    );
}

#[tokio::test]
async fn test_mining_reward_bad_finalized_at_is_error() {
    let store = test_store();
    seed_proposer_header(&store, 500, &[0x50; 32]);
    let server = MockServer::start().await;
    // A 2-byte `finalized_at` names no block.
    mount_block_economic_state_rpc(
        &server,
        &[(&format!("0x{}", hex::encode([0x50u8; 32])), "0x1234")],
    )
    .await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let config = attach_block_evidence(config, &[500]);
    let app = create_router(config).await;

    let (status, json) = get_json(&app, "/blocks/500").await;
    assert_eq!(
        status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "an unusable node answer must not become `miningRewardTxHash: null`, got {json}"
    );
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("finalized_at"), "{message}");
    assert!(message.contains("0x1234"), "{message}");
}

#[tokio::test]
async fn test_mining_reward_waits_until_finalizing_block_is_indexed() {
    let store = test_store();
    seed_proposer_header(&store, 500, &[0x50; 32]);
    let server = MockServer::start().await;
    let finalizing = build_finalizing_block(511);
    let finalized_at = format!("0x{}", hex::encode(finalizing.hash().raw_data()));
    mount_block_economic_state_rpc(
        &server,
        &[(&format!("0x{}", hex::encode([0x50u8; 32])), &finalized_at)],
    )
    .await;
    // Neither the node reader nor the domain index has reached the paying block.
    let mut config = test_config(store.clone());
    config.ckb_rpc_url = server.uri();
    let config = attach_block_evidence(config, &[500]);
    let app = create_router(config).await;

    let (status, json) = get_json(&app, "/blocks/500").await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert!(json["miningReward"].is_null());
    assert!(json["miningRewardTxHash"].is_null());
    // Pending answers must not be cached across indexer progress.
    seed_finalizing_index(&store, &finalizing);
    let (status, indexed) = get_json(&app, "/blocks/500").await;
    assert_eq!(status, StatusCode::OK, "{indexed}");
    assert_eq!(
        indexed["miningRewardTxHash"],
        format!(
            "0x{}",
            hex::encode(finalizing.transactions()[0].hash().raw_data())
        )
    );
}

#[tokio::test]
async fn block_list_and_detail_share_exact_evidence_and_reward_breakdown() {
    let store = test_store();
    seed_proposer_header(&store, 500, &[0x50; 32]);
    let mut header = store.get_block_header(500).unwrap().unwrap();
    header.transactions_count = 2;
    let mut batch = StoreBatch::new(&store);
    batch.put_block_header(500, &header);
    batch.commit().unwrap();
    let finalizing = build_finalizing_block(511);
    seed_finalizing_index(&store, &finalizing);
    let server = MockServer::start().await;
    mount_block_economic_state_rpc(
        &server,
        &[(
            &format!("0x{}", hex::encode([0x50; 32])),
            &format!("0x{}", hex::encode(finalizing.hash().raw_data())),
        )],
    )
    .await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(attach_block_evidence(config, &[500])).await;
    let (status, detail) = get_json(&app, "/blocks/500").await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    let (status, page) = get_json(&app, "/blocks?cursor=501&limit=1").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["data"][0], detail);
    assert_eq!(detail["totalFees"], "12345");
    assert_eq!(detail["cycles"], "1234567");
    assert_eq!(detail["cyclesStatus"], "complete");
    assert_eq!(
        detail["size"].as_u64().unwrap(),
        detail["userTransactionsSize"].as_u64().unwrap() + detail["overheadSize"].as_u64().unwrap()
    );
    // its one uncle proposes nothing: the size consensus limits is the whole size
    assert_eq!(detail["sizeWithoutUncleProposals"], detail["size"]);
    assert_eq!(detail["transactionSizes"].as_array().unwrap().len(), 2);
    assert_eq!(
        detail["userTransactionsSize"],
        detail["transactionSizes"][1]
    );
    assert!(detail["minerAddress"].as_str().unwrap().starts_with("ckb1"));
    let reward: u128 = ["primary", "secondary", "committed", "proposal"]
        .into_iter()
        .map(|field| {
            detail["rewardBreakdown"][field]
                .as_str()
                .unwrap()
                .parse::<u128>()
                .unwrap()
        })
        .sum();
    assert_eq!(detail["miningReward"], reward.to_string());
    assert_eq!(detail["rewardPaidAtBlock"], 511);
    assert_eq!(detail["rewardFinalizesAt"], 511);
    assert_eq!(detail["maxBlockBytes"], 597_000);
    assert_eq!(detail["maxBlockCycles"], "3500000000");
    assert_eq!(detail["minerMessageText"], "ckb 0.210.0");
    assert_eq!(detail["confirmations"], 12);
    assert_eq!(detail["parentTimestamp"], "2023-11-14T22:13:10+00:00");
    assert_eq!(detail["rawHeader"]["dao"], format!("0x{}", "00".repeat(32)));
}

#[tokio::test]
async fn block_cycles_do_not_present_partial_or_failed_execution_as_a_total() {
    for (marker, expected_status) in [(None, "pending"), (Some(-1), "failed")] {
        let store = test_store();
        seed_proposer_header(&store, 500, &[0x50; 32]);
        let mut batch = StoreBatch::new(&store);
        for (index, cycles) in [(0, Some(100)), (1, marker)] {
            batch.put_tx_index(
                500,
                index,
                &TxIndexEntry {
                    tx_hash: [index as u8; 32],
                    is_cellbase: false,
                    timestamp: 1_700_000_000_000,
                    inputs_count: 1,
                    outputs_count: 1,
                    fee: 100,
                    tx_size: 100,
                    cycles,
                    semantic_tags: 0,
                },
            );
        }
        batch.commit().unwrap();
        let app = create_router(test_config(store)).await;
        let (status, json) = get_json(&app, "/blocks/500/fee-stats").await;
        assert_eq!(status, StatusCode::OK, "{json}");
        assert!(
            json["totalCycles"].is_null(),
            "partial cycles are not a block total: {json}"
        );
        assert_eq!(json["cyclesStatus"], expected_status);
        assert_eq!(json["cyclesPending"], expected_status == "pending");
    }
}

#[tokio::test]
async fn block_response_rejects_index_counts_that_disagree_with_node_evidence() {
    let store = test_store();
    seed_proposer_header(&store, 500, &[0x50; 32]);
    let config = attach_block_evidence(test_config(store.clone()), &[500]);
    let mut header = store.get_block_header(500).unwrap().unwrap();
    header.proposals_count += 1;
    let mut batch = StoreBatch::new(&store);
    batch.put_block_header(500, &header);
    batch.commit().unwrap();
    let app = create_router(config).await;
    let (status, error) = get_json(&app, "/blocks/500").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("proposal count mismatch"),
        "{error}"
    );
}

#[tokio::test]
async fn r3_deep_fork_blocks_do_not_dispatch_cycles_above_fork_point() {
    for endpoint in ["", "/fee-stats"] {
        let store = test_store();
        seed_proposer_header(&store, 101, &[0x51; 32]);
        let mut header = store.get_block_header(101).unwrap().unwrap();
        header.transactions_count = 2;
        header.cycles = None;
        let mut batch = StoreBatch::new(&store);
        batch.put_block_header(101, &header);
        batch.commit().unwrap();
        let requests = tempfile::tempdir().unwrap();
        let mut config = attach_block_evidence(test_config(store.clone()), &[101]);
        let mut tx = store.get_tx_index(101, 1).unwrap().unwrap();
        tx.cycles = None;
        let mut batch = StoreBatch::new(&store);
        batch.put_tx_index(101, 1, &tx);
        batch.commit().unwrap();
        seed_deep_fork_pause(&store, 100);
        config.cycles_request_dir = Some(requests.path().to_path_buf());
        // Hermetic node RPC: the reward lookup must not depend on a live
        // localhost:8114 node.
        let server = MockServer::start().await;
        mount_block_economic_state_not_finalized(&server).await;
        config.ckb_rpc_url = server.uri();
        let app = create_router(config).await;
        let (status, body) = get_json(&app, &format!("/blocks/101{endpoint}")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert_eq!(
            std::fs::read_dir(requests.path()).unwrap().count(),
            0,
            "{endpoint}"
        );
    }
}

// ---------------------------------------------------------------------------
// /blocks/{id}/uncles/{index}: an uncle's full header as its including block
// embeds it — uncles have no `/blocks/{hash}` page.
// ---------------------------------------------------------------------------

struct UncleFixture {
    app: axum::Router,
    including_hash: [u8; 32],
    uncle_hash: [u8; 32],
    uncle_parent: [u8; 32],
    canonical_439: [u8; 32],
    proposal: ckb_types::packed::ProposalShortId,
}

async fn uncle_fixture(seed_canonical_height: bool) -> UncleFixture {
    uncle_fixture_with_rival_parent(seed_canonical_height, [0u8; 32]).await
}

/// The uncle fixture with the canonical block at the uncle's height built on
/// `rival_parent` (the uncle's own parent is `0x37…`).
async fn uncle_fixture_with_rival_parent(
    seed_canonical_height: bool,
    rival_parent: [u8; 32],
) -> UncleFixture {
    uncle_fixture_with_header(seed_canonical_height, rival_parent, 0, 1_700_000_000_500).await
}

/// The uncle fixture with the uncle's header `version` and `timestamp` (ms).
async fn uncle_fixture_with_header(
    seed_canonical_height: bool,
    rival_parent: [u8; 32],
    version: u32,
    timestamp: u64,
) -> UncleFixture {
    uncle_fixture_with_fields(
        seed_canonical_height,
        rival_parent,
        version,
        timestamp,
        (1, 5, 1800),
        [
            3_360_000_000_123_456_789u64,
            10_000_000_000_000_001,
            12_345,
            (1u64 << 60) + 7,
        ],
    )
    .await
}

/// The uncle fixture with the uncle's header `version`, `timestamp` (ms),
/// `epoch` (number, index, length) and `dao` words `[C, AR, S, U]`.
async fn uncle_fixture_with_fields(
    seed_canonical_height: bool,
    rival_parent: [u8; 32],
    version: u32,
    timestamp: u64,
    (epoch_number, epoch_index, epoch_length): (u64, u64, u64),
    dao_words: [u64; 4],
) -> UncleFixture {
    use ckb_types::{core, packed, prelude::*};
    let mut dao = Vec::new();
    for word in dao_words {
        dao.extend(word.to_le_bytes());
    }
    let proposal = packed::ProposalShortId::new([0x6c; 10]);
    let uncle_parent = [0x37; 32];
    let uncle = core::BlockBuilder::default()
        .number(439u64.pack())
        .parent_hash(packed::Byte32::new(uncle_parent))
        .version(version.pack())
        .timestamp(timestamp.pack())
        .epoch(core::EpochNumberWithFraction::new(1, 5, 1800).pack())
        .compact_target(0x1a08a97eu32.pack())
        .nonce(0x0123_4567_89ab_cdef_0011_2233_4455_6677u128.pack())
        .dao(packed::Byte32::from_slice(&dao).unwrap())
        .proposal(proposal.clone())
        .build()
        .as_uncle();
    // The epoch written into the packed header: an uncle's header may hold
    // any fraction (consensus reads its number), which the builder's debug
    // check of a well-formed epoch would refuse.
    let raw = uncle
        .data()
        .header()
        .raw()
        .as_builder()
        .epoch(
            core::EpochNumberWithFraction::new_unchecked(epoch_number, epoch_index, epoch_length)
                .pack(),
        )
        .build();
    let header = uncle.data().header().as_builder().raw(raw).build();
    let uncle = uncle.data().as_builder().header(header).build().into_view();
    let uncle_hash: [u8; 32] = uncle.hash().unpack();
    let including = core::BlockBuilder::default()
        .number(440u64.pack())
        .epoch(core::EpochNumberWithFraction::new(1, 6, 1800).pack())
        .uncle(uncle)
        .build();
    let including_hash: [u8; 32] = including.hash().unpack();
    let canonical_439 = [0x39; 32];
    let store = test_store();
    let header = |hash: &[u8], uncles_count: i32| CachedBlockHeader {
        hash: hash.to_vec(),
        timestamp: 1_700_000_000_000,
        epoch_number: 1,
        epoch_index: 0,
        epoch_length: 1800,
        dao: vec![0; 32],
        transactions_count: 0,
        uncles_count,
        proposals_count: 0,
        compact_target: 0,
        miner_lock_hash: None,
        cycles: None,
        chain_time_ms: 1_700_000_000_000,
    };
    let mut batch = StoreBatch::new(store.as_ref());
    if seed_canonical_height {
        // The canonical 439's parent is the store's block 438.
        batch.put_block_header(438, &header(&rival_parent, 0));
        batch.put_block_header(439, &header(&canonical_439, 0));
    }
    batch.put_block_header(440, &header(&including_hash, 1));
    batch.commit().unwrap();
    let chain = seed_ckb_chain(&[including]);
    let config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    UncleFixture {
        app: create_router(config).await,
        including_hash,
        uncle_hash,
        uncle_parent,
        canonical_439,
        proposal,
    }
}

#[tokio::test]
async fn block_uncle_detail_serves_the_embedded_header_and_its_canonical_rival() {
    use ckb_types::prelude::*;
    let fixture = uncle_fixture(true).await;
    let hex = |bytes: &[u8]| format!("0x{}", hex::encode(bytes));
    let (status, json) = get_json(&fixture.app, "/blocks/440/uncles/0").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["number"], 439);
    assert_eq!(json["hash"], hex(&fixture.uncle_hash));
    assert_eq!(json["parentHash"], hex(&fixture.uncle_parent));
    assert_eq!(
        json["timestamp"],
        chrono::DateTime::from_timestamp_millis(1_700_000_000_500)
            .unwrap()
            .to_rfc3339()
    );
    assert_eq!(json["epoch"], "5/1800");
    assert_eq!(json["epochNumber"], 1);
    assert_eq!(json["epochIndex"], 5);
    assert_eq!(json["epochLength"], 1800);
    assert_eq!(json["compactTarget"], "0x1a08a97e");
    assert_eq!(
        json["difficulty"],
        ckb_types::utilities::compact_to_difficulty(0x1a08a97e).to_string()
    );
    assert_eq!(json["nonce"], "0x123456789abcdef0011223344556677");
    assert_eq!(json["version"], 0);
    assert_eq!(
        json["dao"],
        serde_json::json!({
            "raw": json["dao"]["raw"].clone(),
            "c": "3360000000123456789",
            "ar": "10000000000000001",
            "s": "12345",
            "u": ((1u64 << 60) + 7).to_string(),
            // re-pinned (round 3 of lane "rvom harvest, no re-sync", item 3): the DAO answer
            // says whether its AR is a rate (an uncle's DAO field is not checked by consensus)
            "arIsRate": true,
        })
    );
    assert_eq!(json["dao"]["raw"].as_str().unwrap().len(), 66);
    assert_eq!(
        json["proposalIds"],
        serde_json::json!([hex(fixture.proposal.as_slice())])
    );
    for field in ["transactionsRoot", "proposalsHash", "extraHash"] {
        assert_eq!(json[field].as_str().unwrap().len(), 66, "{field}: {json}");
    }
    assert_eq!(
        json["includedBy"],
        serde_json::json!({"number": 440, "hash": hex(&fixture.including_hash), "index": 0})
    );
    assert_eq!(
        json["canonicalAtHeight"],
        serde_json::json!({"number": 439, "hash": hex(&fixture.canonical_439)})
    );

    // The including block by hash resolves the same uncle.
    let (status, by_hash) = get_json(
        &fixture.app,
        &format!("/blocks/{}/uncles/0", hex(&fixture.including_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{by_hash}");
    assert_eq!(by_hash, json);
}

/// BA-43: an uncle page says which canonical block it competed with —
/// "same parent as #439" — and how long after that sibling it was mined.
#[tokio::test]
async fn block_uncle_detail_names_its_sibling_and_the_time_after_it() {
    let fixture = uncle_fixture_with_rival_parent(true, [0x37; 32]).await;
    let (status, json) = get_json(&fixture.app, "/blocks/440/uncles/0").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["sameParentAs"], 439, "{json}");
    assert_eq!(json["msAfterSibling"], 500, "{json}");

    // A canonical block at the height on another parent is no sibling.
    let fixture = uncle_fixture(true).await;
    let (status, json) = get_json(&fixture.app, "/blocks/440/uncles/0").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(json["sameParentAs"].is_null(), "{json}");
    assert!(json["msAfterSibling"].is_null(), "{json}");
}

/// R6 (lane J, J5): CKB's uncle verification checks an uncle's target,
/// epoch, number, descendant limit, duplicates, proposals and PoW — not its
/// header version or timestamp — so a miner can embed an uncle with any u32
/// version and any u64 timestamp. Both made the uncle's page 500 (a version
/// above i32, a timestamp above i64 or beyond a date). The response states the
/// header's values: `version` the u32 it is, `timestampMs` the exact value,
/// `timestamp` null when it is not a date, `msAfterSibling` null then.
#[tokio::test]
async fn an_uncle_header_with_any_version_and_timestamp_is_stated() {
    for (timestamp, ms) in [
        (u64::MAX, "18446744073709551615"),
        // Fits i64, but past the last date the formatter expresses.
        (9_000_000_000_000_000, "9000000000000000"),
    ] {
        let fixture = uncle_fixture_with_header(true, [0x37; 32], 0x8000_0000, timestamp).await;
        let (status, json) = get_json(&fixture.app, "/blocks/440/uncles/0").await;
        assert_eq!(status, StatusCode::OK, "{json}");
        assert_eq!(json["version"], 0x8000_0000u32, "{json}");
        assert!(json["timestamp"].is_null(), "{json}");
        assert_eq!(json["timestampMs"], ms, "{json}");
        assert_eq!(json["sameParentAs"], 439, "{json}");
        assert!(json["msAfterSibling"].is_null(), "{json}");
    }
    // A date: the exact value beside the formatted one, and the difference.
    let fixture = uncle_fixture_with_rival_parent(true, [0x37; 32]).await;
    let (status, json) = get_json(&fixture.app, "/blocks/440/uncles/0").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["timestampMs"], "1700000000500", "{json}");
    assert_eq!(json["msAfterSibling"], 500, "{json}");
}

/// The time an uncle's answer calls a date is RFC 3339 with a four-digit year
/// (0000 to 9999), the form the answer promises and the page reads; any other
/// value is "not a date", stated by its milliseconds (lane "rvom harvest, no
/// re-sync", round 3, item 2; the reader's finding 2: chrono writes years
/// 10000 to 262142 with a signed five- or six-digit year, which no RFC 3339
/// reader takes, and the pages failed on it). The boundary, both sides:
/// 9999-12-31T23:59:59.999Z is a date; one millisecond later is not.
#[tokio::test]
async fn an_uncle_time_is_a_date_only_with_a_four_digit_year() {
    let fixture = uncle_fixture_with_header(true, [0x37; 32], 0, 253_402_300_799_999).await;
    let (status, json) = get_json(&fixture.app, "/blocks/440/uncles/0").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["timestamp"], "9999-12-31T23:59:59.999+00:00", "{json}");
    assert_eq!(json["timestampMs"], "253402300799999", "{json}");
    // the sibling's time is the store's 1_700_000_000_000
    assert_eq!(json["msAfterSibling"], 251_702_300_799_999i64, "{json}");

    let fixture = uncle_fixture_with_header(true, [0x37; 32], 0, 253_402_300_800_000).await;
    let (status, json) = get_json(&fixture.app, "/blocks/440/uncles/0").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(json["timestamp"].is_null(), "{json}");
    assert_eq!(json["timestampMs"], "253402300800000", "{json}");
    assert_eq!(json["sameParentAs"], 439, "{json}");
    assert!(json["msAfterSibling"].is_null(), "{json}");
}

/// Polish 2026-11-26, lane C (READ-B B1): a block answers the size consensus
/// limits beside its whole serialized size. `BlockBytesVerifier` compares
/// ckb's `serialized_size_without_uncle_proposals` with `max_block_bytes`: the
/// block less every uncle's proposal ids, 10 bytes each. A share of the limit
/// drawn from `size` overstated every block whose uncle proposes something.
/// A block whose uncle proposes three transactions answers the two sizes 30
/// bytes apart, in its detail and its list row alike; a block with no uncle
/// answers them equal.
#[tokio::test]
async fn a_block_answers_the_size_consensus_limits_beside_its_whole_size() {
    use ckb_types::{core, packed, prelude::*};
    let store = test_store();
    seed_proposer_header(&store, 500, &[0x50; 32]);
    seed_proposer_header(&store, 489, &[0x48; 32]);
    seed_proposer_header(&store, 600, &[0x60; 32]);
    seed_proposer_header(&store, 589, &[0x58; 32]);
    let mut header = store.get_block_header(600).unwrap().unwrap();
    header.uncles_count = 0;
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(600, &header);
    batch.commit().unwrap();
    let server = MockServer::start().await;
    mount_block_economic_state_not_finalized(&server).await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(attach_block_evidence_with_uncles(
        config,
        &[500, 600],
        b"ckb 0.210.0",
        &|number, _| {
            core::BlockBuilder::default()
                .number(((number - 1) as u64).pack())
                .epoch(core::EpochNumberWithFraction::new(1, 0, 1800).pack())
                .proposal(packed::ProposalShortId::new([0x01; 10]))
                .proposal(packed::ProposalShortId::new([0x02; 10]))
                .proposal(packed::ProposalShortId::new([0x03; 10]))
                .build()
                .as_uncle()
        },
    ))
    .await;

    let (status, detail) = get_json(&app, "/blocks/500").await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(
        detail["uncles"][0]["proposalIds"].as_array().unwrap().len(),
        3
    );
    let size = detail["size"].as_u64().unwrap();
    let counted = detail["sizeWithoutUncleProposals"].as_u64().unwrap();
    assert_eq!(size - counted, 3 * 10, "{detail}");
    // the whole size keeps its own split
    assert_eq!(
        size,
        detail["userTransactionsSize"].as_u64().unwrap() + detail["overheadSize"].as_u64().unwrap()
    );
    let (status, page) = get_json(&app, "/blocks?cursor=501&limit=1").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["data"][0]["number"], 500, "{page}");
    assert_eq!(page["data"][0]["size"], size);
    assert_eq!(page["data"][0]["sizeWithoutUncleProposals"], counted);

    let (status, alone) = get_json(&app, "/blocks/600").await;
    assert_eq!(status, StatusCode::OK, "{alone}");
    assert_eq!(alone["uncles"].as_array().unwrap().len(), 0, "{alone}");
    assert_eq!(alone["sizeWithoutUncleProposals"], alone["size"], "{alone}");
}

/// R6 (lane J, J5): the block page lists its uncles with their header time;
/// an uncle whose timestamp is no date made the whole block's page 500.
#[tokio::test]
async fn a_block_embedding_an_uncle_whose_timestamp_is_no_date_is_served() {
    use ckb_types::{core, prelude::*};
    let store = test_store();
    seed_proposer_header(&store, 500, &[0x50; 32]);
    seed_proposer_header(&store, 489, &[0x48; 32]);
    let server = MockServer::start().await;
    mount_block_economic_state_not_finalized(&server).await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(attach_block_evidence_with_uncles(
        config,
        &[500],
        b"ckb 0.210.0",
        &|number, _| {
            core::BlockBuilder::default()
                .number(((number - 1) as u64).pack())
                .epoch(core::EpochNumberWithFraction::new(1, 0, 1800).pack())
                .version(0x8000_0000u32.pack())
                .timestamp(u64::MAX.pack())
                .build()
                .as_uncle()
        },
    ))
    .await;
    let (status, detail) = get_json(&app, "/blocks/500").await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    let uncle = &detail["uncles"][0];
    assert!(uncle["timestamp"].is_null(), "{detail}");
    assert_eq!(uncle["timestampMs"], "18446744073709551615", "{detail}");
    assert_eq!(uncle["number"], 499, "{detail}");
}

/// Two more fields of an uncle's header that consensus does not check (lane
/// "rvom harvest, no re-sync", round 3, item 3; the reader's finding 3): CKB's
/// uncle verification (v0.119.0 `uncles_verifier.rs`) reads an uncle's epoch
/// NUMBER and never its DAO field or its epoch's index and length. The answer
/// states what the header holds and says where it is not what the field means:
/// an AR of 0 is no accumulated rate (`dao.arIsRate` false; the route answered
/// 500 "zero accumulated rate"), and a fraction whose index is not below its
/// length is no position in the epoch (`epoch` null, the index and the length
/// as held).
#[tokio::test]
async fn an_uncle_dao_with_a_zero_accumulated_rate_is_stated_as_held() {
    let words = [3_360_000_000_123_456_789u64, 0, 12_345, (1u64 << 60) + 7];
    let fixture =
        uncle_fixture_with_fields(true, [0x37; 32], 0, 1_700_000_000_500, (1, 5, 1800), words)
            .await;
    let (status, json) = get_json(&fixture.app, "/blocks/440/uncles/0").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["dao"]["c"], "3360000000123456789", "{json}");
    assert_eq!(json["dao"]["ar"], "0", "{json}");
    assert_eq!(json["dao"]["s"], "12345", "{json}");
    assert_eq!(json["dao"]["u"], ((1u64 << 60) + 7).to_string(), "{json}");
    assert_eq!(json["dao"]["arIsRate"], false, "{json}");
    assert_eq!(json["epoch"], "5/1800", "{json}");
}

/// The same item's second field: an uncle's epoch fraction whose index is not
/// below its length (or whose length is 0) is no position in its epoch.
#[tokio::test]
async fn an_uncle_epoch_fraction_that_is_no_position_is_stated_as_held() {
    for (index, length) in [(1800, 1800), (7, 0)] {
        let fixture = uncle_fixture_with_fields(
            true,
            [0x37; 32],
            0,
            1_700_000_000_500,
            (1, index, length),
            [
                3_360_000_000_123_456_789u64,
                10_000_000_000_000_001,
                12_345,
                7,
            ],
        )
        .await;
        let (status, json) = get_json(&fixture.app, "/blocks/440/uncles/0").await;
        assert_eq!(status, StatusCode::OK, "{index}/{length}: {json}");
        assert!(json["epoch"].is_null(), "{index}/{length}: {json}");
        assert_eq!(json["epochNumber"], 1, "{json}");
        assert_eq!(json["epochIndex"], index, "{json}");
        assert_eq!(json["epochLength"], length, "{json}");
        assert_eq!(json["dao"]["arIsRate"], true, "{json}");
    }
}

/// Block 500's detail, its one uncle's header time `timestamp`.
async fn block_500_with_an_uncle_at(timestamp: u64) -> (StatusCode, serde_json::Value) {
    use ckb_types::{core, prelude::*};
    let store = test_store();
    seed_proposer_header(&store, 500, &[0x50; 32]);
    seed_proposer_header(&store, 489, &[0x48; 32]);
    let server = MockServer::start().await;
    mount_block_economic_state_not_finalized(&server).await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(attach_block_evidence_with_uncles(
        config,
        &[500],
        b"ckb 0.210.0",
        &|number, _| {
            core::BlockBuilder::default()
                .number(((number - 1) as u64).pack())
                .epoch(core::EpochNumberWithFraction::new(1, 0, 1800).pack())
                .timestamp(timestamp.pack())
                .build()
                .as_uncle()
        },
    ))
    .await;
    get_json(&app, "/blocks/500").await
}

/// The block detail's `uncles[]` by the same rule (round 3, item 2): a date
/// only with a four-digit year, both sides of the boundary.
#[tokio::test]
async fn a_block_states_its_uncles_time_as_a_date_only_with_a_four_digit_year() {
    let (status, detail) = block_500_with_an_uncle_at(253_402_300_799_999).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    let uncle = &detail["uncles"][0];
    assert_eq!(
        uncle["timestamp"], "9999-12-31T23:59:59.999+00:00",
        "{detail}"
    );
    assert_eq!(uncle["timestampMs"], "253402300799999", "{detail}");

    let (status, detail) = block_500_with_an_uncle_at(253_402_300_800_000).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    let uncle = &detail["uncles"][0];
    assert!(uncle["timestamp"].is_null(), "{detail}");
    assert_eq!(uncle["timestampMs"], "253402300800000", "{detail}");
}

#[tokio::test]
async fn block_uncle_detail_rejects_unknown_uncles_and_non_canonical_blocks() {
    let fixture = uncle_fixture(true).await;
    let (status, json) = get_json(&fixture.app, "/blocks/440/uncles/1").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .contains("no uncle at index 1"),
        "{json}"
    );
    // An uncle is not a canonical block, and is not an including block either.
    let uncle = format!("0x{}", hex::encode(fixture.uncle_hash));
    let (status, json) = get_json(&fixture.app, &format!("/blocks/{uncle}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    let (status, json) = get_json(&fixture.app, &format!("/blocks/{uncle}/uncles/0")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    let (status, json) = get_json(&fixture.app, "/blocks/441/uncles/0").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    let (status, json) = get_json(&fixture.app, "/blocks/440/uncles/-1").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
}

#[tokio::test]
async fn block_uncle_detail_requires_the_canonical_block_at_its_height() {
    let fixture = uncle_fixture(false).await;
    let (status, json) = get_json(&fixture.app, "/blocks/440/uncles/0").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    assert!(
        message.contains("block 440")
            && message.contains("uncle 0")
            && message.contains("no canonical block indexed at uncle height 439"),
        "{message}"
    );
}

// ---------------------------------------------------------------------------
// Lane R2b-a · block page read-path additions (BA-12, BA-13, BA-17, BA-19,
// BA-41).
// ---------------------------------------------------------------------------

/// BA-12: the block page's cellbase row says which block's reward it pays —
/// `#N − (farthest + 1)` on the consensus window — and a block too close to
/// genesis to pay any reward says `null`.
#[tokio::test]
async fn block_names_the_block_its_cellbase_pays() {
    let store = test_store();
    seed_proposer_header(&store, 500, &[0x50; 32]);
    seed_proposer_header(&store, 489, &[0x48; 32]);
    seed_proposer_header(&store, 5, &[0x05; 32]);
    let server = MockServer::start().await;
    mount_block_economic_state_not_finalized(&server).await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(attach_block_evidence(config, &[500, 5])).await;

    let (status, detail) = get_json(&app, "/blocks/500").await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(
        detail["cellbasePays"],
        serde_json::json!({"number": 489, "hash": format!("0x{}", hex::encode([0x48; 32]))}),
        "{detail}"
    );
    let (status, page) = get_json(&app, "/blocks?cursor=501&limit=1").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["data"][0]["cellbasePays"], detail["cellbasePays"]);

    let (status, early) = get_json(&app, "/blocks/5").await;
    assert_eq!(status, StatusCode::OK, "{early}");
    assert!(early["cellbasePays"].is_null(), "{early}");
}

/// BA-13: the reward breakdown carries the block's whole secondary issuance
/// beside the miner's share of it.
#[tokio::test]
async fn block_reward_breakdown_carries_the_whole_secondary_issuance() {
    let store = test_store();
    seed_proposer_header(&store, 500, &[0x50; 32]);
    seed_proposer_header(&store, 489, &[0x48; 32]);
    let finalizing = build_finalizing_block(511);
    seed_finalizing_index(&store, &finalizing);
    let server = MockServer::start().await;
    mount_block_economic_state_rpc(
        &server,
        &[(
            &format!("0x{}", hex::encode([0x50; 32])),
            &format!("0x{}", hex::encode(finalizing.hash().raw_data())),
        )],
    )
    .await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(attach_block_evidence(config, &[500])).await;
    let (status, detail) = get_json(&app, "/blocks/500").await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    // The mock node reports `issuance.secondary` = 3 × the miner's share.
    assert_eq!(
        detail["rewardBreakdown"]["secondaryIssuance"],
        (MOCK_MINER_REWARD.secondary * 3).to_string(),
        "{detail}"
    );
    assert_eq!(
        detail["rewardBreakdown"]["secondary"],
        MOCK_MINER_REWARD.secondary.to_string()
    );
}

/// BA-17: the miner client text is decoded once, without the node's 4-byte
/// versionbits prefix (and its separating space) that used to show up as NUL
/// padding.
#[tokio::test]
async fn block_miner_message_text_drops_the_versionbits_prefix() {
    let store = test_store();
    seed_proposer_header(&store, 500, &[0x50; 32]);
    seed_proposer_header(&store, 489, &[0x48; 32]);
    let server = MockServer::start().await;
    mount_block_economic_state_not_finalized(&server).await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let mut message = vec![0u8, 0, 0, 0, b' '];
    message.extend_from_slice(b"0.210.0 (2592ddf 2026-09-17)");
    let app = create_router(attach_block_evidence_with_message(config, &[500], &message)).await;
    let (status, detail) = get_json(&app, "/blocks/500").await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(
        detail["minerMessageText"], "0.210.0 (2592ddf 2026-09-17)",
        "{detail}"
    );
    // The raw bytes stay available, prefix included.
    assert_eq!(
        detail["minerMessage"],
        format!("0x{}", hex::encode(&message))
    );
}

/// A `<work_dir>/metadata` directory holding only `pools.toml` (R-12): the
/// override label import's metadata directory takes, here for the API. The
/// caller keeps it until the router is built (removed when it drops).
fn pools_metadata_dir(pools_toml: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("pools.toml"), pools_toml).unwrap();
    dir
}

/// The lock every `attach_block_evidence*` cellbase names, as its script hash.
fn fixture_miner_lock_hash() -> String {
    format!(
        "0x{}",
        hex::encode(compute_script_hash(&[0x99; 32], 1, &[0x11; 20]))
    )
}

async fn block_500_with(message: &[u8], pools_toml: Option<&str>) -> serde_json::Value {
    let store = test_store();
    seed_proposer_header(&store, 500, &[0x50; 32]);
    seed_proposer_header(&store, 489, &[0x48; 32]);
    let server = MockServer::start().await;
    mount_block_economic_state_not_finalized(&server).await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let metadata = pools_toml.map(pools_metadata_dir);
    config.metadata_path = metadata.as_ref().map(|dir| dir.path().to_path_buf());
    let app = create_router(attach_block_evidence_with_message(config, &[500], message)).await;
    let (status, detail) = get_json(&app, "/blocks/500").await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    detail
}

/// R-12 (J9): the block page names the miner's pool when `pools.toml` lists
/// the miner lock exactly; any other lock has no pool name.
#[tokio::test]
async fn block_miner_pool_is_named_by_an_exact_miner_lock() {
    let pools = format!(
        "[[pools]]\nname = \"Lock Pool\"\n[pools.mainnet]\nlock_hashes = [\"{}\"]\n",
        fixture_miner_lock_hash()
    );
    let detail = block_500_with(b"ckb 0.210.0", Some(&pools)).await;
    assert_eq!(detail["minerPool"], "Lock Pool", "{detail}");

    // The same lock listed only for testnet names nothing on mainnet.
    let testnet_only = pools.replace("[pools.mainnet]", "[pools.testnet]");
    let detail = block_500_with(b"ckb 0.210.0", Some(&testnet_only)).await;
    assert_eq!(detail["minerPool"], serde_json::Value::Null, "{detail}");

    // No pools.toml override: the bundled table names no pool for this miner.
    let detail = block_500_with(b"ckb 0.210.0", None).await;
    assert_eq!(detail["minerPool"], serde_json::Value::Null, "{detail}");
}

/// The owner's ruling of 2026-11-27: the BUNDLED `pools.toml` names two pools
/// by their payout locks (2Miners' own block lists, cited in the file). With
/// no override, a block mined to the PPLNS pool's lock is `2Miners`, one mined
/// to the SOLO pool's lock `2Miners SOLO`, and a block of another miner has no
/// pool name. The block names its miner by the cited address too.
#[tokio::test]
async fn bundled_pools_name_2miners_and_2miners_solo_blocks_and_no_other_miner() {
    use ckb_types::{packed, prelude::*};
    let secp_lock = |args: &str| {
        packed::Script::new_builder()
            .code_hash(packed::Byte32::new(
                hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8")
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ))
            .hash_type(1u8.into())
            .args(ckb_types::bytes::Bytes::from(hex::decode(args).unwrap()).pack())
            .build()
    };
    // The node's version text: no pool writes a tag, so only the lock names the pool.
    let mut message = vec![0u8, 0, 0, 0, b' '];
    message.extend_from_slice(b"0.210.0 (860c9bb 2026-09-21)");
    let cases = [
        (
            secp_lock("4a336470564d07ca7059b7980481c2d59809d637"),
            serde_json::json!("2Miners"),
            Some("ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsq22xdj8q4jdql98qkdhnqzgrsk4nqyavdcratvu9"),
        ),
        (
            secp_lock("87c713e60afa56ca8711942fc57e9666d7474694"),
            serde_json::json!("2Miners SOLO"),
            Some("ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqv8cuf7vzh62m9gwyv59lzha9nx6ar5d9qqkp5em"),
        ),
        (
            secp_lock(&"11".repeat(20)),
            serde_json::Value::Null,
            None,
        ),
        (fixture_miner_lock(), serde_json::Value::Null, None),
    ];
    for (lock, pool, address) in cases {
        let store = test_store();
        seed_proposer_header(&store, 500, &[0x50; 32]);
        seed_proposer_header(&store, 489, &[0x48; 32]);
        let server = MockServer::start().await;
        mount_block_economic_state_not_finalized(&server).await;
        let mut config = test_config(store);
        config.ckb_rpc_url = server.uri();
        assert!(
            config.metadata_path.is_none(),
            "the bundled table, no override"
        );
        let app = create_router(attach_block_evidence_mined_by(
            config,
            &[500],
            &lock,
            &message,
        ))
        .await;
        let (status, detail) = get_json(&app, "/blocks/500").await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        assert_eq!(detail["minerPool"], pool, "{detail}");
        if let Some(address) = address {
            assert_eq!(detail["minerAddress"], address, "{detail}");
        }
    }
}

/// R-12: message prefixes compare the raw witness bytes from byte 0 — the
/// versionbits word's NUL bytes included — never the decoded text.
#[tokio::test]
async fn block_miner_pool_matches_raw_message_bytes_not_the_decoded_text() {
    let mut message = vec![0u8, 0, 0, 0, b' '];
    message.extend_from_slice(b"poolx/0.210.0");
    let raw_prefix = format!("0x{}", hex::encode(&message[..10]));
    let pools = format!(
        "[[pools]]\nname = \"Pool X\"\n[pools.mainnet]\nmessage_prefixes = [\"{raw_prefix}\"]\n"
    );
    let detail = block_500_with(&message, Some(&pools)).await;
    assert_eq!(detail["minerPool"], "Pool X", "{detail}");

    // The text "poolx" (what `minerMessageText` starts with) is not a prefix
    // of the raw bytes, so it names nothing.
    let text_prefix = format!("0x{}", hex::encode(b"poolx"));
    let pools = format!(
        "[[pools]]\nname = \"Pool X\"\n[pools.mainnet]\nmessage_prefixes = [\"{text_prefix}\"]\n"
    );
    let detail = block_500_with(&message, Some(&pools)).await;
    assert_eq!(detail["minerPool"], serde_json::Value::Null, "{detail}");
}

/// R-12: a block whose lock names one pool while its message names another
/// is an error naming both, never a pick.
#[tokio::test]
async fn block_miner_pool_conflict_between_lock_and_message_is_an_error() {
    let store = test_store();
    seed_proposer_header(&store, 500, &[0x50; 32]);
    seed_proposer_header(&store, 489, &[0x48; 32]);
    let server = MockServer::start().await;
    mount_block_economic_state_not_finalized(&server).await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let metadata = pools_metadata_dir(&format!(
        "[[pools]]\nname = \"Lock Pool\"\n[pools.mainnet]\nlock_hashes = [\"{}\"]\n\
         [[pools]]\nname = \"Message Pool\"\n[pools.mainnet]\nmessage_prefixes = [\"0x636b62\"]\n",
        fixture_miner_lock_hash()
    ));
    config.metadata_path = Some(metadata.path().to_path_buf());
    let app = create_router(attach_block_evidence(config, &[500])).await;
    let (status, body) = get_json(&app, "/blocks/500").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    let error = body.to_string();
    assert!(
        error.contains("Lock Pool") && error.contains("Message Pool"),
        "{error}"
    );
}

/// R-12: a malformed `pools.toml` override fails the router build, naming the
/// file — it never silently falls back to the bundled table.
#[tokio::test]
async fn router_build_fails_on_a_malformed_pools_override() {
    let mut config = test_config(test_store());
    let metadata = pools_metadata_dir(
        "[[pools]]\nname = \"Short\"\n[pools.mainnet]\nlock_hashes = [\"0xaa\"]\n",
    );
    config.metadata_path = Some(metadata.path().to_path_buf());
    let error = match ckbadger_api::try_create_router(config).await {
        Ok(_) => panic!("a malformed pools.toml must fail the router build"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains("pools.toml") && error.contains("expected 32 bytes"),
        "{error}"
    );
}

/// The block page serves the message twice: the raw witness bytes as hex, and
/// a printable text with the versionbits word dropped and NUL padding and
/// surrounding whitespace trimmed (R-12 / BA-17).
#[tokio::test]
async fn block_miner_message_text_trims_nul_padding() {
    let mut message = vec![0u8, 0, 0, 0, b' '];
    message.extend_from_slice(b" 0.210.0 (2592ddf 2026-09-17)");
    message.extend_from_slice(&[0, 0, 0, 0]);
    let detail = block_500_with(&message, None).await;
    assert_eq!(
        detail["minerMessageText"], "0.210.0 (2592ddf 2026-09-17)",
        "{detail}"
    );
    assert_eq!(
        detail["minerMessage"],
        format!("0x{}", hex::encode(&message))
    );
}

/// BA-41: an uncle serves its header's packed epoch as hex, as a canonical
/// block's `rawHeader.epoch` does.
#[tokio::test]
async fn block_uncle_detail_serves_the_raw_epoch() {
    let fixture = uncle_fixture(true).await;
    let (status, json) = get_json(&fixture.app, "/blocks/440/uncles/0").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["rawEpoch"],
        format!(
            "{:#x}",
            ckb_types::core::EpochNumberWithFraction::new(1, 5, 1800).full_value()
        ),
        "{json}"
    );
}

/// An uncle at `number` carrying `proposals`, for a canonical block to include.
fn uncle_carrying(
    number: u64,
    proposals: &[ckb_types::packed::ProposalShortId],
) -> ckb_types::core::UncleBlockView {
    use ckb_types::prelude::*;
    let epoch = ckb_types::core::EpochNumberWithFraction::new(1, 0, 1800);
    let mut uncle = ckb_types::core::BlockBuilder::default()
        .number(number.pack())
        .epoch(epoch.pack());
    for id in proposals {
        uncle = uncle.proposal(id.clone());
    }
    uncle.build().as_uncle()
}

/// A canonical chain `heights` as the indexer leaves it: every block in the
/// node DB and in the store (header, transaction index, transaction hash map),
/// each a cellbase first, then what `shape` adds to its builder (proposals, an
/// uncle, the transactions it commits). Every height in the range exists, as
/// on a real chain, so a window or a proposal range is read whole.
fn seed_canonical_chain(
    heights: std::ops::RangeInclusive<u64>,
    fees: &std::collections::HashMap<[u8; 32], i64>,
    shape: impl Fn(u64, ckb_types::core::BlockBuilder) -> ckb_types::core::BlockBuilder,
) -> (Arc<CkbadgerStore>, TestCkbChain) {
    let top = *heights.end();
    seed_canonical_chain_indexed_to(heights, top, fees, shape)
}

/// [`seed_canonical_chain`] with the store indexed only up to `store_top`: the
/// node holds the blocks above it, as it does a moment before the indexer
/// writes them.
fn seed_canonical_chain_indexed_to(
    heights: std::ops::RangeInclusive<u64>,
    store_top: u64,
    fees: &std::collections::HashMap<[u8; 32], i64>,
    shape: impl Fn(u64, ckb_types::core::BlockBuilder) -> ckb_types::core::BlockBuilder,
) -> (Arc<CkbadgerStore>, TestCkbChain) {
    let blocks = canonical_blocks(heights, shape);
    let store = index_canonical_blocks(&blocks, store_top, fees);
    (store, seed_ckb_chain(&blocks))
}

/// The blocks of [`seed_canonical_chain`]: each a cellbase first, then what
/// `shape` adds, every one the parent of the next.
fn canonical_blocks(
    heights: std::ops::RangeInclusive<u64>,
    shape: impl Fn(u64, ckb_types::core::BlockBuilder) -> ckb_types::core::BlockBuilder,
) -> Vec<ckb_types::core::BlockView> {
    use ckb_types::{core, packed, prelude::*};
    let epoch = core::EpochNumberWithFraction::new(1, 0, 1800);
    let mut parent = packed::Byte32::zero();
    let mut blocks = Vec::new();
    for number in heights {
        // a cellbase names its miner in its witness, as on a real chain (the block detail reads
        // it; a witness is no part of the transaction's hash)
        let mut args = [0u8; 20];
        args[..8].copy_from_slice(&number.to_le_bytes());
        let witness = packed::CellbaseWitness::new_builder()
            .lock(
                packed::Script::new_builder()
                    .code_hash(packed::Byte32::new([0x9B; 32]))
                    .hash_type(core::ScriptHashType::Type.into())
                    .args(ckb_types::bytes::Bytes::from(args.to_vec()).pack())
                    .build(),
            )
            .message(ckb_types::bytes::Bytes::new().pack())
            .build();
        let cellbase = core::TransactionBuilder::default()
            .input(packed::CellInput::new_cellbase_input(number))
            .witness(witness.as_bytes().pack())
            .build();
        let builder = core::BlockBuilder::default()
            .number(number.pack())
            .epoch(epoch.pack())
            .parent_hash(parent.clone())
            .transaction(cellbase);
        let block = shape(number, builder).build();
        parent = block.hash();
        blocks.push(block);
    }
    blocks
}

/// The store as the indexer leaves it over `blocks` up to `store_top`:
/// header, transaction index and transaction hash map of each.
fn index_canonical_blocks(
    blocks: &[ckb_types::core::BlockView],
    store_top: u64,
    fees: &std::collections::HashMap<[u8; 32], i64>,
) -> Arc<CkbadgerStore> {
    use ckb_types::prelude::*;
    let store = test_store();
    let mut batch = StoreBatch::new(store.as_ref());
    for block in blocks.iter().filter(|b| b.number() <= store_top) {
        let number = block.number() as i64;
        batch.put_block_header(
            number,
            &CachedBlockHeader {
                hash: block.hash().raw_data().to_vec(),
                timestamp: 1_700_000_000_000 + number * 10_000,
                epoch_number: 1,
                epoch_index: 0,
                epoch_length: 1800,
                dao: vec![0; 32],
                transactions_count: block.transactions().len() as i32,
                uncles_count: block.uncles().data().len() as i32,
                proposals_count: block.data().proposals().len() as i32,
                compact_target: 0,
                miner_lock_hash: None,
                cycles: None,
                chain_time_ms: 1_700_000_000_000 + number * 10_000,
            },
        );
        for (index, tx) in block.transactions().iter().enumerate() {
            let hash: [u8; 32] = tx.hash().unpack();
            batch.put_tx_index(
                number,
                index as i32,
                &TxIndexEntry {
                    tx_hash: hash,
                    is_cellbase: index == 0,
                    timestamp: 1_700_000_000_000 + number * 10_000,
                    inputs_count: tx.inputs().len() as i16,
                    outputs_count: tx.outputs().len() as i16,
                    fee: fees.get(&hash).copied().unwrap_or_default(),
                    tx_size: tx.data().as_slice().len() as i32,
                    cycles: None,
                    semantic_tags: 0,
                },
            );
            batch.put_tx_hash_map(&hash, number, index as i32);
        }
    }
    batch.commit().unwrap();
    store
}

async fn canonical_chain_router(store: Arc<CkbadgerStore>, chain: TestCkbChain) -> axum::Router {
    let config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    create_router(config).await
}

/// The fixture for `/blocks/100/proposal-fees`: a node chain 90..=`top` and
/// the store's canonical headers over it, with
/// - block 100 proposing a, b, c (own) and d (through an uncle),
/// - block 95 proposing b first,
/// - a committed in 103, b in 104, d in 106, c never.
async fn proposal_fee_fixture(top: u64) -> (axum::Router, [ckb_types::core::TransactionView; 4]) {
    let (store, chain, txs) = proposal_fee_chain(top);
    (canonical_chain_router(store, chain).await, txs)
}

/// The chain and store of [`proposal_fee_fixture`].
fn proposal_fee_chain(
    top: u64,
) -> (
    Arc<CkbadgerStore>,
    TestCkbChain,
    [ckb_types::core::TransactionView; 4],
) {
    use ckb_types::{core, prelude::*};
    let [a, b, c, d]: [core::TransactionView; 4] = proposal_fixture_txs(4).try_into().unwrap();
    let fees: std::collections::HashMap<[u8; 32], i64> = [
        (a.hash().unpack(), 10_000),
        (b.hash().unpack(), 20_000),
        (d.hash().unpack(), 40_001),
    ]
    .into();
    let (store, chain) = seed_canonical_chain(90..=top, &fees, |number, builder| match number {
        95 => builder.proposal(b.proposal_short_id()),
        100 => builder
            .proposal(a.proposal_short_id())
            .proposal(b.proposal_short_id())
            .proposal(c.proposal_short_id())
            .uncle(uncle_carrying(99, &[d.proposal_short_id()])),
        103 => builder.transaction(a.clone()),
        104 => builder.transaction(b.clone()),
        106 => builder.transaction(d.clone()),
        _ => builder,
    });
    (store, chain, [a, b, c, d])
}

/// BA-13: "of 0.00031647 in fees of the 2 transactions it proposed, committed
/// in #N" — the fees a block's 40% proposal reward is paid from: the
/// transactions its proposal zone (own and uncle-borne) proposed FIRST in
/// their commit window, each with the block that committed it.
#[tokio::test]
async fn block_proposal_fees_are_the_txs_it_proposed_first_and_where_committed() {
    use ckb_types::prelude::*;
    let (store, chain, [a, _b, _c, d]) = proposal_fee_chain(111);
    // the store holds 111, the block that finalizes 100's reward: the basis is checked against
    // the node's proposal reward, ⌊10,000 × 0.4⌋ + ⌊40,001 × 0.4⌋ = 20,000 (READ-Q2 Q2-3)
    let block_100 = store.get_block_header(100).unwrap().unwrap().hash;
    let block_111 = store.get_block_header(111).unwrap().unwrap().hash;
    let server = MockServer::start().await;
    mount_proposal_reward(&server, &block_100, &block_111, 20_000).await;
    let app = canonical_chain_router_with_rpc(store, chain, &server).await;
    let (status, json) = get_json(&app, "/blocks/100/proposal-fees").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let hex = |bytes: &[u8]| format!("0x{}", hex::encode(bytes));
    assert_eq!(json["number"], 100, "{json}");
    assert_eq!(
        json["commitWindow"],
        serde_json::json!({"from": 102, "to": 110})
    );
    assert_eq!(json["complete"], true, "{json}");
    // b was proposed first by block 95, c never committed: neither counts.
    assert_eq!(json["fees"], "50001", "{json}");
    assert_eq!(json["transactionsCount"], 2, "{json}");
    assert_eq!(json["committedIn"], serde_json::json!([103, 106]));
    let rows = json["transactions"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{json}");
    assert_eq!(rows[0]["txHash"], hex(a.hash().as_slice()));
    assert_eq!(rows[0]["committedIn"], 103);
    assert_eq!(rows[0]["fee"], "10000");
    assert!(rows[0]["uncle"].is_null());
    assert_eq!(rows[1]["txHash"], hex(d.hash().as_slice()));
    assert_eq!(rows[1]["committedIn"], 106);
    assert_eq!(rows[1]["fee"], "40001");
    assert_eq!(rows[1]["uncle"]["number"], 99);
}

/// Before the window's last block is indexed the set is not final: the
/// response says so instead of presenting a partial sum as the basis.
#[tokio::test]
async fn block_proposal_fees_say_when_the_window_is_still_open() {
    let (app, _) = proposal_fee_fixture(105).await;
    let (status, json) = get_json(&app, "/blocks/100/proposal-fees").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["complete"], false, "{json}");
    assert_eq!(json["fees"], "10000", "{json}");
    assert_eq!(json["committedIn"], serde_json::json!([103]));
}

/// [`canonical_chain_router`] whose node RPC is `rpc`.
async fn canonical_chain_router_with_rpc(
    store: Arc<CkbadgerStore>,
    chain: TestCkbChain,
    rpc: &MockServer,
) -> axum::Router {
    let mut config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    config.ckb_rpc_url = rpc.uri();
    create_router(config).await
}

/// One transaction row of the store (its transaction index and hash map
/// rows), as the indexer writes a committed transaction.
fn put_store_tx(store: &CkbadgerStore, hash: [u8; 32], block: i64, index: i32, fee: i64) {
    let mut batch = StoreBatch::new(store);
    batch.put_tx_index(
        block,
        index,
        &TxIndexEntry {
            tx_hash: hash,
            is_cellbase: false,
            timestamp: 1_700_000_000_000 + block * 10_000,
            inputs_count: 1,
            outputs_count: 1,
            fee,
            tx_size: 200,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.put_tx_hash_map(&hash, block, index);
    batch.commit().unwrap();
}

/// Lane Q, second fix round (READ-Q2 Q2-3): block 100 proposes a and b; a is
/// committed in 103 and `twin_a`, another transaction under a's short id, in
/// 106; b is committed in 104 and `twin_b`, under b's id, after it in 104.
/// Both commitments of each id lie inside 100's window, 100 the earliest
/// proposer of each.
struct FeeTwins {
    store: Arc<CkbadgerStore>,
    chain: TestCkbChain,
    a: ckb_types::core::TransactionView,
    b: ckb_types::core::TransactionView,
    twin_a: [u8; 32],
    twin_b: [u8; 32],
}

fn fee_twins(top: u64) -> FeeTwins {
    use ckb_types::prelude::*;
    let [a, b]: [ckb_types::core::TransactionView; 2] = proposal_fixture_txs(2).try_into().unwrap();
    let fees: std::collections::HashMap<[u8; 32], i64> =
        [(a.hash().unpack(), 10_000), (b.hash().unpack(), 20_000)].into();
    let (store, chain) = seed_canonical_chain(90..=top, &fees, |number, builder| match number {
        100 => builder
            .proposal(a.proposal_short_id())
            .proposal(b.proposal_short_id()),
        103 => builder.transaction(a.clone()),
        104 => builder.transaction(b.clone()),
        _ => builder,
    });
    let mut twin_a = [0x7Au8; 32];
    twin_a[..10].copy_from_slice(a.proposal_short_id().as_slice());
    let mut twin_b = [0x7Bu8; 32];
    twin_b[..10].copy_from_slice(b.proposal_short_id().as_slice());
    put_store_tx(&store, twin_a, 106, 1, 70_000);
    put_store_tx(&store, twin_b, 104, 2, 90_000);
    FeeTwins {
        store,
        chain,
        a,
        b,
        twin_a,
        twin_b,
    }
}

/// CKB pays a block's proposal reward once an id (ckb `proposal_reward`: the
/// window is walked from its last block back and the id is taken out at the
/// first transaction met, block order inside a block): of two transactions
/// under one id the one in the later block, the first by index when both are
/// in one. The basis counts that one, where it summed both (READ-Q2 Q2-3).
#[tokio::test]
async fn the_fee_basis_counts_the_one_commitment_an_id_ckb_pays_for() {
    use ckb_types::prelude::*;
    let FeeTwins {
        store,
        chain,
        a,
        b,
        twin_a,
        twin_b,
    } = fee_twins(110);
    let app = canonical_chain_router(store, chain).await;
    // the proposals route states all four (RFC 0020: all of them are proposed)
    let (_, proposals) = get_json(&app, "/blocks/100/proposals").await;
    let named: Vec<&serde_json::Value> = proposals["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row["commitments"].as_array().unwrap())
        .collect();
    assert_eq!(named.len(), 4, "{proposals}");
    let (status, json) = get_json(&app, "/blocks/100/proposal-fees").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["complete"], true, "{json}");
    assert_eq!(
        json["fees"], "90000",
        "twin_a's 70,000 and b's 20,000: {json}"
    );
    assert_eq!(json["transactionsCount"], 2, "{json}");
    assert_eq!(json["committedIn"], serde_json::json!([104, 106]), "{json}");
    let rows: Vec<(String, String, i64, String)> = json["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["proposalId"].as_str().unwrap().to_string(),
                row["txHash"].as_str().unwrap().to_string(),
                row["committedIn"].as_i64().unwrap(),
                row["fee"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            (
                hex0x(a.proposal_short_id().as_slice()),
                hex0x(&twin_a),
                106,
                "70000".to_string()
            ),
            (
                hex0x(b.proposal_short_id().as_slice()),
                hex0x(&tx_hash_of(&b)),
                104,
                "20000".to_string()
            ),
        ]
    );
    assert!(!json.to_string().contains(&hex::encode(twin_b)), "{json}");
}

/// The node's `get_block_economic_state` of block 100, finalized at
/// `finalized_at`, whose proposal reward is `proposal`.
async fn mount_proposal_reward(
    server: &MockServer,
    block_100: &[u8],
    finalized_at: &[u8],
    proposal: u64,
) {
    mount_consensus_rpc(server, mainnet_get_consensus_result()).await;
    mount_block_economic_state_rpc_with(
        server,
        &[(&hex0x(block_100), &hex0x(finalized_at))],
        MockMinerReward {
            proposal,
            ..MOCK_MINER_REWARD
        },
        std::time::Duration::ZERO,
    )
    .await;
}

/// Once the store holds the block that finalizes block 100's reward (111,
/// the window's last block and one more), the basis is checked against the
/// node's own figure: the sum of ⌊fee × 4/10⌋ over the counted transactions
/// is the reward's proposal part (READ-Q2 Q2-3): ⌊70,000 × 0.4⌋ + ⌊20,000 ×
/// 0.4⌋ = 36,000.
#[tokio::test]
async fn a_finalized_fee_basis_is_the_nodes_proposal_reward() {
    let FeeTwins { store, chain, .. } = fee_twins(111);
    let block_100 = store.get_block_header(100).unwrap().unwrap().hash;
    let block_111 = store.get_block_header(111).unwrap().unwrap().hash;
    let server = MockServer::start().await;
    mount_proposal_reward(&server, &block_100, &block_111, 36_000).await;
    let app = canonical_chain_router_with_rpc(store, chain, &server).await;
    let (status, json) = get_json(&app, "/blocks/100/proposal-fees").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["fees"], "90000", "{json}");
    // READ-Q3 Q3-3 b: the figure was asked of the node, once (with the check deleted the
    // answer above stands as well; this does not)
    assert_eq!(
        economic_state_requests(&server, &block_100).await,
        1,
        "the node's proposal reward of block 100 is what the basis is held against"
    );
}

/// How many `get_block_economic_state` requests for `block` the node received.
async fn economic_state_requests(server: &MockServer, block: &[u8]) -> usize {
    server
        .received_requests()
        .await
        .expect("wiremock records requests")
        .iter()
        .filter(|request| {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            body["method"] == "get_block_economic_state" && body["params"][0] == hex0x(block)
        })
        .count()
}

/// READ-Q3 Q3-3 a: a node behind the store (its tip below the finalizing
/// block) answers `null` for the reward: nothing to hold the basis against
/// yet, so the answer stands with no check.
#[tokio::test]
async fn a_node_that_has_not_finalized_the_reward_is_no_check_yet() {
    let FeeTwins { store, chain, .. } = fee_twins(111);
    let server = MockServer::start().await;
    mount_consensus_rpc(&server, mainnet_get_consensus_result()).await;
    mount_block_economic_state_not_finalized(&server).await;
    let app = canonical_chain_router_with_rpc(store, chain, &server).await;
    let (status, json) = get_json(&app, "/blocks/100/proposal-fees").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["fees"], "90000", "{json}");
}

/// READ-Q3 Q3-3 a: a node that does not answer the reward call is an error
/// naming the call, never an answer standing unchecked.
#[tokio::test]
async fn a_node_that_does_not_answer_the_reward_fails_naming_the_call() {
    let FeeTwins { store, chain, .. } = fee_twins(111);
    let server = MockServer::start().await;
    mount_consensus_rpc(&server, mainnet_get_consensus_result()).await;
    let app = canonical_chain_router_with_rpc(store, chain, &server).await;
    let (status, json) = get_json(&app, "/blocks/100/proposal-fees").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("get_block_economic_state(0x"), "{message}");
}

/// A basis the node's reward contradicts (a wrong basis, or a wrong fee in
/// the store) fails naming the block and both figures, where it stood beside
/// the right reward.
#[tokio::test]
async fn a_fee_basis_the_nodes_proposal_reward_contradicts_fails_naming_both() {
    let FeeTwins { store, chain, .. } = fee_twins(111);
    let block_100 = store.get_block_header(100).unwrap().unwrap().hash;
    let block_111 = store.get_block_header(111).unwrap().unwrap().hash;
    let server = MockServer::start().await;
    mount_proposal_reward(&server, &block_100, &block_111, 36_001).await;
    let app = canonical_chain_router_with_rpc(store, chain, &server).await;
    let (status, json) = get_json(&app, "/blocks/100/proposal-fees").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    for needle in ["block 100", "36000", "36001"] {
        assert!(message.contains(needle), "{needle} in {message}");
    }
}

/// The node's reward is of the chain whose block finalized it; a block the
/// store does not hold (a reorg the store has not caught up with) is another
/// chain's, and the two figures are not compared.
#[tokio::test]
async fn a_reward_finalized_on_a_chain_the_store_does_not_hold_is_not_compared() {
    let FeeTwins { store, chain, .. } = fee_twins(111);
    let block_100 = store.get_block_header(100).unwrap().unwrap().hash;
    let server = MockServer::start().await;
    mount_proposal_reward(&server, &block_100, &[0xEE; 32], 36_001).await;
    let app = canonical_chain_router_with_rpc(store, chain, &server).await;
    let (status, json) = get_json(&app, "/blocks/100/proposal-fees").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["fees"], "90000", "{json}");
}

/// ckb counts no proposal of the genesis block ("H(p) > H(0)": the reward
/// walk starts its proposal range at 1, the commit verifier stops at
/// genesis); block 0's zone is not a proposal the resolver counts either
/// (READ-Q2, the one difference from ckb). Block 1 proposed a, committed in
/// 10 (range 0..=8): block 1's proposal is the one it was committed on.
///
/// Re-pinned on purpose (lane Q third fix round, READ-Q3 Q3-1): the fee basis
/// is held at a tip where the check runs (12, block 1's finalizing block),
/// against the figure ckb's `proposal_reward` walk gives, worked out from the
/// walk, not from the route. Block 1 also proposed b, committed in 11.
/// Target 1, finalizing 12, parent 11, `competing_commit_start` =
/// max(12 - 9, 1 + 2) = 3:
/// - c = 11 (the parent, no `proposed` test): b is met, taken out, paid
///   ⌊20,000 × 4/10⌋ = 8,000;
/// - c = 10: `competing_proposal_start` = max(10 - 10, 1) = 1, block 1's own
///   zone joins `proposed`; a is met, taken out, not paid;
/// - c = 9 … 3: the same clamp, nothing left to meet.
///
/// The reward's proposal part is 8,000; it said `fees: "10000"`, a figure
/// ckb does not pay (its own check would have answered 500 on that block).
#[tokio::test]
async fn the_genesis_blocks_zone_is_no_proposal_a_commitment_was_made_on() {
    let BlockOne { store, chain, a } = block_one_chain();
    let block_1 = store.get_block_header(1).unwrap().unwrap().hash;
    let block_12 = store.get_block_header(12).unwrap().unwrap().hash;
    let server = MockServer::start().await;
    mount_proposal_reward(&server, &block_1, &block_12, 8_000).await;
    let app = canonical_chain_router_with_rpc(store, chain, &server).await;
    assert_eq!(
        fate_of(&fate_row(&app, 1, &a).await),
        serde_json::json!([commitment(
            &tx_hash_of(&a),
            10,
            true,
            serde_json::Value::Null
        )])
    );
    let (status, fees) = get_json(&app, "/blocks/1/proposal-fees").await;
    assert_eq!(status, StatusCode::OK, "{fees}");
    assert_eq!(fees["fees"], "20000", "{fees}");
    assert_eq!(fees["transactionsCount"], 1, "{fees}");
    assert_eq!(fees["committedIn"], serde_json::json!([11]), "{fees}");
    assert_eq!(economic_state_requests(&server, &block_1).await, 1);
}

/// The chain 0..=12 of the genesis-adjacent fee test: block 0 and block 1
/// propose a (fee 10,000), block 1 proposes b (fee 20,000); a is committed
/// in 10, b in 11.
struct BlockOne {
    store: Arc<CkbadgerStore>,
    chain: TestCkbChain,
    a: ckb_types::core::TransactionView,
}

fn block_one_chain() -> BlockOne {
    use ckb_types::prelude::*;
    let [a, b]: [ckb_types::core::TransactionView; 2] = proposal_fixture_txs(2).try_into().unwrap();
    let fees: std::collections::HashMap<[u8; 32], i64> =
        [(a.hash().unpack(), 10_000), (b.hash().unpack(), 20_000)].into();
    let (store, chain) = seed_canonical_chain(0..=12, &fees, |number, builder| match number {
        0 => builder.proposal(a.proposal_short_id()),
        1 => builder
            .proposal(a.proposal_short_id())
            .proposal(b.proposal_short_id()),
        10 => builder.transaction(a.clone()),
        11 => builder.transaction(b.clone()),
        _ => builder,
    });
    BlockOne { store, chain, a }
}

/// READ-Q3 Q3-2: the node's figure is the block detail's kept answer where
/// it is there (one kept answer, one key): the fee basis read after the
/// block's page asks the node nothing more. (Block 1: its own cellbase pays
/// no reward, so its page needs no older block.)
#[tokio::test]
async fn the_fee_basis_takes_the_reward_the_block_detail_kept() {
    let BlockOne { store, chain, .. } = block_one_chain();
    let block_1 = store.get_block_header(1).unwrap().unwrap().hash;
    let block_12 = store.get_block_header(12).unwrap().unwrap().hash;
    let server = MockServer::start().await;
    mount_proposal_reward(&server, &block_1, &block_12, 8_000).await;
    let app = canonical_chain_router_with_rpc(store, chain, &server).await;
    let (status, block) = get_json(&app, "/blocks/1").await;
    assert_eq!(status, StatusCode::OK, "{block}");
    assert_eq!(block["rewardBreakdown"]["proposal"], "8000", "{block}");
    let asked = economic_state_requests(&server, &block_1).await;
    let (status, json) = get_json(&app, "/blocks/1/proposal-fees").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["fees"], "20000", "{json}");
    assert_eq!(
        economic_state_requests(&server, &block_1).await,
        asked,
        "the fee basis asked the node again for the reward the block detail kept"
    );
}

/// Lane Q, second fix round (READ-Q2 Q2-6 c): `window.closed` and the fee
/// basis's `complete` are one fact, the store holding the window's last
/// block: open at `to - 1`, closed at `to`, on both routes.
#[tokio::test]
async fn the_window_closes_when_the_store_holds_its_last_block() {
    for (top, closed) in [(109u64, false), (110, true)] {
        let app = proposal_fate_fixture(top, &[]).await;
        let (status, json) = get_json(&app, "/blocks/100/proposals").await;
        assert_eq!(status, StatusCode::OK, "{json}");
        assert_eq!(
            json["window"],
            serde_json::json!({ "from": 102, "to": 110, "closed": closed }),
            "tip {top}: {json}"
        );
        let (status, fees) = get_json(&app, "/blocks/100/proposal-fees").await;
        assert_eq!(status, StatusCode::OK, "{fees}");
        assert_eq!(fees["complete"], closed, "tip {top}: {fees}");
    }
}

// ---------------------------------------------------------------------------
// Polish batch 4, lane Q (closing P1-2): a proposal row states what became of
// the transaction its short id names. Block #21,120,342 carried, in its uncle
// (#21,120,340's sibling), four proposals that #21,120,340 had already made
// itself; #21,120,342 committed the four on #21,120,340's proposals, before
// the uncle copies' window (#21,120,344 …) opened. The route looked for a
// commitment inside each proposal's own window only, so it served the four
// as never committed, and the page said of the four transactions it lists as
// committed here that they were "Not committed in its proposal window".
// ---------------------------------------------------------------------------

/// The transactions of the proposal-fate chain.
struct FateTxs {
    /// Proposed by 100, then again by an uncle (a sibling at 100) that 102
    /// includes; committed in 102 on 100's proposal (the finding's case).
    a: ckb_types::core::TransactionView,
    /// Proposed by 100, committed inside its window, in 105.
    b: ckb_types::core::TransactionView,
    /// Proposed by 101 and again by 103, committed in 106: inside both windows.
    c: ckb_types::core::TransactionView,
    /// Proposed by 100, never committed.
    d: ckb_types::core::TransactionView,
    /// Carried by 102's uncle, never committed.
    e: ckb_types::core::TransactionView,
    /// Proposed by 100, not committed in its window (102..=110); proposed
    /// again by 112's uncle (at 111) and committed in 114.
    f: ckb_types::core::TransactionView,
}

fn fate_txs() -> FateTxs {
    let [a, b, c, d, e, f]: [ckb_types::core::TransactionView; 6] =
        proposal_fixture_txs(6).try_into().unwrap();
    FateTxs { a, b, c, d, e, f }
}

/// The proposal-fate chain `90..=top` (window {2, 10}), plus `extra` hash-map
/// rows: other canonical transactions whose hashes the test chooses.
async fn proposal_fate_fixture(top: u64, extra: &[([u8; 32], i64, i32)]) -> axum::Router {
    let (store, chain) = proposal_fate_chain(top, extra);
    canonical_chain_router(store, chain).await
}

/// The chain and store of [`proposal_fate_fixture`].
fn proposal_fate_chain(
    top: u64,
    extra: &[([u8; 32], i64, i32)],
) -> (Arc<CkbadgerStore>, TestCkbChain) {
    let FateTxs { a, b, c, d, e, f } = fate_txs();
    let (store, chain) =
        seed_canonical_chain(
            90..=top,
            &Default::default(),
            |number, builder| match number {
                100 => builder
                    .proposal(a.proposal_short_id())
                    .proposal(b.proposal_short_id())
                    .proposal(d.proposal_short_id())
                    .proposal(f.proposal_short_id()),
                101 => builder.proposal(c.proposal_short_id()),
                102 => builder
                    .uncle(uncle_carrying(
                        100,
                        &[a.proposal_short_id(), e.proposal_short_id()],
                    ))
                    .transaction(a.clone()),
                103 => builder.proposal(c.proposal_short_id()),
                105 => builder.transaction(b.clone()),
                106 => builder.transaction(c.clone()),
                112 => builder.uncle(uncle_carrying(111, &[f.proposal_short_id()])),
                114 => builder.transaction(f.clone()),
                _ => builder,
            },
        );
    let mut batch = StoreBatch::new(store.as_ref());
    for (hash, block, index) in extra {
        batch.put_tx_hash_map(hash, *block, *index);
    }
    batch.commit().unwrap();
    (store, chain)
}

fn hex0x(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(bytes))
}

/// The row of `/blocks/{number}/proposals` for the short id of `tx`.
async fn fate_row(
    app: &axum::Router,
    number: u64,
    tx: &ckb_types::core::TransactionView,
) -> serde_json::Value {
    use ckb_types::prelude::*;
    let (status, json) = get_json(app, &format!("/blocks/{number}/proposals")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let id = hex0x(tx.proposal_short_id().as_slice());
    json["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["proposalId"] == id)
        .unwrap_or_else(|| panic!("block {number} lists no proposal {id}: {json}"))
        .clone()
}

/// What a row says of the transactions its id names: one entry each, in chain
/// order (`commitments`).
fn fate_of(row: &serde_json::Value) -> serde_json::Value {
    row["commitments"].clone()
}

/// One entry of a row's `commitments`: the transaction (by hash), the block
/// that committed it, whether inside the proposal's window, and the other
/// block's proposal it was committed on (`null`: this one).
fn commitment(
    tx_hash: &[u8],
    block: i64,
    in_window: bool,
    on: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "txHash": hex0x(tx_hash),
        "blockNumber": block,
        "inWindow": in_window,
        "committedOn": on,
    })
}

fn tx_hash_of(tx: &ckb_types::core::TransactionView) -> [u8; 32] {
    use ckb_types::prelude::*;
    tx.hash().unpack()
}

fn on_block(number: i64) -> serde_json::Value {
    serde_json::json!({ "blockNumber": number, "uncle": null })
}

fn nothing() -> serde_json::Value {
    serde_json::json!([])
}

/// The finding's case: an uncle's copy of a proposal the chain had already
/// made is answered with the transaction's commitment, before this copy's
/// window opened, and the block whose proposal it was committed on.
#[tokio::test]
async fn an_uncle_copy_states_the_commitment_made_on_an_earlier_proposal() {
    let FateTxs { a, e, .. } = fate_txs();
    let app = proposal_fate_fixture(115, &[]).await;

    let row = fate_row(&app, 102, &a).await;
    assert_eq!(row["uncle"]["number"], 100, "{row}");
    assert_eq!(
        fate_of(&row),
        serde_json::json!([commitment(&tx_hash_of(&a), 102, false, on_block(100))]),
        "102's window is 104..=112: its copy did not commit a, 100's proposal did, in 102"
    );
    // 100's own proposal is the one it was committed on: inside its window
    assert_eq!(
        fate_of(&fate_row(&app, 100, &a).await),
        serde_json::json!([commitment(
            &tx_hash_of(&a),
            102,
            true,
            serde_json::Value::Null
        )])
    );
    // the uncle's other proposal was never committed anywhere
    assert_eq!(fate_of(&fate_row(&app, 102, &e).await), nothing());
}

/// A proposal committed inside its own window, on its own proposal.
#[tokio::test]
async fn a_proposal_committed_in_its_window_on_its_own_proposal() {
    let FateTxs { b, .. } = fate_txs();
    let app = proposal_fate_fixture(115, &[]).await;
    assert_eq!(
        fate_of(&fate_row(&app, 100, &b).await),
        serde_json::json!([commitment(
            &tx_hash_of(&b),
            105,
            true,
            serde_json::Value::Null
        )])
    );
}

/// Proposed twice on the main chain, committed inside both windows: each
/// block's row has the commitment, and the later one names the earlier block,
/// whose proposal the chain counts (the earliest in the commit's window, the
/// one CKB pays the proposal reward for).
#[tokio::test]
async fn a_proposal_made_twice_names_the_first_on_the_later_row() {
    let FateTxs { c, .. } = fate_txs();
    let app = proposal_fate_fixture(115, &[]).await;
    assert_eq!(
        fate_of(&fate_row(&app, 101, &c).await),
        serde_json::json!([commitment(
            &tx_hash_of(&c),
            106,
            true,
            serde_json::Value::Null
        )])
    );
    assert_eq!(
        fate_of(&fate_row(&app, 103, &c).await),
        serde_json::json!([commitment(&tx_hash_of(&c), 106, true, on_block(101))])
    );
}

/// Not committed in its window, committed after it closed on a later
/// proposal (an uncle's, included by 112): the row names both.
#[tokio::test]
async fn a_proposal_committed_after_its_window_on_a_later_proposal() {
    let FateTxs { f, .. } = fate_txs();
    let app = proposal_fate_fixture(115, &[]).await;
    let row = fate_row(&app, 100, &f).await;
    let fate = fate_of(&row);
    assert_eq!(fate.as_array().unwrap().len(), 1, "{row}");
    assert_eq!(fate[0]["txHash"], hex0x(&tx_hash_of(&f)), "{row}");
    assert_eq!(fate[0]["blockNumber"], 114, "{row}");
    assert_eq!(fate[0]["inWindow"], false, "{row}");
    assert_eq!(fate[0]["committedOn"]["blockNumber"], 112, "{row}");
    assert_eq!(fate[0]["committedOn"]["uncle"]["number"], 111, "{row}");
}

/// Never committed, its window closed: nothing anywhere.
#[tokio::test]
async fn a_proposal_never_committed_with_its_window_closed() {
    let FateTxs { d, .. } = fate_txs();
    let (store, chain) = proposal_fate_chain(115, &[]);
    // the store holds 111, which finalizes 100's reward: the fee basis (a's and b's fees, 0 in
    // this fixture) is checked against the node's proposal reward (READ-Q2 Q2-3)
    let block_100 = store.get_block_header(100).unwrap().unwrap().hash;
    let block_111 = store.get_block_header(111).unwrap().unwrap().hash;
    let server = MockServer::start().await;
    mount_proposal_reward(&server, &block_100, &block_111, 0).await;
    let app = canonical_chain_router_with_rpc(store, chain, &server).await;
    assert_eq!(fate_of(&fate_row(&app, 100, &d).await), nothing());
    // Lane Q fix round (READ-Q Q2): the proposals answer states its window itself, closed once the
    // store holds its last block, so the row's "not committed" needs no other read
    let (_, json) = get_json(&app, "/blocks/100/proposals").await;
    assert_eq!(
        json["window"],
        serde_json::json!({ "from": 102, "to": 110, "closed": true }),
        "{json}"
    );
    let (_, fees) = get_json(&app, "/blocks/100/proposal-fees").await;
    assert_eq!(fees["complete"], true, "{fees}");
}

/// While a window is still open: a proposal not committed yet has nothing,
/// and an uncle's copy of one the chain committed before that window opened
/// already states the commitment.
#[tokio::test]
async fn a_proposal_whose_window_is_still_open() {
    let FateTxs { a, e, f, .. } = fate_txs();
    let app = proposal_fate_fixture(104, &[]).await;
    assert_eq!(fate_of(&fate_row(&app, 102, &e).await), nothing());
    assert_eq!(fate_of(&fate_row(&app, 100, &f).await), nothing());
    assert_eq!(
        fate_of(&fate_row(&app, 102, &a).await),
        serde_json::json!([commitment(&tx_hash_of(&a), 102, false, on_block(100))])
    );
    let (_, json) = get_json(&app, "/blocks/102/proposals").await;
    assert_eq!(
        json["window"],
        serde_json::json!({ "from": 104, "to": 112, "closed": false }),
        "the store's tip is 104: the window runs on, {json}"
    );
    let (_, fees) = get_json(&app, "/blocks/102/proposal-fees").await;
    assert_eq!(fees["complete"], false, "{fees}");
}

/// A short id is ten bytes of a transaction hash. A cellbase and a genesis
/// transaction share one only by chance: the chain commits them without a
/// proposal (RFC 0020: commitment is of non-cellbase transactions; block 0
/// is the spec's), so they are told apart and are not what it names.
#[tokio::test]
async fn a_cellbase_or_genesis_transaction_sharing_a_short_id_is_not_its_commitment() {
    use ckb_types::prelude::*;
    let FateTxs { d, .. } = fate_txs();
    let mut cellbase = [0xC5u8; 32];
    cellbase[..10].copy_from_slice(d.proposal_short_id().as_slice());
    let mut genesis = [0x6Eu8; 32];
    genesis[..10].copy_from_slice(d.proposal_short_id().as_slice());
    let app = proposal_fate_fixture(115, &[(cellbase, 107, 0), (genesis, 0, 1)]).await;
    assert_eq!(fate_of(&fate_row(&app, 100, &d).await), nothing());
}

/// Lane Q fix round (READ-Q Q1): two canonical transactions under one short
/// id are a legal chain state — RFC 0020: "when multiple transactions share
/// the same txpids, all of them are considered proposed" — and the id names
/// every one of them. a (committed in 102) shares its id with three more: one
/// in 102 too, one in 107, one in 111. 100's window is 102..=110, the uncle
/// copy's (in 102) 104..=112; 111's proposal range is 101..=109, where the
/// copy (102) is the earliest to carry the id.
#[tokio::test]
async fn every_transaction_a_short_id_names_is_stated_with_its_block_and_window() {
    use ckb_types::prelude::*;
    let FateTxs { a, .. } = fate_txs();
    let twin = |tail: u8| {
        let mut hash = [tail; 32];
        hash[..10].copy_from_slice(a.proposal_short_id().as_slice());
        hash
    };
    let (same_block, other_block, outside) = (twin(0x7A), twin(0x7B), twin(0x7C));
    let app = proposal_fate_fixture(
        115,
        &[
            (same_block, 102, 2),
            (other_block, 107, 1),
            (outside, 111, 1),
        ],
    )
    .await;
    let copy = serde_json::json!({
        "blockNumber": 102,
        "uncle": fate_row(&app, 102, &a).await["uncle"],
    });
    assert_eq!(copy["uncle"]["number"], 100, "{copy}");
    assert_eq!(
        fate_of(&fate_row(&app, 100, &a).await),
        serde_json::json!([
            commitment(&tx_hash_of(&a), 102, true, serde_json::Value::Null),
            commitment(&same_block, 102, true, serde_json::Value::Null),
            commitment(&other_block, 107, true, serde_json::Value::Null),
            commitment(&outside, 111, false, copy),
        ])
    );
    assert_eq!(
        fate_of(&fate_row(&app, 102, &a).await),
        serde_json::json!([
            commitment(&tx_hash_of(&a), 102, false, on_block(100)),
            commitment(&same_block, 102, false, on_block(100)),
            commitment(&other_block, 107, true, on_block(100)),
            commitment(&outside, 111, true, serde_json::Value::Null),
        ])
    );
}

/// Lane Q fix round (READ-Q Q8): the route reads the store's view. A block the
/// node holds but the store has not indexed yet has committed nothing yet: the
/// node commits a in 102, the store stands at 101, and 100's row says nothing
/// committed, its window open.
#[tokio::test]
async fn a_commitment_the_store_has_not_indexed_is_not_stated_yet() {
    let FateTxs { a, .. } = fate_txs();
    let (store, chain) =
        seed_canonical_chain_indexed_to(90..=102, 101, &Default::default(), |number, builder| {
            match number {
                100 => builder.proposal(a.proposal_short_id()),
                102 => builder.transaction(a.clone()),
                _ => builder,
            }
        });
    let app = canonical_chain_router(store, chain).await;
    let row = fate_row(&app, 100, &a).await;
    assert_eq!(fate_of(&row), nothing(), "{row}");
    let (_, json) = get_json(&app, "/blocks/100/proposals").await;
    assert_eq!(
        json["window"],
        serde_json::json!({ "from": 102, "to": 110, "closed": false })
    );
}

/// Lane Q, second fix round (READ-Q2 Q2-7): a block of a commitment's
/// proposal range is read from the node BY THE STORE'S HASH, as every other
/// reader of the node's rows reads one, never by the node's number index.
/// During a reorg the node may already index another block at a height the
/// store has not rolled back yet; ckb's `detach_block` deletes a detached
/// block's index and transaction-info rows only, so its header, uncles and
/// proposals rows are still read whole. The first fix round's fixture pinned a
/// 500 here, a failure that need not exist; the sibling the node indexes at
/// 95 proposes `a` itself, so a zone read from it would move `a`'s earliest
/// proposal to 95.
#[tokio::test]
async fn a_range_block_is_read_by_the_stores_hash_while_the_node_indexes_another() {
    let FateTxs { a, .. } = fate_txs();
    let blocks = canonical_blocks(90..=105, |number, builder| match number {
        100 => builder.proposal(a.proposal_short_id()),
        102 => builder.transaction(a.clone()),
        _ => builder,
    });
    let store = index_canonical_blocks(&blocks, 105, &Default::default());
    // the node attached a sibling at 95 (in 102's proposal range, 92..=100): its number
    // index names the sibling, the store's block keeps its rows
    let sibling = blocks[5]
        .as_advanced_builder()
        .proposal(a.proposal_short_id())
        .build();
    assert_eq!(sibling.number(), 95);
    assert_ne!(sibling.hash(), blocks[5].hash());
    let mut node_blocks = blocks.clone();
    node_blocks.push(sibling);
    let app = canonical_chain_router(store, seed_ckb_chain(&node_blocks)).await;
    // committed in 102 on 100's own proposal: the store's 95 proposed nothing
    assert_eq!(
        fate_of(&fate_row(&app, 100, &a).await),
        serde_json::json!([commitment(
            &tx_hash_of(&a),
            102,
            true,
            serde_json::Value::Null
        )])
    );
}

/// The store indexed a block the node does not hold (re-pinned on purpose in
/// the second fix round, READ-Q2 Q2-7: it was "the node holds another block
/// there"): a 500 naming the height and the store's hash, never a zone read
/// from another block.
#[tokio::test]
async fn a_range_block_the_node_does_not_hold_fails_naming_it() {
    let FateTxs { a, .. } = fate_txs();
    let (store, chain) =
        seed_canonical_chain(
            90..=105,
            &Default::default(),
            |number, builder| match number {
                100 => builder.proposal(a.proposal_short_id()),
                102 => builder.transaction(a.clone()),
                _ => builder,
            },
        );
    // the store's header at 95 (in 102's proposal range, 92..=100) names a block the node lacks
    let mut header = store.get_block_header(95).unwrap().unwrap();
    header.hash = vec![0x95; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(95, &header);
    batch.commit().unwrap();
    let app = canonical_chain_router(store, chain).await;
    let (status, json) = get_json(&app, "/blocks/100/proposals").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    for needle in ["block 95 0x".to_string(), hex::encode([0x95u8; 32])] {
        assert!(message.contains(&needle), "{needle} in {message}");
    }
    assert!(message.contains("not in the node DB"), "{message}");
}

/// A canonical transaction with the short id, committed where no block in its
/// proposal range proposed it, breaks the chain's rule: an error naming it.
#[tokio::test]
async fn a_commitment_with_no_proposal_in_its_range_fails() {
    use ckb_types::prelude::*;
    let FateTxs { d, .. } = fate_txs();
    let mut stray = [0x5Du8; 32];
    stray[..10].copy_from_slice(d.proposal_short_id().as_slice());
    let app = proposal_fate_fixture(115, &[(stray, 113, 1)]).await;
    let (status, json) = get_json(&app, "/blocks/100/proposals").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains(&hex0x(&stray)), "{message}");
    assert!(message.contains("113"), "{message}");
}

// ---------------------------------------------------------------------------
// Lane R-B · R-10: blocks of one UTC+8 calendar day (CH-27 "Blocks of <date>").
// ---------------------------------------------------------------------------

/// Headers around the 2024-03-01 UTC+8 day (which starts at
/// 2024-02-29T16:00:00Z). Block 3's raw timestamp steps back into the previous
/// day, which CKB allows; its monotone chain time (the running maximum) keeps
/// it on 2024-03-01. No block falls on 2024-03-03.
fn seed_blocks_by_day_fixture(store: &CkbadgerStore) {
    seed_block_headers_at(
        store,
        &[
            (0, utc_ms("2024-02-28T15:00:00Z")),     // 2024-02-28 23:00 UTC+8
            (1, utc_ms("2024-02-29T15:59:59.999Z")), // 2024-02-29 23:59:59.999
            (2, utc_ms("2024-02-29T16:00:00Z")),     // 2024-03-01 00:00
            (3, utc_ms("2024-02-29T15:59:00Z")),     // raw: 02-29; chain time: 03-01
            (4, utc_ms("2024-03-01T15:59:59.999Z")), // 2024-03-01 23:59:59.999
            (5, utc_ms("2024-03-01T16:00:00Z")),     // 2024-03-02 00:00
            (6, utc_ms("2024-03-03T17:00:00Z")),     // 2024-03-04 01:00, the tip
        ],
    );
}

fn block_ref(number: i64) -> serde_json::Value {
    serde_json::json!({
        "number": number,
        "hash": format!("0x{}", hex::encode([(number % 251) as u8; 32])),
    })
}

/// R-10: the first block whose chain time is at or after the day's start and
/// the last block whose chain time is before the next day's start, exactly —
/// on the monotone chain clock, so a raw timestamp that steps back stays on
/// its chain-time day.
#[tokio::test]
async fn blocks_by_day_names_the_first_and_last_block_of_a_utc8_day() {
    let store = test_store();
    seed_blocks_by_day_fixture(&store);
    let app = create_router(test_config(store)).await;

    for (date, first, last, complete) in [
        ("2024-02-28", 0, 0, true),
        ("2024-02-29", 1, 1, true),
        ("2024-03-01", 2, 4, true),
        ("2024-03-02", 5, 5, true),
        ("2024-03-04", 6, 6, false),
    ] {
        let (status, json) = get_json(&app, &format!("/blocks/by-day/{date}")).await;
        assert_eq!(status, StatusCode::OK, "{date}: {json}");
        assert_eq!(json["date"], date, "{json}");
        assert_eq!(json["first"], block_ref(first), "{date}: {json}");
        assert_eq!(json["last"], block_ref(last), "{date}: {json}");
        assert_eq!(json["blocksCount"], last - first + 1, "{date}: {json}");
        assert_eq!(json["complete"], complete, "{date}: {json}");
    }
    let (_, day) = get_json(&app, "/blocks/by-day/2024-03-01").await;
    assert_eq!(day["startMs"], utc_ms("2024-02-29T16:00:00Z"), "{day}");
    assert_eq!(day["endMs"], utc_ms("2024-03-01T16:00:00Z"), "{day}");
}

/// R-10: a day before genesis, after the indexed tip, or inside the indexed
/// range with no block is a 404 naming the day; a malformed date is a 400.
#[tokio::test]
async fn blocks_by_day_refuses_days_without_blocks_and_malformed_dates() {
    let store = test_store();
    seed_blocks_by_day_fixture(&store);
    let app = create_router(test_config(store)).await;

    for date in ["2024-02-27", "2024-03-03", "2024-03-05"] {
        let (status, json) = get_json(&app, &format!("/blocks/by-day/{date}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{date}: {json}");
        assert!(
            json["message"].as_str().unwrap().contains(date),
            "{date}: {json}"
        );
    }
    for date in ["2024-13-01", "20240301", "2024-03-01T00:00"] {
        let (status, json) = get_json(&app, &format!("/blocks/by-day/{date}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{date}: {json}");
    }
}
