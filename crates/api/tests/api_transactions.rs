use crate::common::*;
use ckbadger_store::TxCyclesWrite;

#[tokio::test]
async fn block_transaction_list_requires_node_proposal_evidence() {
    let store = test_store();
    let hash = [0xA7u8; 32];
    let second_hash = [0xA8u8; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        7,
        &CachedBlockHeader {
            hash: vec![0xB7; 32],
            timestamp: 1_700_000_000_000,
            epoch_number: 0,
            epoch_index: 0,
            epoch_length: 1,
            dao: vec![0; 32],
            transactions_count: 2,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0x1e083126,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_000_000,
        },
    );
    batch.put_tx_hash_map(&hash, 7, 0);
    batch.put_tx_hash_map(&second_hash, 7, 1);
    batch.put_tx_index(
        7,
        0,
        &TxIndexEntry {
            tx_hash: hash,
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
    batch.put_tx_index(
        7,
        1,
        &TxIndexEntry {
            tx_hash: second_hash,
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: 1,
            fee: 100,
            tx_size: 100,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.commit().unwrap();
    let mut config = test_config(store);
    config.ckb_db_path = "/missing/redesign-node-test".into();
    let app = create_router(config).await;
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/transactions?block_number=7&limit=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(json["message"].as_str().unwrap().contains("CKB RocksDB"));
}

#[tokio::test]
async fn committed_detail_uses_transaction_output_data_without_cell_data_cf() {
    use ckb_types::bytes::Bytes;
    use ckb_types::core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder};
    use ckb_types::packed;
    use ckb_types::prelude::*;

    let store = test_store();
    seed_genesis_baseline(&store);
    let lock = packed::Script::new_builder()
        .code_hash(packed::Byte32::new([0x11; 32]))
        .hash_type(ckb_types::core::ScriptHashType::Type.into())
        .args(Bytes::new().pack())
        .build();
    let output = packed::CellOutput::new_builder()
        .capacity(10_000_000_000u64.pack())
        .lock(lock)
        .build();
    let tx = TransactionBuilder::default()
        .output(output)
        .output_data(Bytes::from(vec![1u8, 2, 3]).pack())
        .build();
    let tx_hash: [u8; 32] = tx.hash().unpack();
    let block = BlockBuilder::default()
        .number(7u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(tx)
        .build();
    let block_hash: [u8; 32] = block.hash().unpack();
    let chain = seed_ckb_chain(&[block]);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        7,
        &CachedBlockHeader {
            hash: block_hash.to_vec(),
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
            cycles: None,
            chain_time_ms: 1_700_000_000_000,
        },
    );
    batch.put_tx_hash_map(&tx_hash, 7, 0);
    batch.put_tx_index(
        7,
        0,
        &TxIndexEntry {
            tx_hash,
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 0,
            outputs_count: 1,
            fee: 0,
            tx_size: 100,
            cycles: None,
            semantic_tags: 0,
        },
    );
    for output in 0..1 {
        batch.put_live_cell_marker_by_outpoint(&tx_hash, output, 7);
    }
    batch.commit().unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    ))
    .await;
    let (status, json) = get_json(
        &app,
        &format!("/transactions/0x{}/detail", hex::encode(tx_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["outputs"][0]["commonKnowledgeSize"], "44", "{json}");
}

/// A2 at the transaction detail's two node-DB sites (round 3 of lane "rvom
/// harvest, no re-sync", item 5: the reader found A2 tested at the pool output
/// only): a committed transaction's stored INPUT and node OUTPUT each go
/// through the one lock -> address path, and every lock has an address, one
/// with 600 bytes of args too. (A lock that is no CKB script cannot reach
/// these two sites: a node output's code hash is the packed 32 bytes and a
/// stored cell's a fixed array, and both hash types are read through the one
/// table before the address.)
///
/// RE-PINNED (A1; it was
/// `committed_detail_serves_a_null_address_only_for_a_lock_with_no_address_form`,
/// which expected `address: null` for the lock with 600 bytes of args on main's
/// ruling of 71725c86, "no address form"; RFC 0021 sets no length limit, 1,023
/// characters is the `bech32` crate's): that input and that output carry the
/// reference address.
#[tokio::test]
async fn committed_detail_serves_the_address_of_a_lock_with_600_bytes_of_args() {
    use ckb_types::bytes::Bytes;
    use ckb_types::core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder};
    use ckb_types::packed;
    use ckb_types::prelude::*;

    let store = test_store();
    seed_genesis_baseline(&store);
    let secp = default_lock_code_hash();
    let lock = |args: &[u8]| {
        packed::Script::new_builder()
            .code_hash(packed::Byte32::from_slice(&secp).unwrap())
            .hash_type(ckb_types::core::ScriptHashType::Type.into())
            .args(Bytes::copy_from_slice(args).pack())
            .build()
    };
    let output = |args: &[u8]| {
        packed::CellOutput::new_builder()
            .capacity(1_000_000_000_000u64.pack())
            .lock(lock(args))
            .build()
    };
    let prev = packed::OutPoint::new_builder()
        .tx_hash(packed::Byte32::new([0x44; 32]))
        .index(0u32.pack())
        .build();
    let tx = TransactionBuilder::default()
        .input(packed::CellInput::new(prev, 0))
        .output(output(&[0x11; 20]))
        .output(output(&[0x11; 600]))
        .output_data(Bytes::new().pack())
        .output_data(Bytes::new().pack())
        .build();
    let tx_hash: [u8; 32] = tx.hash().unpack();
    let block = BlockBuilder::default()
        .number(7u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(tx)
        .build();
    let block_hash: [u8; 32] = block.hash().unpack();
    let chain = seed_ckb_chain(&[block]);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        7,
        &CachedBlockHeader {
            hash: block_hash.to_vec(),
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
            cycles: None,
            chain_time_ms: 1_700_000_000_000,
        },
    );
    batch.put_tx_hash_map(&tx_hash, 7, 0);
    batch.put_tx_index(
        7,
        0,
        &TxIndexEntry {
            tx_hash,
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: 2,
            fee: 0,
            tx_size: 1000,
            cycles: None,
            semantic_tags: 0,
        },
    );
    // the spent cell, under a lock with 600 bytes of args
    batch.put_cell(
        &[0x44; 32],
        0,
        &LiveCellInfo {
            capacity: 2_000_000_000_000,
            lock_code_hash: secp.clone().try_into().unwrap(),
            lock_hash_type: 1,
            lock_args: vec![0x11; 600],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        },
        5,
    );
    for output in 0..2 {
        batch.put_live_cell_marker_by_outpoint(&tx_hash, output, 7);
    }
    batch.commit().unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    ))
    .await;
    let (status, json) = get_json(
        &app,
        &format!("/transactions/0x{}/detail", hex::encode(tx_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let ordinary =
        ckbadger_api::utils::script_to_address(&secp, 1, &[0x11; 20], "mainnet").unwrap();
    assert_eq!(
        json["inputs"][0]["address"], SECP_ARGS_600_OF_11_ADDRESS,
        "{json}"
    );
    assert_eq!(
        json["inputs"][0]["lock"]["args"],
        format!("0x{}", "11".repeat(600))
    );
    assert_eq!(json["outputs"][0]["address"], ordinary, "{json}");
    assert_eq!(
        json["outputs"][1]["address"], SECP_ARGS_600_OF_11_ADDRESS,
        "{json}"
    );
    assert_eq!(
        json["outputs"][1]["lock"]["args"],
        format!("0x{}", "11".repeat(600))
    );
}

#[tokio::test]
async fn committed_detail_rejects_missing_indexed_input_cell() {
    use ckb_types::bytes::Bytes;
    use ckb_types::core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder};
    use ckb_types::packed;
    use ckb_types::prelude::*;

    let store = test_store();
    seed_genesis_baseline(&store);
    let lock = packed::Script::new_builder()
        .code_hash(packed::Byte32::new([0x11; 32]))
        .hash_type(ckb_types::core::ScriptHashType::Type.into())
        .args(Bytes::new().pack())
        .build();
    let output = packed::CellOutput::new_builder()
        .capacity(10_000_000_000u64.pack())
        .lock(lock)
        .build();
    let prev = packed::OutPoint::new_builder()
        .tx_hash(packed::Byte32::new([0x44; 32]))
        .index(0u32.pack())
        .build();
    let tx = TransactionBuilder::default()
        .input(packed::CellInput::new(prev, 0))
        .output(output)
        .output_data(Bytes::from(vec![1u8, 2, 3]).pack())
        .build();
    let tx_hash: [u8; 32] = tx.hash().unpack();
    let block = BlockBuilder::default()
        .number(7u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(tx)
        .build();
    let block_hash: [u8; 32] = block.hash().unpack();
    let chain = seed_ckb_chain(&[block]);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        7,
        &CachedBlockHeader {
            hash: block_hash.to_vec(),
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
            cycles: None,
            chain_time_ms: 1_700_000_000_000,
        },
    );
    batch.put_tx_hash_map(&tx_hash, 7, 0);
    batch.put_tx_index(
        7,
        0,
        &TxIndexEntry {
            tx_hash,
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 100,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    ))
    .await;
    let (status, json) = get_json(
        &app,
        &format!("/transactions/0x{}/detail", hex::encode(tx_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .contains("missing indexed input cell"),
        "{json}"
    );
}

#[tokio::test]
async fn block_transaction_list_rejects_missing_indexed_header() {
    let store = test_store();
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_tx_index(
        7,
        0,
        &TxIndexEntry {
            tx_hash: [0xA7; 32],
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
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/transactions?block_number=7")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn indexed_transaction_rejects_missing_header_on_detail_and_lifecycle() {
    let store = test_store();
    let hash = [0x91; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_tx_hash_map(&hash, 7, 0);
    batch.put_tx_index(
        7,
        0,
        &TxIndexEntry {
            tx_hash: hash,
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: 1,
            fee: 100,
            tx_size: 100,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    for suffix in ["", "/lifecycle"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/transactions/0x{}{suffix}",
                        hex::encode(hash)
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "{suffix}"
        );
    }
}

#[tokio::test]
async fn block_transaction_list_rejects_invalid_stored_timestamp() {
    let store = test_store();
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        7,
        &CachedBlockHeader {
            hash: vec![0xB7; 32],
            timestamp: 1_700_000_000_000,
            epoch_number: 0,
            epoch_index: 0,
            epoch_length: 1,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0x1e083126,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_000_000,
        },
    );
    batch.put_tx_index(
        7,
        0,
        &TxIndexEntry {
            tx_hash: [0xA7; 32],
            is_cellbase: true,
            timestamp: i64::MAX,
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
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/transactions?block_number=7")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn test_transaction_detail_returns_pending_mempool_transaction() {
    let store = test_store();
    // The tx-output builder reads `baseline.virtual_occupied` once per request
    // (fail-fast if absent), so a synced-chain baseline must be present.
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let hash = pending_tx_hash_hex();
    mount_pending_transaction_rpc(&server, &hash, "pending").await;
    // The store is empty: the input can only come from the node, as output 0
    // of the transaction that created it.
    mount_transaction_rpc(
        &server,
        funding_transaction_rpc_response("0x174876e974", &format!("0x{}", "33".repeat(20))),
    )
    .await;

    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!("/api/v1/transactions/{hash}/detail"))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["hash"], hash);
    assert_eq!(json["status"], "pending");
    assert_eq!(json["poolStatus"], "pending");
    assert_eq!(json["interpretation"]["status"], "complete");
    assert!(json["pendingSince"].as_str().is_some());
    assert_eq!(json["blockNumber"], serde_json::Value::Null);
    assert_eq!(json["blockHash"], serde_json::Value::Null);
    assert_eq!(json["index"], serde_json::Value::Null);
    assert_eq!(json["confirmations"], serde_json::Value::Null);
    assert_eq!(json["timestamp"], serde_json::Value::Null);
    assert_eq!(json["inputsCount"], 1);
    assert_eq!(json["outputsCount"], 1);
    assert_eq!(json["fee"], "372");
    // Resolved from the node, so the input side is now reported exactly:
    // 100_000_000_000 output + 372 fee, and 8 + 32 + 1 + 20 occupied bytes.
    assert_eq!(json["inputsCapacity"], "100000000372");
    assert_eq!(
        json["inputsCommonKnowledgeSize"],
        serde_json::Value::from("61")
    );
    assert_eq!(
        json["outputsCommonKnowledgeSize"],
        serde_json::Value::from("61")
    );
    assert_eq!(json["outputs"][0]["commonKnowledgeSize"], "61");
    assert_eq!(json["inputs"][0]["capacity"], "100000000372");
    assert_eq!(
        json["inputs"][0]["lock"]["codeHash"],
        TEST_SECP_LOCK_CODE_HASH
    );
    assert!(
        json["inputs"][0]["address"]
            .as_str()
            .unwrap()
            .starts_with("ckb1"),
        "a resolved input must carry its owner's address: {:?}",
        json["inputs"][0]["address"]
    );
    assert!(json["txSize"].as_i64().unwrap() > 0);
    assert_eq!(json["cycles"], 21000);
    assert_eq!(json["witnessesAvailable"], true);
    assert_eq!(
        json["witnesses"][0],
        "0x5500000010000000550000004100000000000000"
    );
    assert_eq!(
        json["inputs"][0]["previousOutput"]["txHash"],
        pending_previous_output_hash_hex()
    );
    assert_eq!(json["outputs"][0]["capacity"], "100000000000");
    // This output is at block 0 but its lock args are not the Satoshi dead
    // address, so it must NOT be tagged as a genesis special burn cell.
    assert_eq!(json["outputs"][0]["cellType"], "plain");
    assert_eq!(
        json["outputs"][0]["virtualCommonKnowledgeSize"],
        serde_json::Value::Null
    );
}

/// A POOL transaction paying the Satoshi dead-address pubkey hash is not the
/// genesis burn cell: `genesis_special_burn` (and its `virtualUsedCapacity`)
/// describe block 0's cells only. This test used to assert the opposite — the
/// pool branch passed block number 0 for every uncommitted transaction.
#[tokio::test]
async fn pending_tx_paying_the_satoshi_address_is_not_a_genesis_burn() {
    let store = test_store();
    // Seed the synced-chain baseline; `seed_genesis_baseline` uses mainnet's
    // 8.4B burnt * 6/10 == 504e15 shannons, the value asserted below.
    seed_genesis_baseline(&store);

    let server = MockServer::start().await;
    let hash = pending_tx_hash_hex();
    let satoshi_args = format!(
        "0x{}",
        hex::encode(ckbadger_common::dao::SATOSHI_PUBKEY_HASH)
    );
    let rpc_response = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "transaction": {
                "hash": hash,
                "version": "0x0",
                "cell_deps": [],
                "header_deps": [],
                "inputs": [
                    {
                        "previous_output": {
                            "tx_hash": pending_previous_output_hash_hex(),
                            "index": "0x0"
                        },
                        "since": "0x0"
                    }
                ],
                "outputs": [
                    {
                        "capacity": "0x174876e800",
                        "lock": {
                            "code_hash": format!("0x{}", "11".repeat(32)),
                            "hash_type": "type",
                            "args": satoshi_args
                        },
                        "type": null
                    }
                ],
                "outputs_data": ["0x"],
                "witnesses": ["0x"]
            },
            "cycles": "0x5208",
            "fee": "0x174",
            "time_added_to_pool": pending_tx_pool_timestamp_hex(),
            "min_replace_fee": "0x175",
            "tx_status": {
                "status": "pending",
                "block_hash": null,
                "block_number": null,
                "reason": null
            }
        }
    });
    mount_transaction_rpc(&server, rpc_response).await;
    mount_transaction_rpc(
        &server,
        funding_transaction_rpc_response("0x174876e974", &format!("0x{}", "33".repeat(20))),
    )
    .await;

    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!("/api/v1/transactions/{hash}/detail"))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["outputs"][0]["cellType"], "plain");
    assert_eq!(
        json["outputs"][0]["virtualCommonKnowledgeSize"],
        serde_json::Value::Null
    );
}

/// The genesis block's cellbase, committed but not yet indexed (the store is
/// empty): its Satoshi output IS the genesis burn cell and carries the
/// network's `baseline.virtual_occupied`; its pseudo-input spends no cell, so
/// it is served (fee 0) rather than reported as unresolved.
#[tokio::test]
async fn committed_unindexed_genesis_cellbase_tags_the_satoshi_output() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let hash = pending_tx_hash_hex();
    let cellbase_input = format!("0x{}", "00".repeat(32));
    let mut response = transaction_rpc_response(
        &hash,
        &[(&cellbase_input, u32::MAX)],
        vec![serde_json::json!({
            "capacity": "0x174876e800",
            "lock": {
                "code_hash": format!("0x{}", "11".repeat(32)),
                "hash_type": "type",
                "args": format!("0x{}", hex::encode(ckbadger_common::dao::SATOSHI_PUBKEY_HASH))
            },
            "type": null
        })],
        vec!["0x".to_string()],
        "committed",
        Some((0, &format!("0x{}", "92".repeat(32)))),
    );
    response["result"]["cycles"] = serde_json::json!("0x0");
    mount_transaction_rpc(&server, response).await;

    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json:?}");
    assert_eq!(json["isCellbase"], true);
    assert_eq!(json["blockNumber"], 0);
    assert_eq!(json["fee"], "0");
    assert_eq!(json["interpretation"]["status"], "complete");
    assert_eq!(json["outputs"][0]["cellType"], "genesis_special_burn");
    assert_eq!(
        json["outputs"][0]["virtualCommonKnowledgeSize"],
        "504000000000000000"
    );
}

/// A pool transaction paying a `data2` lock (any VM2 script) is attributed to
/// that lock's address, and `/tx` renders the lock with the label the node
/// used. The mirror once mapped `data2` to byte 3 — CKB's wire value is 4 — so
/// it hashed the lock into a script hash no address has: the payee's page
/// showed nothing pending and `/tx` 500'd on the unknown byte.
#[tokio::test]
async fn pending_tx_with_data2_lock_is_attributed_to_its_address() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let hash = pending_tx_hash_hex();

    let mut response_json = pending_transaction_rpc_response(&hash, "pending");
    response_json["result"]["transaction"]["outputs"][0]["lock"]["hash_type"] =
        serde_json::json!("data2");
    mount_transaction_rpc(&server, response_json).await;
    mount_transaction_rpc(
        &server,
        funding_transaction_rpc_response("0x174876e974", &format!("0x{}", "33".repeat(20))),
    )
    .await;
    mount_tx_pool_rpc(&server, &[(&hash, pending_tx_pool_timestamp_hex())]).await;

    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let state = test_app_state(config);
    let outcome = refresh_pool_mirror_once(&state, &server.uri()).await;
    assert_eq!(outcome.error, None);
    assert_eq!(outcome.entry_errors, 0, "{outcome:?}");
    let app = create_router_with_state(state).await;

    let payee = ckbadger_common::script_to_address(&[0x11; 32], 4, &[0x22; 20], "mainnet")
        .expect("data2 is a valid full-address hash_type");
    let (status, json) = get_json(&app, &format!("/addresses/{payee}/activities")).await;
    assert_eq!(status, StatusCode::OK, "{json:?}");
    let rows = json["data"].as_array().unwrap();
    assert_eq!(
        rows.len(),
        1,
        "the data2 payee must see its pending tx: {json:?}"
    );
    assert_eq!(rows[0]["txHash"], hash);
    assert_eq!(rows[0]["poolStatus"], "pending");

    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json:?}");
    assert_eq!(json["outputs"][0]["lock"]["hashType"], "data2");
    assert_eq!(json["outputs"][0]["address"], payee);
}

/// A node that cannot answer is an error with context, not an input silently
/// reported as missing.
#[tokio::test]
async fn test_pending_transaction_fails_loudly_when_the_node_cannot_resolve_inputs() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let hash = pending_tx_hash_hex();
    mount_pending_transaction_rpc(&server, &hash, "pending").await;
    Mock::given(method("POST"))
        .and(body_partial_json(serde_json::json!({
            "method": "get_transaction",
            "params": [pending_previous_output_hash_hex()]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": { "code": -32000, "message": "node is busy" }
        })))
        .mount(&server)
        .await;

    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/transactions/{hash}/detail"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        json["message"].as_str().unwrap().contains("node is busy"),
        "the node's own failure must reach the caller: {:?}",
        json["message"]
    );
}

/// The window between node commit and local index: the node has the
/// transaction in a block, this process's store does not have it yet. It is
/// served provisionally rather than 404, so the pool row that links here is not
/// a dead link for those seconds (hours during bulk sync).
///
/// Fixture = what a real node returns: a committed transaction carries no pool
/// `fee`, and its input is SPENT by it — no live-cell answer exists. The input
/// resolves from the parent transaction's body; the fee is Σinputs − Σoutputs.
#[tokio::test]
async fn test_committed_but_unindexed_transaction_is_served_provisionally() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let hash = pending_tx_hash_hex();
    let mut response_json = pending_transaction_rpc_response(&hash, "committed");
    response_json["result"]["tx_status"]["block_number"] = serde_json::json!("0x1092");
    response_json["result"]["tx_status"]["block_hash"] =
        serde_json::json!(format!("0x{}", "33".repeat(32)));
    response_json["result"]["fee"] = serde_json::Value::Null;
    response_json["result"]["time_added_to_pool"] = serde_json::Value::Null;
    response_json["result"]["min_replace_fee"] = serde_json::Value::Null;
    mount_transaction_rpc(&server, response_json).await;
    mount_transaction_rpc(
        &server,
        funding_transaction_rpc_response("0x174876e974", &format!("0x{}", "33".repeat(20))),
    )
    .await;

    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json:?}");
    assert_eq!(json["status"], "committed");
    assert_eq!(json["poolStatus"], "committed_awaiting_index");
    // The tx page links the committing block while indexing (lane F contract):
    // a committed response never has a null block number.
    assert_eq!(json["blockNumber"], 4242);
    assert_eq!(json["blockHash"], format!("0x{}", "33".repeat(32)));
    assert_eq!(json["timestamp"], serde_json::Value::Null);
    assert_eq!(json["confirmations"], serde_json::Value::Null);
    assert_eq!(json["interpretation"]["status"], "complete");

    let inputs_capacity: u128 = json["inputsCapacity"].as_str().unwrap().parse().unwrap();
    let outputs_capacity: u128 = json["outputsCapacity"].as_str().unwrap().parse().unwrap();
    assert_eq!(
        json["fee"],
        (inputs_capacity - outputs_capacity).to_string()
    );
    assert_eq!(json["fee"], "372");
    let input = &json["inputs"][0];
    assert_eq!(input["capacity"], "100000000372");
    assert_eq!(input["lock"]["codeHash"], TEST_SECP_LOCK_CODE_HASH);
    assert!(
        input["address"].as_str().unwrap().starts_with("ckb1"),
        "a spent input still carries its owner's address: {input:?}"
    );
}

/// With the mirror off there is no snapshot to hold a pool parent, yet a
/// chained pool spend still resolves: the node answers `get_transaction` for
/// pool transactions too.
#[tokio::test]
async fn pending_tx_whose_parent_is_also_pending_resolves_without_the_mirror() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let hash = pending_tx_hash_hex();
    mount_pending_transaction_rpc(&server, &hash, "pending").await;
    let mut parent =
        funding_transaction_rpc_response("0x174876e974", &format!("0x{}", "33".repeat(20)));
    parent["result"]["tx_status"] = serde_json::json!({
        "status": "pending",
        "block_hash": null,
        "block_number": null,
        "reason": null
    });
    mount_transaction_rpc(&server, parent).await;

    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    config.pool_mirror_enabled = false;
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json:?}");
    assert_eq!(json["poolStatus"], "pending");
    assert_eq!(json["interpretation"]["status"], "complete");
    assert_eq!(json["inputs"][0]["capacity"], "100000000372");
    assert_eq!(json["fee"], "372");
}

/// An input whose parent the node does not know cannot be resolved YET (the
/// parent was evicted, or has not propagated). The response is a retryable
/// 503, never a 200 carrying unresolved inputs and no fee.
#[tokio::test]
async fn pending_tx_with_unknown_parent_returns_503() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let hash = pending_tx_hash_hex();
    mount_pending_transaction_rpc(&server, &hash, "pending").await;
    mount_transaction_unknown_to_node(&server, &pending_previous_output_hash_hex()).await;

    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{json:?}");
    assert_eq!(json["error"], "service_unavailable");
    let message = json["message"].as_str().unwrap();
    assert!(
        message.contains(&pending_previous_output_hash_hex()) && message.contains("retry"),
        "the 503 must name the unknown parent and say to retry: {message}"
    );
}

/// A pending Nervos DAO withdrawal completion is served with its EXACT fee:
/// Σinputs + compensation − Σoutputs, the compensation priced from the deposit
/// and request headers' accumulated rates and the request cell's own occupied
/// capacity (RFC-0023).
///
/// Numbers are the common DAO test vector
/// `compensation_uses_the_cells_actual_occupied_capacity`: a 300 CKB cell
/// occupying 142 CKB (lock args 60 bytes + DAO type + 8-byte data), AR 10_000 →
/// 11_000, compensation 15.8 CKB.
#[tokio::test]
async fn pending_dao_withdrawal_is_served_with_its_exact_fee() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let hash = pending_tx_hash_hex();
    let request_tx = format!("0x{}", "d1".repeat(32));
    let request_block = format!("0x{}", "b1".repeat(32));
    let deposit_block_number: u64 = 1_000;
    let fee: u64 = 1_000;
    let request_capacity: u64 = 300_00000000;
    let compensation: u64 = 15_80000000;

    mount_transaction_rpc(
        &server,
        transaction_rpc_response(
            &request_tx,
            &[(&format!("0x{}", "d0".repeat(32)), 0)],
            vec![serde_json::json!({
                "capacity": format!("0x{request_capacity:x}"),
                "lock": {
                    "code_hash": TEST_SECP_LOCK_CODE_HASH,
                    "hash_type": "type",
                    "args": format!("0x{}", "44".repeat(60))
                },
                "type": {
                    "code_hash": ckbadger_indexer::parser::dao::DAO_CODE_HASH,
                    "hash_type": "type",
                    "args": "0x"
                }
            })],
            vec![format!(
                "0x{}",
                hex::encode(deposit_block_number.to_le_bytes())
            )],
            "committed",
            Some((2_000, &request_block)),
        ),
    )
    .await;
    mount_transaction_rpc(
        &server,
        transaction_rpc_response(
            &hash,
            &[(&request_tx, 0)],
            vec![serde_json::json!({
                "capacity": format!("0x{:x}", request_capacity + compensation - fee),
                "lock": {
                    "code_hash": TEST_SECP_LOCK_CODE_HASH,
                    "hash_type": "type",
                    "args": format!("0x{}", "44".repeat(20))
                },
                "type": null
            })],
            vec!["0x".to_string()],
            "pending",
            None,
        ),
    )
    .await;
    mount_header_rpc(
        &server,
        deposit_block_number,
        &format!("0x{}", "b0".repeat(32)),
        10_000,
    )
    .await;
    mount_header_rpc(&server, 2_000, &request_block, 11_000).await;

    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json:?}");
    assert_eq!(json["interpretation"]["status"], "complete", "{json:?}");
    assert_eq!(json["inputs"][0]["capacity"], request_capacity.to_string());
    assert_eq!(json["fee"], fee.to_string());
}

/// Lane J6 (READ-J6 K2): the pool builder states each Nervos DAO cell's
/// phase from the cell's own data, as the committed one does (`dao_phase`): a
/// pending deposit's new deposit cell, and a pending request's deposit input
/// and the withdrawing output it becomes, naming its deposit's block. No other
/// cell has a phase (absent, not null).
#[tokio::test]
async fn pending_transactions_state_each_nervos_dao_cells_phase() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let parent = format!("0x{}", "d2".repeat(32));
    let parent_block = format!("0x{}", "b2".repeat(32));
    let deposit_tx = pending_tx_hash_hex();
    let request_tx = format!("0x{}", "ac".repeat(32));
    let ckb: u64 = 100_000_000;
    let cell = |capacity: u64, dao: bool| {
        serde_json::json!({
            "capacity": format!("0x{capacity:x}"),
            "lock": {
                "code_hash": TEST_SECP_LOCK_CODE_HASH,
                "hash_type": "type",
                "args": format!("0x{}", "44".repeat(20))
            },
            "type": if dao {
                serde_json::json!({
                    "code_hash": ckbadger_indexer::parser::dao::DAO_CODE_HASH,
                    "hash_type": "type",
                    "args": "0x"
                })
            } else {
                serde_json::Value::Null
            }
        })
    };
    let deposit_data = format!("0x{}", "00".repeat(8));
    // the committed parent: a deposit cell (made at block 1,000) and two plain cells
    mount_transaction_rpc(
        &server,
        transaction_rpc_response(
            &parent,
            &[(&format!("0x{}", "d0".repeat(32)), 0)],
            vec![
                cell(300 * ckb, true),
                cell(1_000 * ckb, false),
                cell(1_000 * ckb, false),
            ],
            vec![deposit_data.clone(), "0x".into(), "0x".into()],
            "committed",
            Some((1_000, &parent_block)),
        ),
    )
    .await;
    // pending: a plain cell into a new deposit cell and its change
    mount_transaction_rpc(
        &server,
        transaction_rpc_response(
            &deposit_tx,
            &[(&parent, 1)],
            vec![cell(500 * ckb, true), cell(500 * ckb - 1_000, false)],
            vec![deposit_data.clone(), "0x".into()],
            "pending",
            None,
        ),
    )
    .await;
    // pending: the deposit cell into a withdrawing cell naming block 1,000, a plain cell paying
    mount_transaction_rpc(
        &server,
        transaction_rpc_response(
            &request_tx,
            &[(&parent, 0), (&parent, 2)],
            vec![cell(300 * ckb, true), cell(1_000 * ckb - 1_000, false)],
            vec![
                format!("0x{}", hex::encode(1_000u64.to_le_bytes())),
                "0x".into(),
            ],
            "pending",
            None,
        ),
    )
    .await;

    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;
    let deposit = serde_json::json!({ "phase": "deposit" });

    let (status, json) = get_json(&app, &format!("/transactions/{deposit_tx}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["status"], "pending", "{json}");
    assert!(json["inputs"][0].get("daoPhase").is_none(), "{json}");
    assert_eq!(json["outputs"][0]["cellType"], "nervos-dao", "{json}");
    assert_eq!(json["outputs"][0]["daoPhase"], deposit, "{json}");
    assert!(json["outputs"][1].get("daoPhase").is_none(), "{json}");

    let (status, json) = get_json(&app, &format!("/transactions/{request_tx}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["status"], "pending", "{json}");
    assert_eq!(json["inputs"][0]["daoPhase"], deposit, "{json}");
    assert!(json["inputs"][1].get("daoPhase").is_none(), "{json}");
    assert_eq!(
        json["outputs"][0]["daoPhase"],
        serde_json::json!({ "phase": "withdrawing", "depositBlock": "1000" }),
        "{json}"
    );
    assert!(json["outputs"][1].get("daoPhase").is_none(), "{json}");
}

#[tokio::test]
async fn test_transaction_detail_prefers_committed_store_over_mempool() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let hash = pending_tx_hash_hex();
    let hash_bytes = hex::decode(hash.strip_prefix("0x").unwrap()).unwrap();
    insert_committed_transaction(&store, &hash_bytes);
    mount_pending_transaction_rpc(&server, &hash, "pending").await;

    use ckb_types::{
        core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder},
        packed,
        prelude::*,
    };
    let lock = packed::Script::new_builder()
        .code_hash(packed::Byte32::new([0x11; 32]))
        .hash_type(1u8.into())
        .args(ckb_types::bytes::Bytes::from(vec![0; 20]).pack())
        .build();
    let node_tx = TransactionBuilder::default()
        .input(
            packed::CellInput::new_builder()
                .previous_output(
                    packed::OutPoint::new_builder()
                        .tx_hash(packed::Byte32::new([0xab; 32]))
                        .index(0u32.pack())
                        .build(),
                )
                .build(),
        )
        .output(
            packed::CellOutput::new_builder()
                .capacity(10_000_000_000u64.pack())
                .lock(lock.clone())
                .build(),
        )
        .output_data(ckb_types::bytes::Bytes::new().pack())
        .build()
        .fake_hash(packed::Byte32::from_slice(&hash_bytes).unwrap());
    let mut batch = StoreBatch::new(store.as_ref());
    let cell = LiveCellInfo {
        capacity: 10_000_001_234,
        lock_code_hash: [0x11; 32],
        lock_hash_type: 1,
        lock_args: vec![0; 20],
        type_code_hash: None,
        type_hash_type: None,
        type_args: None,
        data_size: 0,
        udt_amount: None,
        data_hash: None,
    };
    batch.put_cell(&[0xab; 32], 0, &cell, 320);
    batch.put_live_cell_marker_by_outpoint(&hash_bytes, 0, 321);
    batch.commit().unwrap();
    store
        .persist_tx_cycles(
            321,
            0,
            &hash_bytes.clone().try_into().unwrap(),
            TxCyclesWrite::Groups(&ckbadger_common::cycles_task::TransactionCycles {
                block_hash: [0x44; 32],
                cycles: 333,
                groups: vec![ckbadger_common::cycles_task::ScriptGroupCycles {
                    script_hash: lock.calc_script_hash().as_slice().try_into().unwrap(),
                    group_type: ckbadger_common::cycles_task::ScriptGroupKind::Lock,
                    cycles: 333,
                }],
            }),
        )
        .unwrap();
    let block = BlockBuilder::default()
        .number(321u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1000).pack())
        .transaction(node_tx)
        .build();
    let chain = seed_ckb_chain(&[block]);
    let mut config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!("/api/v1/transactions/{hash}/detail"))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["hash"], hash);
    assert_eq!(json["status"], "committed");
    assert_eq!(json["blockNumber"], 321);
    assert_eq!(json["fee"], "1234");
    // `txSize` is the serialized size in block (molecule 222 + the 4-byte offset
    // slot), the size the node, explorer and wallets report — and the same size
    // `feeRate` divides by, so the two fields reproduce each other:
    // 1234 * 1000 / 226 = 5460.
    assert_eq!(json["txSize"], 226);
    assert_eq!(json["feeRate"], "5460");
    assert_eq!(
        json["feeRate"].as_str().unwrap(),
        (1234u128 * 1000 / json["txSize"].as_u64().unwrap() as u128).to_string(),
        "feeRate must be reproducible from the served txSize"
    );
    assert_eq!(json["cycles"], 333);
    assert_eq!(json["cyclesStatus"], "complete");
    assert_eq!(json["inputs"].as_array().unwrap().len(), 1);
    assert_eq!(json["outputs"][0]["status"], "live");
    let groups = json["scriptGroups"].as_array().unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0]["cycles"], "333");
    assert_eq!(groups[0]["ran"], true);
    assert!(groups[1]["cycles"].is_null());
    assert_eq!(groups[1]["ran"], false);
    assert_eq!(groups[0]["scriptHash"], groups[1]["scriptHash"]);
}

#[tokio::test]
async fn test_pending_transaction_committed_only_routes_return_explicit_error() {
    let store = test_store();
    let server = MockServer::start().await;
    let hash = pending_tx_hash_hex();
    mount_pending_transaction_rpc(&server, &hash, "pending").await;

    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let state = test_app_state(config);
    state
        .pool_mirror
        .publish(healthy_pool_snapshot(vec![make_test_pool_record(
            &hex::decode(hash.trim_start_matches("0x")).unwrap(),
            &[0x11; 32],
            0,
            1,
            ckbadger_api::pool::PoolStatus::Pending,
        )]));
    let app = router_from_state(state);

    let cell_deps_request = Request::builder()
        .uri(format!("/api/v1/transactions/{hash}/cell-deps"))
        .body(Body::empty())
        .unwrap();
    let cell_deps_response = app.clone().oneshot(cell_deps_request).await.unwrap();
    assert_eq!(cell_deps_response.status(), StatusCode::BAD_REQUEST);
    let cell_deps_body = cell_deps_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let cell_deps_json: serde_json::Value = serde_json::from_slice(&cell_deps_body).unwrap();
    assert!(cell_deps_json["message"]
        .as_str()
        .unwrap()
        .contains("pending"));

    let lifecycle_request = Request::builder()
        .uri(format!("/api/v1/transactions/{hash}/lifecycle"))
        .body(Body::empty())
        .unwrap();
    let lifecycle_response = app.clone().oneshot(lifecycle_request).await.unwrap();
    assert_eq!(lifecycle_response.status(), StatusCode::BAD_REQUEST);
    let lifecycle_body = lifecycle_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let lifecycle_json: serde_json::Value = serde_json::from_slice(&lifecycle_body).unwrap();
    assert!(lifecycle_json["message"]
        .as_str()
        .unwrap()
        .contains("pending"));

    let graph_request = Request::builder()
        .uri(format!("/api/v1/graph/transaction/{hash}"))
        .body(Body::empty())
        .unwrap();
    let graph_response = app.oneshot(graph_request).await.unwrap();
    assert_eq!(graph_response.status(), StatusCode::BAD_REQUEST);
    let graph_body = graph_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let graph_json: serde_json::Value = serde_json::from_slice(&graph_body).unwrap();
    assert!(graph_json["message"].as_str().unwrap().contains("pending"));
}

#[tokio::test]
async fn test_transaction_not_found() {
    let store = test_store();
    let config = test_config(store);
    let app = create_router(config).await;

    let hash = "0x".to_string() + &"ab".repeat(32);
    let request = Request::builder()
        .uri(format!("/api/v1/transactions/{}", hash))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

// ---------------------------------------------------------------------------
// R4-E bug 3: /transactions/{hash}/lifecycle must honour proposal zones carried
// by *uncles* embedded in a window block, not just the main chain block's own
// `proposals()`. CKB consensus counts uncle proposal zones, so a tx proposed
// only inside an uncle used to report `proposedIn: null`.
// ---------------------------------------------------------------------------

/// One block of the fixture chain: its own proposal zone plus the proposal zones
/// of the uncles it embeds.
struct ProposalZone {
    number: u64,
    proposals: Vec<Vec<u8>>,
    uncles: Vec<(u64, Vec<Vec<u8>>)>,
}

fn build_fixture_block(zone: &ProposalZone) -> ckb_types::core::BlockView {
    use ckb_types::core::{BlockBuilder, EpochNumberWithFraction};
    use ckb_types::packed::ProposalShortId;
    use ckb_types::prelude::*;

    let proposal_id = |raw: &Vec<u8>| ProposalShortId::from_slice(raw).expect("10-byte short id");
    // Non-genesis headers must carry a well-formed epoch (length > index > 0-length).
    let epoch = EpochNumberWithFraction::new(1, 0, 1800);

    let mut uncle_views = Vec::new();
    for (uncle_number, uncle_proposals) in &zone.uncles {
        let mut uncle = BlockBuilder::default()
            .number(uncle_number.pack())
            .epoch(epoch.pack());
        for raw in uncle_proposals {
            uncle = uncle.proposal(proposal_id(raw));
        }
        uncle_views.push(uncle.build().as_uncle());
    }

    let mut builder = BlockBuilder::default()
        .number(zone.number.pack())
        .epoch(epoch.pack());
    for raw in &zone.proposals {
        builder = builder.proposal(proposal_id(raw));
    }
    for uncle in uncle_views {
        builder = builder.uncle(uncle);
    }
    builder.build()
}

/// Seed a committed transaction plus the [commit-10, commit-2] proposal window in
/// both stores: ckbadger block headers (hash + timestamp) and a CKB-node-format
/// RocksDB holding the real blocks.
fn seed_lifecycle_fixture(
    tx_hash: &[u8],
    commit_block: i64,
    zones: &[ProposalZone],
) -> (Arc<CkbadgerStore>, TestCkbChain) {
    use ckb_types::prelude::*;

    let store = test_store();
    let blocks: Vec<ckb_types::core::BlockView> = (commit_block - 10..=commit_block - 2)
        .filter(|number| *number >= 0)
        .map(|number| {
            zones
                .iter()
                .find(|zone| zone.number == number as u64)
                .map(build_fixture_block)
                .unwrap_or_else(|| {
                    build_fixture_block(&ProposalZone {
                        number: number as u64,
                        proposals: vec![],
                        uncles: vec![],
                    })
                })
        })
        .collect();

    let mut batch = StoreBatch::new(store.as_ref());
    let header = |hash: Vec<u8>, number: i64| CachedBlockHeader {
        hash,
        timestamp: 1_700_000_000_000 + number,
        epoch_number: 1,
        epoch_index: 0,
        epoch_length: 1800,
        dao: vec![0; 32],
        transactions_count: 1,
        uncles_count: 0,
        proposals_count: 0,
        compact_target: 0,
        miner_lock_hash: None,
        cycles: None,
        chain_time_ms: 1_700_000_000_000 + number,
    };
    for block in &blocks {
        let hash: [u8; 32] = block.hash().unpack();
        batch.put_block_header(
            block.number() as i64,
            &header(hash.to_vec(), block.number() as i64),
        );
    }
    batch.put_block_header(commit_block, &header(vec![0xC0; 32], commit_block));
    batch.put_tx_hash_map(tx_hash, commit_block, 0);
    batch.put_tx_index(
        commit_block,
        0,
        &TxIndexEntry {
            tx_hash: tx_hash
                .try_into()
                .expect("fixture transaction hash is 32 bytes"),
            is_cellbase: false,
            timestamp: 1_700_000_000_000 + commit_block,
            inputs_count: 1,
            outputs_count: 1,
            fee: 1000,
            tx_size: 500,
            cycles: Some(1000),
            semantic_tags: 0,
        },
    );
    batch.put_tx_actions(&make_test_tx_actions(
        &[0x21; 32],
        tx_hash,
        &[0xC0; 32],
        commit_block,
        0,
        1000,
        0,
    ));
    batch.put_cell(
        tx_hash,
        0,
        &LiveCellInfo {
            capacity: 10_000_000_000,
            lock_code_hash: [0x11; 32],
            lock_hash_type: 1,
            lock_args: vec![0; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        },
        commit_block,
    );
    batch.commit().unwrap();
    store
        .update_sync_status(|s| {
            s.tip_block_number = commit_block + 100;
        })
        .unwrap();

    let chain = seed_ckb_chain(&blocks);
    (store, chain)
}

#[tokio::test]
async fn lifecycle_rejects_an_unavailable_node_reader() {
    let tx_hash = vec![0x7b; 32];
    let (store, _chain) = seed_lifecycle_fixture(&tx_hash, 100, &[]);
    let mut config = test_config(store);
    config.ckb_db_path = "/nonexistent/ckbadger-review-node-db".into();
    let app = create_router(config).await;
    let (status, json) = get_json(
        &app,
        &format!("/transactions/0x{}/lifecycle", hex::encode(&tx_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .contains("requires the CKB node DB reader"),
        "{json}"
    );
}

#[tokio::test]
async fn lifecycle_rejects_missing_or_malformed_proposal_headers() {
    let tx_hash = vec![0x7b; 32];
    for malformed in [false, true] {
        let (store, chain) = seed_lifecycle_fixture(&tx_hash, 100, &[]);
        store
            .delete_cf(
                store.cf_block_headers(),
                &ckbadger_store::keys::encode_block_num(90),
            )
            .unwrap();
        if malformed {
            let mut header = store.get_block_header(100).unwrap().unwrap();
            header.hash = vec![1, 2];
            let mut batch = StoreBatch::new(&store);
            batch.put_block_header(90, &header);
            batch.commit().unwrap();
        }
        let config = test_config_with_ckb_db_path(
            store.clone(),
            store,
            chain.path.clone(),
            Some(chain.cleanup.clone()),
        );
        let app = create_router(config).await;
        let (status, json) = get_json(
            &app,
            &format!("/transactions/0x{}/lifecycle", hex::encode(&tx_hash)),
        )
        .await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
        assert!(json["message"].as_str().unwrap().contains("90"), "{json}");
    }
}

#[tokio::test]
async fn test_transaction_lifecycle_honours_uncle_proposal_zone() {
    let tx_hash = vec![0x7b; 32];
    let short_id = tx_hash[..10].to_vec();
    let other_id = vec![0x9f; 10];
    let commit_block = 442i64;

    // The tx's short id appears ONLY in the proposals of an uncle (#438) embedded
    // in main block 440; block 440's own proposal zone holds a different id.
    let zones = vec![
        ProposalZone {
            number: 434,
            proposals: vec![],
            uncles: vec![],
        },
        ProposalZone {
            number: 437,
            proposals: vec![other_id.clone()],
            uncles: vec![],
        },
        ProposalZone {
            number: 440,
            proposals: vec![other_id.clone()],
            uncles: vec![(438, vec![short_id.clone()])],
        },
    ];
    let (store, chain) = seed_lifecycle_fixture(&tx_hash, commit_block, &zones);

    let config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    let app = create_router(config).await;

    let (status, json) = get_json(
        &app,
        &format!("/transactions/0x{}/lifecycle", hex::encode(&tx_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["phase"], "committed");
    assert_eq!(
        json["proposedIn"]["blockNumber"], 440,
        "uncle-borne proposals belong to the main-chain block that embeds the uncle, got {}",
        json["proposedIn"]
    );
    assert_eq!(json["commitmentDistance"], commit_block - 440);
    assert_eq!(json["proposedInUncle"]["blockNumber"], 438);
    assert_eq!(json["committedIn"]["blockNumber"], commit_block);
    let (status, rows) =
        get_json(&app, &format!("/transactions?block_number={commit_block}")).await;
    assert_eq!(status, StatusCode::OK, "{rows}");
    assert_eq!(rows["data"][0]["proposalOrigin"]["blockNumber"], 440);
    assert_eq!(rows["data"][0]["proposalOrigin"]["distance"], 2);
    assert_eq!(rows["data"][0]["proposalOrigin"]["uncle"]["number"], 438);
    assert_eq!(rows["data"][0]["outputCapacity"], "10000000000");
    assert_eq!(rows["data"][0]["cycles"], 1000);
    assert_eq!(rows["data"][0]["cyclesStatus"], "complete");
}

#[tokio::test]
async fn test_transaction_lifecycle_reports_earliest_main_proposal() {
    // Control: a tx proposed directly in the main proposal zone still reports the
    // earliest window block, and carries no uncle attribution.
    let tx_hash = vec![0x3c; 32];
    let short_id = tx_hash[..10].to_vec();
    let commit_block = 442i64;

    let zones = vec![
        ProposalZone {
            number: 434,
            proposals: vec![],
            uncles: vec![],
        },
        ProposalZone {
            number: 435,
            proposals: vec![short_id.clone()],
            uncles: vec![],
        },
        ProposalZone {
            number: 437,
            proposals: vec![short_id.clone()],
            uncles: vec![],
        },
    ];
    let (store, chain) = seed_lifecycle_fixture(&tx_hash, commit_block, &zones);

    let config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    let app = create_router(config).await;

    let (status, json) = get_json(
        &app,
        &format!("/transactions/0x{}/lifecycle", hex::encode(&tx_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["proposedIn"]["blockNumber"], 435);
    assert_eq!(json["commitmentDistance"], commit_block - 435);
    assert_eq!(json["proposedInUncle"], serde_json::Value::Null);
}

#[tokio::test]
async fn test_transaction_lifecycle_prefers_main_zone_over_uncle_in_same_block() {
    // When one block proposes the tx both directly and through an uncle, the
    // direct main-chain proposal owns the attribution.
    let tx_hash = vec![0x5e; 32];
    let short_id = tx_hash[..10].to_vec();
    let commit_block = 442i64;

    let zones = vec![ProposalZone {
        number: 436,
        proposals: vec![short_id.clone()],
        uncles: vec![(433, vec![short_id.clone()])],
    }];
    let (store, chain) = seed_lifecycle_fixture(&tx_hash, commit_block, &zones);

    let config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    let app = create_router(config).await;

    let (status, json) = get_json(
        &app,
        &format!("/transactions/0x{}/lifecycle", hex::encode(&tx_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["proposedIn"]["blockNumber"], 436);
    assert_eq!(json["proposedInUncle"], serde_json::Value::Null);
}

// ---------------------------------------------------------------------------
// Audited bug (2026-08-01 night, agent E): /transactions/{hash}/cell-deps
// answered `200 []` both when the CKB RocksDB reader was unavailable and when
// the transaction did not exist — a silent-empty shape that made "no deps",
// "no reader", and "no such tx" indistinguishable. Fail-fast contract: reader
// unavailable -> 5xx with context; tx nonexistent -> 404.
// ---------------------------------------------------------------------------

fn unknown_transaction_rpc_response() -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "transaction": null,
            "cycles": null,
            "fee": null,
            "min_replace_fee": null,
            "time_added_to_pool": null,
            "tx_status": {
                "status": "unknown",
                "block_hash": null,
                "block_number": null,
                "reason": null
            }
        }
    })
}

async fn mount_unknown_transaction_rpc(server: &MockServer) {
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({ "method": "get_transaction" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(unknown_transaction_rpc_response()))
        .mount(server)
        .await;
}

#[tokio::test]
async fn test_cell_deps_nonexistent_tx_returns_404() {
    let store = test_store();
    let server = MockServer::start().await;
    mount_unknown_transaction_rpc(&server).await;
    let hash = format!("0x{}", "ee".repeat(32));

    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/transactions/{hash}/cell-deps")).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a transaction unknown to both the CKB store and the node must 404, not answer a silent `200 []`, got {json}"
    );
    assert!(
        json["message"]
            .as_str()
            .unwrap_or_default()
            .contains("Transaction not found"),
        "got {json}"
    );
}

#[tokio::test]
async fn test_cell_deps_without_ckb_store_is_5xx_not_silent_empty() {
    let store = test_store();
    // The RPC mock reports the tx as unknown so the OLD code path (RPC lookup
    // then `ok(vec![])`) observably produced `200 []` here rather than failing
    // on an unreachable RPC endpoint.
    let server = MockServer::start().await;
    mount_unknown_transaction_rpc(&server).await;

    // A CKB DB path that does not exist: the reader cannot open, so the
    // endpoint has no data source at all.
    let missing_path =
        std::env::temp_dir().join(format!("ckbadger-missing-ckb-db-{}", Uuid::new_v4()));
    let mut config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        missing_path.to_string_lossy().to_string(),
        None,
    );
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;

    let (status, json) = get_json(
        &app,
        &format!("/transactions/0x{}/cell-deps", "ee".repeat(32)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "no CKB RocksDB reader means the endpoint has no data source: loud 5xx, never a silent `200 []`, got {json}"
    );
    assert!(
        json["message"]
            .as_str()
            .unwrap_or_default()
            .contains("CKB RocksDB reader"),
        "error must name the unavailable reader, got {json}"
    );
}

#[tokio::test]
async fn test_cell_deps_committed_tx_returns_deps_from_ckb_store() {
    use ckb_types::prelude::*;

    let store = test_store();

    let code = ckb_types::core::TransactionBuilder::default()
        .output(ckb_types::packed::CellOutput::default())
        .output_data([1u8, 2, 3].pack())
        .build();
    let code_hash = code.hash();
    let group_data = ckb_types::packed::OutPointVec::new_builder()
        .push(
            ckb_types::packed::OutPoint::new_builder()
                .tx_hash(code_hash.clone())
                .index(0u32.pack())
                .build(),
        )
        .build();
    let group = ckb_types::core::TransactionBuilder::default()
        .output(ckb_types::packed::CellOutput::default())
        .output_data(Vec::<u8>::new().pack())
        .output(ckb_types::packed::CellOutput::default())
        .output_data(group_data.as_bytes().pack())
        .build();
    let dep_tx_hash: [u8; 32] = group.hash().unpack();
    let tx = ckb_types::core::TransactionBuilder::default()
        .cell_dep(
            ckb_types::packed::CellDep::new_builder()
                .out_point(
                    ckb_types::packed::OutPoint::new_builder()
                        .tx_hash(ckb_types::packed::Byte32::new(dep_tx_hash))
                        .index(1u32.pack())
                        .build(),
                )
                .dep_type(ckb_types::core::DepType::DepGroup.into())
                .build(),
        )
        .build();
    let tx_hash: [u8; 32] = tx.hash().unpack();

    let epoch = ckb_types::core::EpochNumberWithFraction::new(1, 0, 1800);
    let block = ckb_types::core::BlockBuilder::default()
        .number(77u64.pack())
        .epoch(epoch.pack())
        .transaction(code)
        .transaction(group)
        .transaction(tx)
        .build();
    let chain = seed_ckb_chain(&[block]);

    let config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    let app = create_router(config).await;

    let (status, json) = get_json(
        &app,
        &format!("/transactions/0x{}/cell-deps", hex::encode(tx_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    let deps = json.as_array().expect("cell deps array");
    assert_eq!(deps.len(), 1);
    assert_eq!(
        deps[0]["outPointTxHash"],
        format!("0x{}", hex::encode(dep_tx_hash))
    );
    assert_eq!(deps[0]["outPointIndex"], 1);
    assert_eq!(deps[0]["depType"], "dep_group");
    assert_eq!(
        deps[0]["resolvedCells"][0]["txHash"],
        format!("0x{}", hex::encode(code_hash.as_slice()))
    );
    assert_eq!(deps[0]["resolvedCells"][0]["index"], 0);
    assert_eq!(
        deps[0]["resolvedCells"][0]["dataHash"],
        format!(
            "0x{}",
            hex::encode(ckb_types::packed::CellOutput::calc_data_hash(&[1u8, 2, 3]).as_slice())
        )
    );
    assert_eq!(deps[0]["scriptHashes"], serde_json::json!([]));
}

// ── `.cell` records decoded from the creating transaction's witness ──────
// Chain data copied from `crates/indexer/src/parser/dotcell_fixtures.rs`
// `T2_REGISTER_JOAOM`: testnet tx 0x89191ea4…386b at block 22471181, which
// registers `joaom.cell` (output 1, no records) and re-creates its ring
// predecessor `maria.cell` (output 0, six records in witness 0). Node-verified
// 2026-09-24. The fixture module is `#[cfg(test)]` in the indexer crate.

const T2_ACCOUNT_LOCK: &str = "ede6a3d80717c3d7927eea678d095abbe68dbb08ca6fdbbbdd9de906455a4afd";
const T2_ACCOUNT_TYPE: &str = "e0706b176678181d982290d93dfcd82098e60cceaa4a87f10f32dcbcc91df1d9";
const T2_NAMESPACE_ARGS: &str = "2510c78057479c9b023fe6e98ce43979e92a1353";
/// `T2_OUT0_DATA` (`maria.cell`).
const T2_OUT0_DATA: &str = "033b339494bd0e29b77c0dca959bc4d6d87e4ac232bd7df9c1335163fe85f5eb18241e3586a41eb75dd6d68bf555acea74d6649ed529da856c0058e6c6f873af57732daae458be3c56c2c847b14158e6c6f873af57732daae458be3c56c2c847b1416d61726961";
/// `T2_OUT1_DATA` (`joaom.cell`).
const T2_OUT1_DATA: &str = "0372ad09e23868d88a8e85519ebeee56f60eda6c5a564e8a369a4c9d8ea29087e22cf2cdac7ab0e7b97f4b50475fb5ce1b32dfe711fbe68f6c0069e8165efb4cb3b2cd62300e7d16f41a1c65ceab69e8165efb4cb3b2cd62300e7d16f41a1c65ceab6a6f616f6d";
/// `T2_WITNESS_0`: maria's six records in `output_type`.
const T2_WITNESS_0: &str = "c901000010000000100000001c000000080000007265676973746572a901000006000b616464726573732e333039006400636b7431717266727763646e76737373776477706e337339763866703837656d617433303663746a77736d336e6d6c6b6a673871797a61326371677171397837357a75346c37676c64363036723665796430306d346c7a79337a6b786b71346e79777a752c01000009616464726573732e30003e00746231703237767464306a776d3235746478336d36746763757168346c6578756c3076736c7572683079637a633766393272667030736b737264737936742c0100000a616464726573732e3630002a003078656646324634436132444536656444363364416665343833383536463134453639346437333144442c0100000d70726f66696c652e656d61696c0011006d61726961406578616d706c652e636f6d2c0100000d70726f66696c652e70686f6e650010002b3335312039313220333435203637382c0100000a647765622e636b626673004800636b6266733a2f2f346266306362646261633066386538656231616664646534333963336263306234333731623366336165636538633730343866656630366566366563376231302c010000";
/// `T2_WITNESS_1`: a secp witness whose `output_type` is joaom's empty records payload.
const T2_WITNESS_1: &str = "7f00000010000000550000007900000041000000e329de7a51feb20409c370832f99a08b76236b2c6cdbb7cc5bbc2858d1bc69b753a8b932eaa752fa46c794eaa36adee5cd063a25760cbd0fa151034f6b0e66010020000000b749b13ab9026ab71f3cb0cc971d0dbf1030bae1f8b3a006a45055d5eec73f0a020000000000";

/// The T2 transaction rebuilt from its chain bytes. `cell_deps` are not part of
/// the fixture, so the hash differs from the chain's; nothing here reads it
/// beyond looking the transaction up by it.
fn t2_register_transaction() -> ckb_types::core::TransactionView {
    use ckb_types::bytes::Bytes;
    use ckb_types::core::{Capacity, ScriptHashType, TransactionBuilder};
    use ckb_types::packed;
    use ckb_types::prelude::*;

    let script = |code_hash: &str, args: &str| {
        let code_hash: [u8; 32] = hex::decode(code_hash).unwrap().try_into().unwrap();
        packed::Script::new_builder()
            .code_hash(packed::Byte32::new(code_hash))
            .hash_type(ScriptHashType::Type.into())
            .args(Bytes::from(hex::decode(args).unwrap()).pack())
            .build()
    };
    let output = |capacity: u64, lock: packed::Script, type_: Option<packed::Script>| {
        packed::CellOutput::new_builder()
            .capacity(Capacity::shannons(capacity).pack())
            .lock(lock)
            .type_(type_.pack())
            .build()
    };
    let input = |tx_hash: &str, index: u32| {
        let tx_hash: [u8; 32] = hex::decode(tx_hash).unwrap().try_into().unwrap();
        packed::CellInput::new(
            packed::OutPoint::new_builder()
                .tx_hash(packed::Byte32::new(tx_hash))
                .index(index.pack())
                .build(),
            0,
        )
    };
    let bytes = |hex_str: &str| Bytes::from(hex::decode(hex_str).unwrap()).pack();
    let name_lock = || script(T2_ACCOUNT_LOCK, "");
    let name_type = || Some(script(T2_ACCOUNT_TYPE, T2_NAMESPACE_ARGS));

    TransactionBuilder::default()
        .input(input(
            "974fc983a62a6f7b977c6e2170695cc4aafc5a7544c1aa2513574f1563fa0fad",
            0,
        ))
        .input(input(
            "b1745c34666bed64ec8654b16ca3d34af815576ad8cad7330957b3a54c9b34ae",
            0,
        ))
        .input(input(
            "b1745c34666bed64ec8654b16ca3d34af815576ad8cad7330957b3a54c9b34ae",
            1,
        ))
        .output(output(0x59682f000, name_lock(), name_type()))
        .output_data(bytes(T2_OUT0_DATA))
        .output(output(0x59682f000, name_lock(), name_type()))
        .output_data(bytes(T2_OUT1_DATA))
        .output(output(
            0x5c89ddb680,
            script(
                "d23761b364210735c19c60561d213fb3beae2fd6172743719eff6920e020baac",
                "000140911fa94eaef8c1d0eca81b23e1972ecb0548dc",
            ),
            None,
        ))
        .output_data(bytes(""))
        .output(output(
            0x19f6a3c11688,
            script(
                "9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8",
                "23870b08ec5f6260c50a63646170d61e26d155c7",
            ),
            None,
        ))
        .output_data(bytes(""))
        .witness(bytes(T2_WITNESS_0))
        .witness(bytes(T2_WITNESS_1))
        .build()
}

async fn dotcell_transaction_app(index_identities: bool) -> (axum::Router, String) {
    use ckb_types::prelude::*;
    use ckbadger_indexer::parser::dotcell::DotCellParser;

    let block_number: i64 = 22_471_181;
    let tx = t2_register_transaction();
    let tx_hash: [u8; 32] = tx.hash().unpack();
    let block = ckb_types::core::BlockBuilder::default()
        .number((block_number as u64).pack())
        .epoch(ckb_types::core::EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(tx)
        .build();
    let block_hash: [u8; 32] = block.hash().unpack();
    let chain = seed_ckb_chain(&[block]);

    let store = test_store();
    seed_genesis_baseline(&store);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        block_number,
        &CachedBlockHeader {
            hash: block_hash.to_vec(),
            timestamp: 1_700_000_000_000,
            epoch_number: 1,
            epoch_index: 0,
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
    batch.put_tx_hash_map(&tx_hash, block_number, 0);
    batch.put_tx_index(
        block_number,
        0,
        &TxIndexEntry {
            tx_hash,
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 3,
            outputs_count: 4,
            fee: 1000,
            tx_size: 1500,
            cycles: Some(1000),
            semantic_tags: 0,
        },
    );
    // The committed transaction's three inputs resolve through the domain
    // consumed markers and immutable cell payloads, as they do after indexing.
    let input_cell = LiveCellInfo {
        capacity: 10_000_000_000,
        lock_code_hash: [0x22; 32],
        lock_hash_type: 1,
        lock_args: vec![],
        type_code_hash: None,
        type_hash_type: None,
        type_args: None,
        data_size: 0,
        udt_amount: None,
        data_hash: None,
    };
    for (hash_hex, output_index) in [
        (
            "974fc983a62a6f7b977c6e2170695cc4aafc5a7544c1aa2513574f1563fa0fad",
            0,
        ),
        (
            "b1745c34666bed64ec8654b16ca3d34af815576ad8cad7330957b3a54c9b34ae",
            0,
        ),
        (
            "b1745c34666bed64ec8654b16ca3d34af815576ad8cad7330957b3a54c9b34ae",
            1,
        ),
    ] {
        batch.put_consumed_cell(
            &hex::decode(hash_hex).unwrap(),
            output_index,
            &input_cell,
            block_number - 1,
            block_number,
            // Consumed by this transaction, seeded at tx index 0 above.
            0,
        );
    }
    for output in 0..4 {
        batch.put_live_cell_marker_by_outpoint(&tx_hash, output, block_number);
    }
    if index_identities {
        // Both live insert_dotcell_name and bulk ObjectOwner::insert_dotcell
        // persist ordinary names in CF_IDENTITY_DATA. Only the empty-label
        // ring root is infrastructure without an identity. Derive these rows
        // from the same cell/witness bytes instead of inventing display labels.
        let namespace_args = hex::decode(T2_NAMESPACE_ARGS).unwrap().try_into().unwrap();
        for (data, witness) in [(T2_OUT0_DATA, T2_WITNESS_0), (T2_OUT1_DATA, T2_WITNESS_1)] {
            let name = DotCellParser::parse_name_data(&hex::decode(data).unwrap()).unwrap();
            let records =
                DotCellParser::parse_witness_records(witness, &name.records_hash).unwrap();
            assert!(!name.is_root());
            batch.put_identity(
                &name.id,
                &IdentityEntry {
                    unread: None,
                    standard: IdentityStandard::DotCell,
                    owner_lock_hash: None,
                    name: Some(format!("{}.cell", name.label)),
                    is_live: true,
                    created_at_block: block_number,
                    created_at_tx: tx_hash.to_vec(),
                    extra: IdentityExtra::DotCell {
                        label: name.label.clone(),
                        namespace_args,
                        layout_version: name.layout_version,
                        expired_at: name.expired_at,
                        owner_hash20: name.owner_hash20,
                        manager_hash20: name.manager_hash20,
                        next_id: name.next_id,
                        records_hash: name.records_hash,
                        records,
                        parent_id: name.parent_id(),
                    },
                },
            );
        }
    }
    batch.commit().unwrap();
    store
        .update_sync_status(|s| {
            s.tip_block_number = block_number + 10;
        })
        .unwrap();

    let mut config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    config.ckb_network = "testnet".to_string();
    let app = create_router(config).await;
    (
        app,
        format!("/transactions/0x{}/detail", hex::encode(tx_hash)),
    )
}

/// The tx page decodes each `.cell` name's records where they live — the
/// witness at the name cell's own output index — through the same parser the
/// indexer runs, and resolves the `address.309` record to a testnet address.
#[tokio::test]
async fn test_transaction_detail_decodes_dotcell_records_from_witness() {
    let (app, url) = dotcell_transaction_app(true).await;
    let (status, json) = get_json(&app, &url).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    let names = json["dotcellNames"]
        .as_array()
        .unwrap_or_else(|| panic!("dotcellNames missing: {json}"));
    assert_eq!(names.len(), 2, "both name outputs: {json}");

    let maria = &names[0];
    assert_eq!(maria["outputIndex"], 0);
    assert_eq!(maria["name"], "maria.cell");
    assert_eq!(
        maria["identityId"],
        "0x2224948f63975a7a0741139cd5d2a45b9fb02c03"
    );
    let records = maria["records"].as_array().expect("records");
    assert_eq!(records.len(), 6);
    assert_eq!(records[0]["key"], "address.309");
    assert!(
        records[0]["decodedAddress"]["address"]
            .as_str()
            .is_some_and(|address| address.starts_with("ckt1")),
        "got {}",
        records[0]
    );

    let joaom = &names[1];
    assert_eq!(joaom["outputIndex"], 1);
    assert_eq!(joaom["name"], "joaom.cell");
    assert_eq!(
        joaom["identityId"],
        "0x241e3586a41eb75dd6d68bf555acea74d6649ed5"
    );
    assert_eq!(joaom["records"].as_array().map(Vec::len), Some(0));

    for (output_index, name) in [maria, joaom].into_iter().enumerate() {
        let display = &json["outputs"][output_index]["display"];
        assert_eq!(display["kind"], "identity");
        assert_eq!(display["standard"], "dotcell");
        assert_eq!(display["id"], name["identityId"]);
        assert_eq!(display["name"], name["name"]);
    }
}

#[tokio::test]
async fn committed_dotcell_detail_rejects_missing_indexed_identity_metadata() {
    let (app, url) = dotcell_transaction_app(false).await;
    let (status, json) = get_json(&app, &url).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().expect("error message");
    assert!(
        message.contains("missing indexed identity metadata")
            && message.contains("0x2224948f63975a7a0741139cd5d2a45b9fb02c03")
            && message.contains("output_index=0")
            && message.contains(
                url.trim_start_matches("/transactions/")
                    .trim_end_matches("/detail")
            ),
        "{message}"
    );
}

/// The pending (pool) builder decodes `.cell` records through the same call:
/// a name registration waiting in the pool already shows its records.
#[tokio::test]
async fn test_pending_transaction_detail_decodes_dotcell_records_from_witness() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let hash = pending_tx_hash_hex();

    // The standard pending fixture, its one output replaced by T2's
    // `maria.cell` with the witness carrying maria's records.
    let mut response = pending_transaction_rpc_response(&hash, "pending");
    let tx = &mut response["result"]["transaction"];
    tx["outputs"] = serde_json::json!([{
        "capacity": "0x59682f000",
        "lock": {
            "code_hash": format!("0x{T2_ACCOUNT_LOCK}"),
            "hash_type": "type",
            "args": "0x"
        },
        "type": {
            "code_hash": format!("0x{T2_ACCOUNT_TYPE}"),
            "hash_type": "type",
            "args": format!("0x{T2_NAMESPACE_ARGS}")
        }
    }]);
    tx["outputs_data"] = serde_json::json!([format!("0x{T2_OUT0_DATA}")]);
    tx["witnesses"] = serde_json::json!([format!("0x{T2_WITNESS_0}")]);
    mount_transaction_rpc(&server, response).await;
    mount_transaction_rpc(
        &server,
        funding_transaction_rpc_response("0x174876e974", &format!("0x{}", "33".repeat(20))),
    )
    .await;

    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    config.ckb_network = "testnet".to_string();
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["status"], "pending");
    let names = json["dotcellNames"]
        .as_array()
        .unwrap_or_else(|| panic!("dotcellNames missing: {json}"));
    assert_eq!(names.len(), 1);
    assert_eq!(names[0]["outputIndex"], 0);
    assert_eq!(names[0]["name"], "maria.cell");
    let records = names[0]["records"].as_array().expect("records");
    assert_eq!(records.len(), 6);
    assert!(
        records[0]["decodedAddress"]["address"]
            .as_str()
            .is_some_and(|address| address.starts_with("ckt1")),
        "got {}",
        records[0]
    );
}

/// A transaction the store has indexed whose cycles are not computed yet: the
/// row the cycles long-poll waits on.
fn seed_tx_awaiting_cycles(store: &Arc<CkbadgerStore>, tx_hash: &[u8; 32], cycles: Option<i64>) {
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        321,
        &CachedBlockHeader {
            hash: vec![0x44; 32],
            timestamp: 1_700_000_123_456,
            epoch_number: 1,
            epoch_index: 0,
            epoch_length: 1000,
            dao: vec![0; 32],
            transactions_count: 2,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_123_456,
        },
    );
    batch.put_tx_hash_map(tx_hash, 321, 1);
    batch.put_tx_index(
        321,
        1,
        &TxIndexEntry {
            tx_hash: *tx_hash,
            is_cellbase: false,
            timestamp: 1_700_000_123_456,
            inputs_count: 1,
            outputs_count: 1,
            fee: 1234,
            tx_size: 222,
            cycles,
            semantic_tags: 0,
        },
    );
    batch.commit().unwrap();
}

/// The cycles long-poll waits on purpose for the indexer's cycles worker to
/// write the result; that wait is not a slow request.
#[tokio::test]
async fn test_cycles_long_poll_wait_is_not_a_slow_request() {
    // The threshold, and how long the worker takes to answer after the handler
    // has enqueued: the request lasts at least that long in wall time. What
    // the handler does besides sleeping is the host's to decide; it only has
    // to stay under the threshold.
    const SLOW_MS: u64 = 1_500;
    let store = test_store();
    let tx_hash = [0x5A; 32];
    let hash_hex = format!("0x{}", hex::encode(tx_hash));
    seed_tx_awaiting_cycles(&store, &tx_hash, None);
    let cycles_dir = tempfile::tempdir().unwrap();
    let mut config = test_config(store.clone());
    config.cycles_request_dir = Some(cycles_dir.path().to_path_buf());
    config.slow_request_threshold_ms = SLOW_MS;
    let app = create_router(config).await;
    let logs = LogCapture::start();

    let uri = format!("/api/v1/transactions/{hash_hex}/calculate-cycles");
    let request = {
        let app = app.clone();
        let uri = uri.clone();
        tokio::spawn(async move {
            let response = app
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(uri)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status();
            let body = response.into_body().collect().await.unwrap().to_bytes();
            let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
            (status, json)
        })
    };

    // The handler has asked the cycles worker; the worker answers a whole
    // threshold later.
    let request_file = cycles_dir.path().join(format!("tx_{hash_hex}"));
    let started = std::time::Instant::now();
    while !request_file.exists() {
        assert!(
            // A hang guard, not a latency bound: generous for a loaded host.
            started.elapsed() < std::time::Duration::from_secs(30),
            "the handler never enqueued the cycles request"
        );
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(SLOW_MS)).await;
    store
        .persist_tx_cycles(
            321,
            1,
            &tx_hash,
            TxCyclesWrite::Groups(&ckbadger_common::cycles_task::TransactionCycles {
                block_hash: [0x44; 32],
                cycles: 777,
                groups: vec![ckbadger_common::cycles_task::ScriptGroupCycles {
                    script_hash: [0x21; 32],
                    group_type: ckbadger_common::cycles_task::ScriptGroupKind::Lock,
                    cycles: 777,
                }],
            }),
        )
        .unwrap();

    let (status, json) = request.await.unwrap();
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["status"], "done", "{json}");
    assert_eq!(json["cycles"], 777);

    let path = format!("path=\"{uri}\"");
    assert!(
        logs.lines_with(&[&path, "slow request"]).is_empty(),
        "the long-poll wait was logged as a slow request: {:#?}",
        logs.lines_with(&[&path])
    );
    let completed = logs.lines_with(&[&path, "completed"]);
    assert_eq!(completed.len(), 1, "{completed:#?}");
    let latency_ms = LogCapture::field(&completed[0], "latency_ms");
    let waited_ms = LogCapture::field(&completed[0], "waited_ms");
    // In wall time the request reached the threshold (it enqueued before the
    // test's sleep and answered `done` only after the worker wrote) ...
    assert!(
        latency_ms >= SLOW_MS,
        "the request outlasted the threshold: {}",
        completed[0]
    );
    // ... and part of it was the deliberate wait.
    assert!(
        waited_ms > 0 && waited_ms <= latency_ms,
        "the log reports the wait within the latency: {}",
        completed[0]
    );
}

#[tokio::test]
async fn redesign_pool_pages_newest_first_with_exact_values_and_interpretation() {
    use ckbadger_api::pool::PoolStatus;
    let state = test_app_state(test_config(test_store()));
    state.pool_mirror.publish(healthy_pool_snapshot(vec![
        make_test_pool_record(&[0x11; 32], &[0x21; 32], 700, 1000, PoolStatus::Pending),
        make_test_pool_record(&[0x12; 32], &[0x21; 32], -800, 2000, PoolStatus::Proposed),
    ]));
    let app = router_from_state(state);
    let (status, first) = get_json(&app, "/transactions/pool?limit=1").await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["data"][0]["hash"], format!("0x{}", "12".repeat(32)));
    assert_eq!(first["data"][0]["value"], "0");
    assert_eq!(first["data"][0]["interpretation"]["status"], "complete");
    assert_eq!(first["totals"]["pending"], 1);
    assert_eq!(first["totals"]["proposed"], 1);
    // re-pinned on purpose (the plan's Phase E): `totals.waiting` (pending and proposed, lane
    // exactness A4) is gone, read by no page; the totals are the three counts apart
    assert_eq!(
        first["totals"],
        serde_json::json!({"pending": 1, "proposed": 1, "awaitingIndex": 0}),
        "{first}"
    );
    assert_eq!(first["data"][0]["feeRate"], "2000");
    assert_eq!(
        first["summary"],
        serde_json::json!({"size":"1000","cycles":"400000","minFeeRate":"2000","maxFeeRate":"2000","newestSeenAt":"2000"})
    );
    let cursor = first["nextCursor"].as_str().unwrap();
    let (status, second) =
        get_json(&app, &format!("/transactions/pool?limit=1&cursor={cursor}")).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(second["data"][0]["value"], "700");
    assert_eq!(second["summary"], first["summary"]);
    assert!(second["nextCursor"].is_null());
    assert!(
        second["data"][0]["activity"].get("blockNumber").is_none(),
        "pool activity must not invent a committing block"
    );
}

#[tokio::test]
async fn redesign_pool_unhealthy_is_not_reported_as_empty() {
    let state = test_app_state(test_config(test_store()));
    let app = router_from_state(state);
    let (status, _) = get_json(&app, "/transactions/pool").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

/// Review finding 9: the pool list checks every mirrored record against the
/// store (one `get_tx_location` each, up to `pool_max_tracked_txs` = 50,000
/// per request) and builds the page's activity projections from it. Like the
/// sibling store-reading handlers it does that on the blocking pool, so the
/// runtime thread serving the request keeps running other tasks meanwhile.
///
/// Deterministic, no clock: the test holds the runtime's only blocking
/// thread. A handler that reads on the blocking pool cannot finish until the
/// test lets go; one that reads on the runtime thread finishes anyway.
#[test]
fn pool_list_reads_the_store_on_the_blocking_pool() {
    use ckbadger_api::pool::PoolStatus;
    use std::future::Future;
    use std::task::Poll;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let state = test_app_state(test_config(test_store()));
        state.pool_mirror.publish(healthy_pool_snapshot(vec![
            make_test_pool_record(&[0x11; 32], &[0x21; 32], 700, 1000, PoolStatus::Pending),
            make_test_pool_record(&[0x12; 32], &[0x21; 32], -800, 2000, PoolStatus::Proposed),
        ]));
        let app = router_from_state(state);

        let (held_tx, held_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let holder = tokio::task::spawn_blocking(move || {
            held_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        held_rx.await.unwrap();

        let mut request = Box::pin(get_json(&app, "/transactions/pool"));
        // Drive the request as far as it gets without the blocking pool,
        // letting every other task on this thread run in between.
        for poll in 0..100 {
            let ready =
                std::future::poll_fn(|cx| Poll::Ready(request.as_mut().poll(cx).is_ready())).await;
            assert!(
                !ready,
                "poll {poll}: the pool list answered while the blocking pool was held, so it \
                 read the store on the runtime thread"
            );
            tokio::task::yield_now().await;
        }
        // Meanwhile another task on this runtime thread runs to completion.
        assert_eq!(tokio::spawn(async { 7 }).await.unwrap(), 7);

        release_tx.send(()).unwrap();
        holder.await.unwrap();
        let (status, body) = request.await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["total"], 2, "{body}");
        assert_eq!(body["data"][0]["hash"], format!("0x{}", "12".repeat(32)));
    });
}

#[tokio::test]
async fn redesign_committed_detail_requires_node_transaction_bytes() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let hash = [0x37; 32];
    let mut batch = StoreBatch::new(&store);
    batch.put_tx_hash_map(&hash, 10, 1);
    batch.put_tx_index(
        10,
        1,
        &TxIndexEntry {
            tx_hash: hash,
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: 1,
            fee: 100,
            tx_size: 100,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.put_block_header(
        10,
        &CachedBlockHeader {
            hash: vec![0x41; 32],
            timestamp: 1_700_000_000_000,
            epoch_number: 0,
            epoch_index: 0,
            epoch_length: 1,
            dao: vec![0; 32],
            transactions_count: 2,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_000_000,
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, body) = get_json(
        &app,
        &format!("/transactions/0x{}/detail", hex::encode(hash)),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(body["message"].as_str().unwrap().contains("CKB RocksDB"));
}

#[tokio::test]
async fn redesign_transaction_list_value_is_positive_participant_sum() {
    let store = test_store();
    let tx = [0x61; 32];
    seed_committed_activity(&store, &[0x11; 32], &tx, 100, 1, -850, 0);
    let mut actions = store.get_tx_actions(100, 1, &tx).unwrap().unwrap();
    actions
        .participants
        .push(make_test_participant(0x12, 700, 0));
    actions
        .participants
        .push(make_test_participant(0x13, 50, 0));
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_tx_actions(&actions);
    batch.put_cell(
        &tx,
        0,
        &LiveCellInfo {
            capacity: 9900000000,
            lock_code_hash: [0x21; 32],
            lock_hash_type: 1,
            lock_args: vec![0; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        },
        100,
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, "/transactions?limit=1").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"][0]["value"], "750");
    assert_eq!(json["data"][0]["outputCapacity"], "9900000000");
    assert_eq!(json["data"][0]["txSize"], 226);
    assert_eq!(
        json["data"][0]["activity"]["participants"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[tokio::test]
async fn redesign_empty_healthy_pool_has_exact_zero_summary_and_no_rates() {
    let state = test_app_state(test_config(test_store()));
    state.pool_mirror.publish(healthy_pool_snapshot(vec![]));
    let (status, body) = get_json(&router_from_state(state), "/transactions/pool").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["total"], 0);
    assert_eq!(
        body["summary"],
        serde_json::json!({"size":"0","cycles":"0","minFeeRate":null,"maxFeeRate":null,"newestSeenAt":null})
    );
}

#[tokio::test]
async fn transaction_class_filter_pages_across_sparse_action_chunks() {
    use ckbadger_store::types::{TAG_TOKEN, TAG_TYPE_CALL};
    let store = test_store();
    let mut first = [0x45; 32];
    first[..4].copy_from_slice(&1i32.to_be_bytes());
    // Blocks 11 and 10: their cellbases pay no reward yet (each target would be
    // genesis or earlier), so their `pays` is null and the store holds exactly
    // these two cellbases with no reward-target header to read (R-6a).
    seed_committed_activity(&store, &[0x21; 32], &first, 11, 1, 1000, TAG_TOKEN);
    let (_, _, template) = store.get_tx_by_hash(&first).unwrap().unwrap();
    let mut batch = StoreBatch::new(store.as_ref());
    let mut header = store.get_block_header(11).unwrap().unwrap();
    header.transactions_count = 261;
    batch.put_block_header(11, &header);
    let cell = LiveCellInfo {
        capacity: 10_000_000_000,
        lock_code_hash: [0x11; 32],
        lock_hash_type: 1,
        lock_args: vec![0; 20],
        type_code_hash: None,
        type_hash_type: None,
        type_args: None,
        data_size: 0,
        udt_amount: None,
        data_hash: None,
    };
    for index in 1i32..=260 {
        let mut hash = [0x45; 32];
        hash[..4].copy_from_slice(&index.to_be_bytes());
        let tags = if [1, 130, 260].contains(&index) {
            TAG_TOKEN
        } else {
            TAG_TYPE_CALL
        };
        batch.put_tx_hash_map(&hash, 11, index);
        batch.put_tx_index(
            11,
            index,
            &TxIndexEntry {
                tx_hash: hash,
                ..template.clone()
            },
        );
        batch.put_tx_actions(&make_test_tx_actions(
            &[0x21; 32],
            &hash,
            &[0xba; 32],
            11,
            index,
            1000,
            tags,
        ));
        batch.put_cell(&hash, 0, &cell, 11);
    }
    let cellbase_hash = [0xcb; 32];
    // Production deliberately omits cellbase from CF_TX_ACTIONS.
    batch.put_tx_hash_map(&cellbase_hash, 11, 0);
    batch.put_tx_index(
        11,
        0,
        &TxIndexEntry {
            tx_hash: cellbase_hash,
            is_cellbase: true,
            cycles: None,
            ..template
        },
    );
    batch.put_cell(&cellbase_hash, 0, &cell, 11);
    let older_hash = [0xca; 32];
    let older_header = CachedBlockHeader {
        hash: vec![0xb9; 32],
        ..store.get_block_header(11).unwrap().unwrap()
    };
    batch.put_block_header(10, &older_header);
    batch.put_tx_hash_map(&older_hash, 10, 0);
    batch.put_tx_index(
        10,
        0,
        &TxIndexEntry {
            tx_hash: older_hash,
            is_cellbase: true,
            timestamp: 1_700_000_000_099,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 200,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.put_cell(&older_hash, 0, &cell, 10);
    batch.commit().unwrap();
    assert!(store
        .get_tx_actions(11, 0, &cellbase_hash)
        .unwrap()
        .is_none());
    let app = create_router(test_config(store)).await;
    let mut cursor = None;
    for expected in [260, 130, 1] {
        let url = format!(
            "/transactions?activity_type=token&limit=1{}",
            cursor
                .as_ref()
                .map(|c| format!("&cursor={c}"))
                .unwrap_or_default()
        );
        let (status, body) = get_json(&app, &url).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"][0]["index"], expected, "{body}");
        assert!(
            body.get("total").is_none(),
            "filtered total must not pretend to be all transactions"
        );
        cursor = body["nextCursor"].as_str().map(str::to_owned);
    }
    assert!(cursor.is_none());
    let (_, scripts) = get_json(&app, "/transactions?activity_type=script&limit=1").await;
    assert_eq!(
        scripts["data"][0]["index"], 259,
        "classification must use actions, not zero semantic_tags in TX_INDEX"
    );
    let (_, ckb) = get_json(&app, "/transactions?activity_type=ckb").await;
    assert!(ckb["data"].as_array().unwrap().is_empty());
    let (status, body) = get_json(&app, "/transactions?activity_type=cellbase&limit=1").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
    assert_eq!(body["data"][0]["cycles"], 0);
    assert_eq!(body["data"][0]["cyclesStatus"], "complete");
    assert_eq!(body["data"][0]["blockNumber"], 11);
    assert!(body["data"][0]["pays"].is_null(), "{body}");
    assert_eq!(body["nextCursor"], "11:0");
    let (status, older) = get_json(
        &app,
        "/transactions?activity_type=cellbase&limit=1&cursor=11:0",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{older}");
    assert_eq!(older["data"][0]["blockNumber"], 10);
    assert!(older["nextCursor"].is_null());
    // `user` (the lists lane P3: the Transactions page opens on them): every committed
    // transaction but the cellbase, newest first, paged by position, with no total
    let (status, user) = get_json(&app, "/transactions?activity_type=user&limit=2").await;
    assert_eq!(status, StatusCode::OK, "{user}");
    assert_eq!(user["data"][0]["index"], 260, "{user}");
    assert_eq!(user["data"][1]["index"], 259, "{user}");
    assert_eq!(user["data"][0]["blockNumber"], 11);
    assert_eq!(user["data"][0]["isCellbase"], false);
    assert!(user["data"][0]["activity"].is_object(), "{user}");
    assert!(user.get("total").is_none());
    assert_eq!(user["nextCursor"], "11:259");
    // its last page: index 1, and neither block's cellbase after it
    let (status, last) =
        get_json(&app, "/transactions?activity_type=user&limit=2&cursor=11:2").await;
    assert_eq!(status, StatusCode::OK, "{last}");
    assert_eq!(last["data"].as_array().unwrap().len(), 1, "{last}");
    assert_eq!(last["data"][0]["index"], 1);
    assert!(last["nextCursor"].is_null(), "{last}");
    let (_, all_users) = get_json(&app, "/transactions?activity_type=user&limit=100").await;
    let users = all_users["data"].as_array().unwrap();
    assert_eq!(users.len(), 100);
    assert!(users.iter().all(|row| row["isCellbase"] == false));
    assert_eq!(
        get_json(&app, "/transactions?activity_type=nft").await.0,
        StatusCode::BAD_REQUEST
    );
}

/// F-6 follow-up: the Transactions page's Protocol kind. `activity_type=protocol`
/// lists exactly the transactions of the Protocol bucket — the bucket the
/// Activities filter reads — and none the precedence puts elsewhere: a `.bit`
/// renewal stays under identity, a DAO deposit beside a Fiber close under dao.
/// An unknown value is still refused.
#[tokio::test]
async fn transaction_protocol_kind_lists_exactly_the_protocol_bucket() {
    use ckbadger_store::types::{ProtocolAction, TAG_DAO, TAG_PROTOCOL, TAG_TOKEN};
    let store = test_store();
    let mut batch = StoreBatch::new(store.as_ref());
    put_test_block_header(&mut batch, 11, &[0xba; 32], 1_700_000_000_011);
    let cell = LiveCellInfo {
        capacity: 10_000_000_000,
        lock_code_hash: [0x11; 32],
        lock_hash_type: 1,
        lock_args: vec![0; 20],
        type_code_hash: None,
        type_hash_type: None,
        type_args: None,
        data_size: 0,
        udt_amount: None,
        data_hash: None,
    };
    // (tx index, participant tags, protocol actions as (protocol, action))
    type Fixture<'a> = (i32, u16, &'a [(&'a str, &'a str)]);
    let fixtures: [Fixture; 5] = [
        (1, TAG_PROTOCOL, &[("fiber", "channel_open")]),
        (2, TAG_TOKEN, &[]),
        (3, TAG_PROTOCOL, &[("dotbit", "renew_account")]),
        (
            4,
            TAG_PROTOCOL | TAG_DAO,
            &[("dao", "deposit"), ("fiber", "channel_close")],
        ),
        (5, 0, &[]),
    ];
    for (index, tags, protocols) in fixtures {
        let mut hash = [0x50; 32];
        hash[31] = index as u8;
        let mut actions =
            make_test_tx_actions(&[0x21; 32], &hash, &[0xba; 32], 11, index, 1000, tags);
        actions.protocol_actions = protocols
            .iter()
            .map(|(protocol, action)| {
                // A Fiber action names its cell's out point, as the indexer
                // writes it (re-sync round B: the API resolves the action's
                // channel from it, and refuses an action without one).
                let metadata = if *protocol == "fiber" {
                    serde_json::json!({
                        "channelOutpoint": format!(
                            "0x{}",
                            hex::encode(ckbadger_store::keys::encode_fiber_outpoint(&hash, 0))
                        )
                    })
                } else {
                    serde_json::json!({})
                };
                ProtocolAction::new(*protocol, *action, metadata)
            })
            .collect();
        index_tx_of_actions(&mut batch, &actions);
        batch.put_tx_actions(&actions);
        put_fiber_channels_of_actions(&mut batch, &actions);
        batch.put_cell(&hash, 0, &cell, 11);
    }
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;

    let listed = |body: &serde_json::Value| -> Vec<i64> {
        body["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["index"].as_i64().unwrap())
            .collect()
    };
    for (kind, expected) in [
        ("protocol", vec![1]),
        ("identity", vec![3]),
        ("dao", vec![4]),
        ("token", vec![2]),
        ("ckb", vec![5]),
    ] {
        let (status, body) = get_json(
            &app,
            &format!("/transactions?activity_type={kind}&limit=20"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{kind}: {body}");
        assert_eq!(listed(&body), expected, "{kind}");
    }
    let (status, body) = get_json(&app, "/transactions?activity_type=protocols").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body.to_string().contains(
            "expected user, ckb, script, cellbase, dao, token, object, identity, or protocol"
        ),
        "{body}"
    );
}

#[tokio::test]
async fn pool_class_filter_precedes_paging_and_summary_and_excludes_partial() {
    use ckbadger_api::pool::{Interpretation, PoolStatus};
    use ckbadger_store::types::{TAG_TOKEN, TAG_TYPE_CALL};
    let state = test_app_state(test_config(test_store()));
    let mut partial =
        make_test_pool_record(&[0x14; 32], &[0x21; 32], 1000, 4000, PoolStatus::Pending);
    partial.interpretation = Interpretation::Partial {
        reasons: vec![ckbadger_api::pool::PartialReason::UnresolvedInput {
            tx_hash: [0xee; 32],
            index: 0,
        }],
    };
    partial.actions.as_mut().unwrap().participants[0].tags = TAG_TOKEN;
    state.pool_mirror.publish(healthy_pool_snapshot(vec![
        make_test_pool_record_with(
            &[0x11; 32],
            &[0x21; 32],
            1000,
            1000,
            PoolStatus::Pending,
            TAG_TOKEN,
            Interpretation::Complete,
        ),
        make_test_pool_record_with(
            &[0x12; 32],
            &[0x21; 32],
            1000,
            2000,
            PoolStatus::Proposed,
            TAG_TYPE_CALL,
            Interpretation::Complete,
        ),
        make_test_pool_record_with(
            &[0x13; 32],
            &[0x21; 32],
            1000,
            3000,
            PoolStatus::Pending,
            TAG_TOKEN,
            Interpretation::Complete,
        ),
        partial,
    ]));
    let app = router_from_state(state);
    let (status, body) = get_json(&app, "/transactions/pool?activity_type=token&limit=1").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["total"], 2);
    assert_eq!(body["data"][0]["hash"], format!("0x{}", "13".repeat(32)));
    assert_eq!(body["summary"]["size"], "1000");
    assert_eq!(body["summary"]["cycles"], "400000");
    assert_eq!(body["summary"]["newestSeenAt"], "3000");
    let cursor = body["nextCursor"].as_str().unwrap();
    let (_, second) = get_json(
        &app,
        &format!("/transactions/pool?activity_type=token&limit=1&cursor={cursor}"),
    )
    .await;
    assert_eq!(second["summary"], body["summary"]);
    assert_eq!(second["data"][0]["hash"], format!("0x{}", "11".repeat(32)));
    assert!(second["nextCursor"].is_null());
    let (_, scripts) = get_json(&app, "/transactions/pool?activity_type=script").await;
    assert_eq!(scripts["total"], 1);
    assert_eq!(scripts["summary"]["size"], "500");
    let (_, all) = get_json(&app, "/transactions/pool").await;
    assert_eq!(all["total"], 4);
    // no pool transaction is a cellbase: `user` names all four, the partly read one too
    let (status, users) = get_json(&app, "/transactions/pool?activity_type=user").await;
    assert_eq!(status, StatusCode::OK, "{users}");
    assert_eq!(users["total"], 4);
    assert_eq!(users["summary"], all["summary"]);
    // The pool takes the same kinds as the committed list, Protocol included.
    let (status, protocols) = get_json(&app, "/transactions/pool?activity_type=protocol").await;
    assert_eq!(status, StatusCode::OK, "{protocols}");
    assert_eq!(protocols["total"], 0);
    assert_eq!(
        get_json(&app, "/transactions/pool?activity_type=nft")
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn unavailable_cycles_worker_leaves_get_cycles_queued() {
    let store = test_store();
    let hash = [0x69; 32];
    insert_committed_transaction(&store, &hash);
    let requests = tempfile::tempdir().unwrap();
    let request = requests.path().join(format!("tx_0x{}", hex::encode(hash)));
    std::fs::write(&request, b"").unwrap();
    ckbadger_indexer::cycles_worker::spawn_cycles_worker(
        store.clone(),
        "http://127.0.0.1:1".into(),
        requests.path().to_path_buf(),
    );
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while request.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("worker must finish the unavailable RPC attempt");
    assert_eq!(store.get_tx_group_cycles_record(&hash).unwrap(), None);
    assert_eq!(
        store.get_tx_index(321, 0).unwrap().unwrap().cycles,
        Some(333)
    );
    let mut config = test_config(store.clone());
    config.cycles_request_dir = Some(requests.path().to_path_buf());
    let app = create_router(config).await;
    let (status, body) = get_json(
        &app,
        &format!("/transactions/0x{}/cycles", hex::encode(hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "queued", "{body}");
    assert_eq!(store.get_tx_group_cycles_record(&hash).unwrap(), None);
}

#[tokio::test]
async fn scalar_cycles_do_not_complete_the_group_calculation_contract() {
    let store = test_store();
    let hash = [0x66; 32];
    insert_committed_transaction(&store, &hash);
    store
        .persist_tx_cycles(
            321,
            0,
            &hash,
            TxCyclesWrite::ReplayFailed {
                block_hash: [0x44; 32],
                failure: ckbadger_common::cycles::ReplayFailure::DependencyResolution,
            },
        )
        .unwrap();
    assert_eq!(
        store.get_tx_index(321, 0).unwrap().unwrap().cycles,
        Some(333)
    );
    let requests = tempfile::tempdir().unwrap();
    let mut config = test_config(store.clone());
    config.cycles_request_dir = Some(requests.path().to_path_buf());
    let app = create_router(config).await;
    let (status, body) = get_json(
        &app,
        &format!("/transactions/0x{}/cycles", hex::encode(hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "failed", "{body}");
    assert_eq!(body["cycles"], 333, "{body}");
    assert_eq!(
        body["error"],
        "Script dependency resolution failed during replay"
    );
    assert!(!body.to_string().contains("http"));
    assert_eq!(std::fs::read_dir(requests.path()).unwrap().count(), 0);
    let request = Request::builder()
        .method("POST")
        .uri(format!(
            "/api/v1/transactions/0x{}/calculate-cycles",
            hex::encode(hash)
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: serde_json::Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["status"], "failed", "{body}");
    assert_eq!(body["cycles"], 333);
    assert_eq!(std::fs::read_dir(requests.path()).unwrap().count(), 0);
    store
        .persist_tx_cycles(
            321,
            0,
            &hash,
            TxCyclesWrite::Groups(&ckbadger_common::cycles_task::TransactionCycles {
                block_hash: [0x44; 32],
                cycles: 333,
                groups: vec![ckbadger_common::cycles_task::ScriptGroupCycles {
                    script_hash: [0x21; 32],
                    group_type: ckbadger_common::cycles_task::ScriptGroupKind::Lock,
                    cycles: 333,
                }],
            }),
        )
        .unwrap();
    let (status, body) = get_json(
        &app,
        &format!("/transactions/0x{}/cycles", hex::encode(hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "done");
    assert_eq!(body["cycles"], 333);
}

#[tokio::test]
async fn failed_cycles_sentinel_without_record_is_an_invariant_error() {
    let store = test_store();
    let hash = [0x68; 32];
    insert_committed_transaction(&store, &hash);
    let mut entry = store.get_tx_index(321, 0).unwrap().unwrap();
    entry.cycles = Some(-1);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_tx_index(321, 0, &entry);
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, body) = get_json(
        &app,
        &format!("/transactions/0x{}/cycles", hex::encode(hash)),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    let message = body["message"].as_str().unwrap();
    assert!(message.contains(&hex::encode(hash)), "{message}");
    assert!(message.contains("321"), "{message}");
}

#[tokio::test]
async fn genesis_non_cellbase_cycles_are_zero_without_a_vm_request() {
    let store = test_store();
    let hash = [0x67; 32];
    insert_committed_transaction(&store, &hash);
    let (_, _, entry) = store.get_tx_by_hash(&hash).unwrap().unwrap();
    let header = store.get_block_header(321).unwrap().unwrap();
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(0, &header);
    batch.put_tx_hash_map(&hash, 0, 1);
    batch.put_tx_index(
        0,
        1,
        &TxIndexEntry {
            cycles: None,
            ..entry
        },
    );
    batch.commit().unwrap();
    let requests = tempfile::tempdir().unwrap();
    let mut config = test_config(store.clone());
    config.cycles_request_dir = Some(requests.path().to_path_buf());
    let app = create_router(config).await;
    let (status, body) = get_json(
        &app,
        &format!("/transactions/0x{}/cycles", hex::encode(hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "done");
    assert_eq!(body["cycles"], 0);
    assert_eq!(std::fs::read_dir(requests.path()).unwrap().count(), 0);
    let mut batch = StoreBatch::new(store.as_ref());
    let mut entry = store.get_tx_index(0, 1).unwrap().unwrap();
    entry.cycles = Some(5);
    batch.put_tx_index(0, 1, &entry);
    batch.commit().unwrap();
    let (status, body) = get_json(
        &app,
        &format!("/transactions/0x{}/cycles", hex::encode(hash)),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(body["message"]
        .as_str()
        .unwrap()
        .contains(&hex::encode(hash)));
    assert_eq!(store.get_tx_index(0, 1).unwrap().unwrap().cycles, Some(5));
}

#[tokio::test]
async fn genesis_detail_marks_type_groups_as_unexecuted() {
    use ckb_types::{
        bytes::Bytes,
        core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder},
        packed,
        prelude::*,
    };
    let store = test_store();
    seed_genesis_baseline(&store);
    let lock = packed::Script::new_builder()
        .code_hash(packed::Byte32::new([0x11; 32]))
        .hash_type(1u8.into())
        .args(Bytes::from(vec![0x22; 20]).pack())
        .build();
    let type_script = packed::Script::new_builder()
        .code_hash(packed::Byte32::new([0x33; 32]))
        .hash_type(1u8.into())
        .build();
    let tx = TransactionBuilder::default()
        .output(
            packed::CellOutput::new_builder()
                .capacity(12_300_000_000u64.pack())
                .lock(lock.clone())
                .type_(Some(type_script).pack())
                .build(),
        )
        .output_data(Bytes::new().pack())
        .build();
    assert!(!tx.is_cellbase());
    let hash: [u8; 32] = tx.hash().unpack();
    let block = BlockBuilder::default()
        .number(0u64.pack())
        .epoch(EpochNumberWithFraction::new(0, 0, 1000).pack())
        .transaction(
            TransactionBuilder::default()
                .input(packed::CellInput::new_cellbase_input(0))
                .witness(
                    packed::CellbaseWitness::new_builder()
                        .lock(lock.clone())
                        .build()
                        .as_bytes()
                        .pack(),
                )
                .build(),
        )
        .transaction(tx)
        .build();
    let block_hash: [u8; 32] = block.hash().unpack();
    let chain = seed_ckb_chain(&[block]);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        0,
        &CachedBlockHeader {
            hash: block_hash.to_vec(),
            timestamp: 1_700_000_000_000,
            epoch_number: 0,
            epoch_index: 0,
            epoch_length: 1000,
            dao: vec![0; 32],
            transactions_count: 2,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_000_000,
        },
    );
    batch.put_tx_hash_map(&hash, 0, 1);
    batch.put_tx_index(
        0,
        1,
        &TxIndexEntry {
            tx_hash: hash,
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 0,
            outputs_count: 1,
            fee: 0,
            tx_size: 200,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.put_live_cell_marker_by_outpoint(&hash, 0, 0);
    batch.commit().unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    ))
    .await;
    let (status, body) = get_json(
        &app,
        &format!("/transactions/0x{}/detail", hex::encode(hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["cycles"], 0);
    assert_eq!(body["cyclesStatus"], "complete");
    let groups = body["scriptGroups"].as_array().unwrap();
    assert!(groups.iter().any(|group| group["kind"] == "type"));
    assert!(groups.iter().all(|group| group["ran"] == false
        && group["cycles"].is_null()
        && group["witnessIndex"].is_null()));
}

#[tokio::test]
async fn r3_deep_fork_cycles_pause_above_fork_point_without_dispatch() {
    for endpoint in ["cycles", "calculate-cycles"] {
        let store = test_store();
        let hash = [0x76; 32];
        seed_tx_awaiting_cycles(&store, &hash, None);
        let entry = store.get_tx_index(321, 1).unwrap().unwrap();
        let mut batch = StoreBatch::new(&store);
        batch.put_tx_hash_map(&hash, 101, 1);
        batch.put_tx_index(101, 1, &entry);
        batch.commit().unwrap();
        seed_deep_fork_pause(&store, 100);
        let requests = tempfile::tempdir().unwrap();
        let mut config = test_config(store.clone());
        config.cycles_request_dir = Some(requests.path().to_path_buf());
        let app = create_router(config).await;
        let request = Request::builder()
            .method(if endpoint == "cycles" { "GET" } else { "POST" })
            .uri(format!(
                "/api/v1/transactions/0x{}/{endpoint}",
                hex::encode(hash)
            ))
            .body(Body::empty())
            .unwrap();
        let response =
            tokio::time::timeout(std::time::Duration::from_secs(1), app.oneshot(request))
                .await
                .expect("paused cycles must return without entering long-poll")
                .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(body["status"], "paused", "{body}");
        assert_eq!(
            body["error"],
            "Indexer paused on a deep fork above block 100"
        );
        assert_eq!(std::fs::read_dir(requests.path()).unwrap().count(), 0);
    }
}

#[tokio::test]
async fn r3_deep_fork_cycles_at_fork_point_still_enqueue() {
    let store = test_store();
    let hash = [0x77; 32];
    seed_tx_awaiting_cycles(&store, &hash, None);
    let entry = store.get_tx_index(321, 1).unwrap().unwrap();
    let mut batch = StoreBatch::new(&store);
    batch.put_tx_hash_map(&hash, 100, 1);
    batch.put_tx_index(100, 1, &entry);
    batch.commit().unwrap();
    seed_deep_fork_pause(&store, 100);
    let requests = tempfile::tempdir().unwrap();
    let mut config = test_config(store);
    config.cycles_request_dir = Some(requests.path().to_path_buf());
    let app = create_router(config).await;
    let (status, body) = get_json(
        &app,
        &format!("/transactions/0x{}/cycles", hex::encode(hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "queued", "{body}");
    assert!(requests
        .path()
        .join(format!("tx_0x{}", hex::encode(hash)))
        .exists());
}

#[tokio::test]
async fn r3_cycles_dispatch_rejects_inconsistent_deep_fork_status() {
    let store = test_store();
    let hash = [0x78; 32];
    seed_tx_awaiting_cycles(&store, &hash, None);
    store
        .update_sync_status(|status| status.deep_fork_detected = true)
        .unwrap();
    let requests = tempfile::tempdir().unwrap();
    let mut config = test_config(store);
    config.cycles_request_dir = Some(requests.path().to_path_buf());
    let app = create_router(config).await;
    let (status, body) = get_json(
        &app,
        &format!("/transactions/0x{}/cycles", hex::encode(hash)),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(body["message"]
        .as_str()
        .unwrap()
        .contains("deep_fork_info is missing"));
    assert_eq!(std::fs::read_dir(requests.path()).unwrap().count(), 0);
}

fn detail_fixture_header(hash: [u8; 32], timestamp: i64) -> CachedBlockHeader {
    CachedBlockHeader {
        hash: hash.to_vec(),
        timestamp,
        epoch_number: 1,
        epoch_index: 0,
        epoch_length: 1800,
        dao: vec![0; 32],
        transactions_count: 2,
        uncles_count: 0,
        proposals_count: 0,
        compact_target: 0x1e083126,
        miner_lock_hash: None,
        cycles: None,
        chain_time_ms: timestamp,
    }
}

/// TX-33 / TX-35 (D4): the committed detail lists the header deps a
/// transaction reads (a DAO withdrawal reads its deposit block) with their
/// block numbers, and decodes the cellbase witness into the miner lock and
/// the client message instead of an opaque blob.
#[tokio::test]
async fn committed_detail_lists_header_deps_and_decodes_cellbase_witness() {
    use ckb_types::bytes::Bytes;
    use ckb_types::core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder};
    use ckb_types::packed;
    use ckb_types::prelude::*;

    let store = test_store();
    seed_genesis_baseline(&store);
    let miner_lock = packed::Script::new_builder()
        .code_hash(packed::Byte32::new([0x9b; 32]))
        .hash_type(ckb_types::core::ScriptHashType::Type.into())
        .args(Bytes::from(vec![0x42; 20]).pack())
        .build();
    let message = b"0.210.0 (860c9bb 2026-09-21) ".to_vec();
    let cellbase_witness = packed::CellbaseWitness::new_builder()
        .lock(miner_lock.clone())
        .message(Bytes::from(message.clone()).pack())
        .build();
    let output = |capacity: u64| {
        packed::CellOutput::new_builder()
            .capacity(capacity.pack())
            .lock(miner_lock.clone())
            .build()
    };
    let cellbase = TransactionBuilder::default()
        .input(packed::CellInput::new_cellbase_input(7))
        .output(output(100_000_000_000))
        .output_data(Bytes::new().pack())
        .witness(cellbase_witness.as_bytes().pack())
        .build();
    let deposit_block_hash = [0x55; 32];
    let reader = TransactionBuilder::default()
        .header_dep(packed::Byte32::new(deposit_block_hash))
        .output(output(100_00000000))
        .output_data(Bytes::new().pack())
        .build();
    let block = BlockBuilder::default()
        .number(7u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(cellbase.clone())
        .transaction(reader.clone())
        .build();
    let block_hash: [u8; 32] = block.hash().unpack();
    let chain = seed_ckb_chain(&[block]);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        5,
        &detail_fixture_header(deposit_block_hash, 1_699_999_990_000),
    );
    batch.put_block_header(7, &detail_fixture_header(block_hash, 1_700_000_000_000));
    for (index, tx, is_cellbase) in [(0, &cellbase, true), (1, &reader, false)] {
        let tx_hash: [u8; 32] = tx.hash().unpack();
        batch.put_tx_hash_map(&tx_hash, 7, index);
        batch.put_tx_index(
            7,
            index,
            &TxIndexEntry {
                tx_hash,
                is_cellbase,
                timestamp: 1_700_000_000_000,
                inputs_count: if is_cellbase { 1 } else { 0 },
                outputs_count: 1,
                fee: 0,
                tx_size: 100,
                cycles: None,
                semantic_tags: 0,
            },
        );
        batch.put_live_cell_marker_by_outpoint(&tx_hash, 0, 7);
    }
    batch.commit().unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    ))
    .await;

    let reader_hash: [u8; 32] = reader.hash().unpack();
    let (status, json) = get_json(
        &app,
        &format!("/transactions/0x{}/detail", hex::encode(reader_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["headerDeps"],
        serde_json::json!([{
            "blockHash": format!("0x{}", hex::encode(deposit_block_hash)),
            "blockNumber": 5,
        }]),
        "{json}"
    );
    assert!(json["cellbaseWitness"].is_null(), "{json}");

    let cellbase_hash: [u8; 32] = cellbase.hash().unpack();
    let (status, json) = get_json(
        &app,
        &format!("/transactions/0x{}/detail", hex::encode(cellbase_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["headerDeps"], serde_json::json!([]), "{json}");
    assert_eq!(
        json["cellbaseWitness"],
        serde_json::json!({
            "lock": {
                "codeHash": format!("0x{}", "9b".repeat(32)),
                "hashType": "type",
                "args": format!("0x{}", "42".repeat(20)),
            },
            "message": format!("0x{}", hex::encode(&message)),
        }),
        "{json}"
    );
    assert_eq!(json["witnessDetails"][0]["kind"], "cellbase", "{json}");
    // The one input whose address is null: the cellbase's null out point
    // spends no cell, so it has no lock, no capacity and no address (lane
    // "address without a length limit": every lock has an address, and this
    // is the reason `inputs[].address` stays nullable).
    let input = &json["inputs"][0];
    assert!(input["address"].is_null(), "{json}");
    assert!(input["lock"].is_null(), "{json}");
    assert!(input["capacity"].is_null(), "{json}");
}

// ---------------------------------------------------------------------------
// Lane R2b-a · transaction page read-path additions (TX-18, TX-22, TX-23,
// TX-25).
// ---------------------------------------------------------------------------

/// The canonical hash of block 489 in [`cellbase_pays_fixture`]'s store.
const CELLBASE_PAYS_TARGET_HASH: [u8; 32] = [0x89; 32];

/// Block 500 on the node and in the store: a cellbase and one plain
/// transaction (block 500's cellbase pays block 489's reward on the mainnet
/// window).
async fn cellbase_pays_fixture() -> (axum::Router, [u8; 32], [u8; 32]) {
    use ckb_types::bytes::Bytes;
    use ckb_types::core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder};
    use ckb_types::packed;
    use ckb_types::prelude::*;

    let store = test_store();
    seed_genesis_baseline(&store);
    let lock = packed::Script::new_builder()
        .code_hash(packed::Byte32::new([0x9b; 32]))
        .hash_type(ckb_types::core::ScriptHashType::Type.into())
        .args(Bytes::from(vec![0x42; 20]).pack())
        .build();
    let output = packed::CellOutput::new_builder()
        .capacity(100_000_000_000u64.pack())
        .lock(lock.clone())
        .build();
    let cellbase = TransactionBuilder::default()
        .input(packed::CellInput::new_cellbase_input(500))
        .output(output.clone())
        .output_data(Bytes::new().pack())
        .witness(
            packed::CellbaseWitness::new_builder()
                .lock(lock)
                .build()
                .as_bytes()
                .pack(),
        )
        .build();
    let plain = TransactionBuilder::default()
        .output(output)
        .output_data(Bytes::new().pack())
        .build();
    let block = BlockBuilder::default()
        .number(500u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(cellbase.clone())
        .transaction(plain.clone())
        .build();
    let block_hash: [u8; 32] = block.hash().unpack();
    let chain = seed_ckb_chain(&[block]);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(500, &detail_fixture_header(block_hash, 1_700_000_000_000));
    // R-6a: the block 500's cellbase pays (489) is canonical in the store, so
    // `pays` can name its hash. A canonical block has its cellbase, which pays
    // its own target in turn: seed that chain of cellbases down to block 5,
    // whose target would be genesis or earlier (it pays nothing).
    let mut paid = 489i64;
    while paid > 0 {
        let hash = if paid == 489 {
            CELLBASE_PAYS_TARGET_HASH
        } else {
            let mut hash = [0xbbu8; 32];
            hash[..8].copy_from_slice(&paid.to_be_bytes());
            hash
        };
        let mut header = detail_fixture_header(hash, 1_700_000_000_000 - (500 - paid) * 10_000);
        header.transactions_count = 1;
        batch.put_block_header(paid, &header);
        let mut tx_hash = [0xcbu8; 32];
        tx_hash[..8].copy_from_slice(&paid.to_be_bytes());
        batch.put_tx_hash_map(&tx_hash, paid, 0);
        batch.put_tx_index(
            paid,
            0,
            &TxIndexEntry {
                tx_hash,
                is_cellbase: true,
                timestamp: header.timestamp,
                inputs_count: 1,
                outputs_count: 1,
                fee: 0,
                tx_size: 100,
                cycles: None,
                semantic_tags: 0,
            },
        );
        batch.put_cell(
            &tx_hash,
            0,
            &LiveCellInfo {
                capacity: 100_000_000_000,
                lock_code_hash: [0x9b; 32],
                lock_hash_type: 1,
                lock_args: vec![0x42; 20],
                type_code_hash: None,
                type_hash_type: None,
                type_args: None,
                data_size: 0,
                udt_amount: None,
                data_hash: None,
            },
            paid,
        );
        paid -= 11;
    }
    let mut hashes = [[0u8; 32]; 2];
    for (index, tx, is_cellbase) in [(0, &cellbase, true), (1, &plain, false)] {
        let tx_hash: [u8; 32] = tx.hash().unpack();
        hashes[index as usize] = tx_hash;
        batch.put_tx_hash_map(&tx_hash, 500, index);
        batch.put_tx_index(
            500,
            index,
            &TxIndexEntry {
                tx_hash,
                is_cellbase,
                timestamp: 1_700_000_000_000,
                inputs_count: if is_cellbase { 1 } else { 0 },
                outputs_count: 1,
                fee: 0,
                tx_size: 100,
                cycles: None,
                semantic_tags: 0,
            },
        );
        batch.put_cell(
            &tx_hash,
            0,
            &LiveCellInfo {
                capacity: 100_000_000_000,
                lock_code_hash: [0x9b; 32],
                lock_hash_type: 1,
                lock_args: vec![0x42; 20],
                type_code_hash: None,
                type_hash_type: None,
                type_args: None,
                data_size: 0,
                udt_amount: None,
                data_hash: None,
            },
            500,
        );
    }
    batch.put_tx_actions(&make_test_tx_actions(
        &[0x77; 32],
        &hashes[1],
        &block_hash,
        500,
        1,
        0,
        0,
    ));
    batch.commit().unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    ))
    .await;
    (app, hashes[0], hashes[1])
}

/// TX-23 / TX-25: a cellbase row and the cellbase's detail say which block's
/// reward it pays (`#N − 11` on mainnet: read-time arithmetic on the
/// consensus window, the block page's rule), on every transaction surface;
/// any other transaction's `pays` is `null`.
#[tokio::test]
async fn cellbase_rows_and_detail_name_the_block_they_pay() {
    let (app, cellbase, plain) = cellbase_pays_fixture().await;
    // R-6a (TX-23 / TX-25 / BA-12): the hash too, read from the store's
    // canonical header of the target — the block page's `cellbasePays` path.
    let pays = serde_json::json!({
        "number": 489,
        "hash": format!("0x{}", hex::encode(CELLBASE_PAYS_TARGET_HASH)),
    });
    let (status, json) =
        get_json(&app, &format!("/transactions/0x{}", hex::encode(cellbase))).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["pays"], pays, "{json}");
    let (status, json) = get_json(&app, &format!("/transactions/0x{}", hex::encode(plain))).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(json["pays"].is_null(), "{json}");

    let (status, page) = get_json(&app, "/transactions?activity_type=cellbase").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["data"][0]["pays"], pays, "{page}");
    let (status, latest) = get_json(&app, "/transactions?limit=5").await;
    assert_eq!(status, StatusCode::OK, "{latest}");
    let row = latest["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["isCellbase"] == true)
        .unwrap_or_else(|| panic!("the cellbase row: {latest}"));
    assert_eq!(row["pays"], pays, "{latest}");

    let (status, detail) = get_json(
        &app,
        &format!("/transactions/0x{}/detail", hex::encode(cellbase)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["pays"], pays, "{detail}");
    let (status, detail) = get_json(
        &app,
        &format!("/transactions/0x{}/detail", hex::encode(plain)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert!(detail["pays"].is_null(), "{detail}");
}

/// R-6a: a cellbase the node has committed and this store has not indexed
/// yet still names the block it pays, `{ number, hash }`. That branch reads
/// the node only (the store may lag the target too), so the target's hash is
/// the node's canonical header at that height.
#[tokio::test]
async fn awaiting_index_cellbase_names_the_hash_of_the_block_it_pays() {
    use ckb_types::bytes::Bytes;
    use ckb_types::core::TransactionBuilder;
    use ckb_types::packed;
    use ckb_types::prelude::*;

    let store = test_store();
    seed_genesis_baseline(&store);
    let lock = packed::Script::new_builder()
        .code_hash(packed::Byte32::new([0x9b; 32]))
        .hash_type(ckb_types::core::ScriptHashType::Type.into())
        .args(Bytes::from(vec![0x42; 20]).pack())
        .build();
    let cellbase = TransactionBuilder::default()
        .input(packed::CellInput::new_cellbase_input(500))
        .output(
            packed::CellOutput::new_builder()
                .capacity(100_000_000_000u64.pack())
                .lock(lock.clone())
                .build(),
        )
        .output_data(Bytes::new().pack())
        .witness(
            packed::CellbaseWitness::new_builder()
                .lock(lock)
                .build()
                .as_bytes()
                .pack(),
        )
        .build();
    let hash = format!("0x{}", hex::encode(cellbase.hash().raw_data()));
    let rpc_tx: ckb_jsonrpc_types::TransactionView = cellbase.clone().into();
    let response = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "transaction": rpc_tx.inner,
            "cycles": null,
            "fee": null,
            "time_added_to_pool": null,
            "min_replace_fee": null,
            "tx_status": {
                "status": "committed",
                "block_hash": format!("0x{}", "50".repeat(32)),
                "block_number": "0x1f4",
                "reason": null
            }
        }
    });
    let server = MockServer::start().await;
    let mut response = response;
    response["result"]["transaction"]["hash"] = serde_json::json!(hash);
    mount_transaction_rpc(&server, response).await;
    let target_hash = format!("0x{}", "48".repeat(32));
    mount_header_rpc(&server, 489, &target_hash, 1).await;

    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["poolStatus"], "committed_awaiting_index", "{json}");
    assert_eq!(
        json["pays"],
        serde_json::json!({"number": 489, "hash": target_hash}),
        "{json}"
    );
}

/// TX-18 / TX-22: one rule each, decided in the API. The fee is paid by the
/// lock(s) whose inputs exceed what the transaction returns to them (net
/// outflow, largest first); an output is change when it carries no type
/// script and its lock is one of those payers, an input lock whose outputs
/// hold less than its inputs (lanes E7 and E7b: the tests after this one).
#[tokio::test]
async fn detail_names_the_fee_payer_and_flags_change_outputs() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let parent = pending_previous_output_hash_hex();
    let lock = |args: &str| {
        serde_json::json!({
            "code_hash": TEST_SECP_LOCK_CODE_HASH,
            "hash_type": "type",
            "args": args,
        })
    };
    let (a, b, c) = (
        format!("0x{}", "33".repeat(20)),
        format!("0x{}", "44".repeat(20)),
        format!("0x{}", "55".repeat(20)),
    );
    mount_transaction_rpc(
        &server,
        transaction_rpc_response(
            &parent,
            &[(&format!("0x{}", "ee".repeat(32)), 0)],
            vec![
                serde_json::json!({"capacity": "0x174876e800", "lock": lock(&a), "type": null}),
                serde_json::json!({"capacity": "0x2540be400", "lock": lock(&b), "type": null}),
            ],
            vec!["0x".into(), "0x".into()],
            "committed",
            Some((0x1000, &format!("0x{}", "cc".repeat(32)))),
        ),
    )
    .await;
    // 1,000 CKB (a) + 100 CKB (b) in; 600 CKB to c, 399.99999 CKB back to a,
    // 100 CKB to b under a type script: a pays the 0.00001 CKB fee.
    let hash = pending_tx_hash_hex();
    mount_transaction_rpc(
        &server,
        transaction_rpc_response(
            &hash,
            &[(&parent, 0), (&parent, 1)],
            vec![
                serde_json::json!({"capacity": "0xdf8475800", "lock": lock(&c), "type": null}),
                serde_json::json!({"capacity": "0x9502f8c18", "lock": lock(&a), "type": null}),
                serde_json::json!({
                    "capacity": "0x2540be400",
                    "lock": lock(&b),
                    "type": {"code_hash": format!("0x{}", "99".repeat(32)), "hash_type": "type", "args": "0x"},
                }),
            ],
            vec!["0x".into(), "0x".into(), "0x".into()],
            "pending",
            None,
        ),
    )
    .await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;
    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["fee"], "1000", "{json}");
    let payers = json["feePaidBy"].as_array().expect("feePaidBy");
    assert_eq!(payers.len(), 1, "{json}");
    assert_eq!(payers[0]["address"], json["inputs"][0]["address"], "{json}");
    assert_eq!(payers[0]["outflow"], "60000001000", "{json}");
    let flags: Vec<bool> = json["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|output| output["isChange"].as_bool().expect("isChange"))
        .collect();
    assert_eq!(flags, vec![false, true, false], "{json}");
}

// Lane E7 · what "change" means. Change is plain CKB a transaction gives back to
// a spender that comes out of it with less CKB than it put in (lane E7b, the
// owner's ruling: a lock exactly even has none): an output with no type script
// whose lock is an input lock, where that lock's outputs (typed ones too) hold
// less CKB than its inputs: the fee payers (TX-18) of the same sums. Where they
// hold more, the lock also received CKB here, and the chain does not say which
// of its cells (or which part of one) holds what it received: none of them is
// marked. The fee payer does not move.

/// A cell of `capacity` shannons under the lock `(code hash, args)` by type,
/// with the type script `r#type` (or none), as a node's RPC writes it.
fn change_rule_cell(
    capacity: u64,
    lock: (&str, &str),
    r#type: Option<serde_json::Value>,
) -> serde_json::Value {
    serde_json::json!({
        "capacity": format!("0x{capacity:x}"),
        "lock": {"code_hash": lock.0, "hash_type": "type", "args": lock.1},
        "type": r#type,
    })
}

/// The Fiber Commitment Lock's code hash (by type), as mainnet runs it.
const FIBER_COMMITMENT_LOCK: &str =
    "0x2d45c4d3ed3e942f1945386ee82a5d1b7e4bb16d7fe1ab015421174ab747406c";

/// The detail of a pending transaction that spends every output of one
/// committed parent (`spent`: each cell with its data, in order; the parent
/// sits in block 2,000, hash `b1…`) and creates `created` (empty data): its
/// outputs' change marks, its fee payers as (input index of the payer's first
/// cell, outflow), and the whole answer. `server` may carry other mounts (the
/// headers a Nervos DAO withdrawal reads).
async fn change_marks_and_payers(
    server: MockServer,
    spent: Vec<(serde_json::Value, String)>,
    created: Vec<serde_json::Value>,
) -> (Vec<bool>, Vec<(usize, String)>, serde_json::Value) {
    let store = test_store();
    seed_genesis_baseline(&store);
    let parent = format!("0x{}", "e7".repeat(32));
    let (cells, data): (Vec<_>, Vec<_>) = spent.into_iter().unzip();
    let spent_count = cells.len();
    mount_transaction_rpc(
        &server,
        transaction_rpc_response(
            &parent,
            &[(&format!("0x{}", "e6".repeat(32)), 0)],
            cells,
            data,
            "committed",
            Some((2_000, &format!("0x{}", "b1".repeat(32)))),
        ),
    )
    .await;
    let hash = pending_tx_hash_hex();
    let inputs: Vec<(&str, u32)> = (0..spent_count)
        .map(|index| (parent.as_str(), u32::try_from(index).unwrap()))
        .collect();
    let created_data = vec!["0x".to_string(); created.len()];
    mount_transaction_rpc(
        &server,
        transaction_rpc_response(&hash, &inputs, created, created_data, "pending", None),
    )
    .await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;
    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let flags = json["outputs"]
        .as_array()
        .expect("outputs")
        .iter()
        .map(|output| output["isChange"].as_bool().expect("isChange"))
        .collect();
    let inputs = json["inputs"].as_array().expect("inputs");
    let payers = json["feePaidBy"]
        .as_array()
        .expect("feePaidBy")
        .iter()
        .map(|payer| {
            let first = inputs
                .iter()
                .position(|input| input["address"] == payer["address"])
                .expect("a fee payer is an input's owner");
            (
                first,
                payer["outflow"].as_str().expect("outflow").to_string(),
            )
        })
        .collect();
    (flags, payers, json)
}

/// Lane E7 · a Fiber channel's settlement (mainnet 0x648c489a…, channel
/// 0x3cce5863…): the settling party spends a plain cell of its own for the fee
/// beside the commitment cell, and gets two plain cells back, its payout out of
/// the channel (999.99999545 CKB) and the remainder of its fee cell. The party
/// put in 399.99997543 CKB and its plain cells hold 1,399.99996276: it received
/// CKB here, and no rule tells which cell is the remainder, so neither says
/// change. The commitment cell's lock paid the fee, as before.
#[tokio::test]
async fn a_fiber_settlement_payout_is_not_change() {
    let party = (
        TEST_SECP_LOCK_CODE_HASH,
        "0xa9631ecab784e46aba801e4871c57a092929a6fa",
    );
    let other = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x9c636e7c3f711fc3b6784b073eac7777742c3d8f",
    );
    let commitment = (
        FIBER_COMMITMENT_LOCK,
        "0xac47cad13bef8a2b025abb8726b72bc59d6ffdef06000000000100a00000000000000000",
    );
    let (flags, payers, json) = change_marks_and_payers(
        MockServer::start().await,
        vec![
            (
                change_rule_cell(106_199_999_545, commitment, None),
                "0x".into(),
            ),
            (change_rule_cell(39_999_997_543, party, None), "0x".into()),
        ],
        vec![
            change_rule_cell(6_199_999_545, other, None),
            change_rule_cell(99_999_999_545, party, None),
            change_rule_cell(39_999_996_731, party, None),
        ],
    )
    .await;
    assert_eq!(json["fee"], "1267", "{json}");
    assert_eq!(payers, vec![(0, "106199999545".to_string())], "{json}");
    assert_eq!(flags, vec![false, false, false], "{json}");
}

/// Lane E7 · a Fiber settlement into one cell of the party (mainnet
/// 0x25fd4533…, channel 0x418f83b3…) and a partial settlement that replaces
/// the commitment cell (0xbb279332…, channel 0x0296c287…): the party's one
/// plain cell holds its fee cell's remainder and what it took out of the
/// channel together. More than it put in: not change. The payer is the
/// commitment cell's lock.
#[tokio::test]
async fn a_fiber_payout_merged_with_the_fee_cell_is_not_change() {
    let party = (
        TEST_SECP_LOCK_CODE_HASH,
        "0xe2d5f53fcb8fde1a17cc8f81bde5ef9a92bcf7fc",
    );
    let commitment = (
        FIBER_COMMITMENT_LOCK,
        "0x1f3e0ef7a2f4f57afdd36b941b1daba9aac6960601000000000100a000000000000000065232a1e199cc96188b57f7fc7cb32cb18a8573c101",
    );
    let (flags, payers, json) = change_marks_and_payers(
        MockServer::start().await,
        vec![
            (
                change_rule_cell(9_899_999_544, commitment, None),
                "0x".into(),
            ),
            (change_rule_cell(9_900_000_000, party, None), "0x".into()),
        ],
        vec![change_rule_cell(19_799_998_906, party, None)],
    )
    .await;
    assert_eq!(json["fee"], "638", "{json}");
    assert_eq!(payers, vec![(0, "9899999544".to_string())], "{json}");
    assert_eq!(flags, vec![false], "{json}");

    let party = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x95f4f4dc17a48d6617596cf8434bf052635fe5d4",
    );
    let (flags, payers, json) = change_marks_and_payers(
        MockServer::start().await,
        vec![
            (
                change_rule_cell(
                    74_999_999_544,
                    (
                        FIBER_COMMITMENT_LOCK,
                        "0xa630120875e9f25c4b875fb660ad4a69a169040601000000000100a00000000000000001cdf079f6a6dc74cf2c886763bdc528f87126814800",
                    ),
                    None,
                ),
                "0x".into(),
            ),
            (change_rule_cell(14_699_998_132, party, None), "0x".into()),
        ],
        vec![
            change_rule_cell(
                49_999_999_544,
                (
                    FIBER_COMMITMENT_LOCK,
                    "0xa630120875e9f25c4b875fb660ad4a69a169040601000000000100a000000000000000012d0ce29778ec0b1b5d22fd7b187715e55bd473d001",
                ),
                None,
            ),
            change_rule_cell(39_699_997_348, party, None),
        ],
    )
    .await;
    assert_eq!(json["fee"], "784", "{json}");
    assert_eq!(payers, vec![(0, "74999999544".to_string())], "{json}");
    assert_eq!(flags, vec![false, false], "{json}");
}

/// Lane E7 · an owner that puts in a cell of its own and is sent more into
/// the same cell by another (mainnet 0x962b1060…: 29 cells of one lock and one
/// of the receiver's, all into one cell of the receiver's). The receiver's
/// cell holds more than it put in: not change. The sender pays the fee.
#[tokio::test]
async fn a_cell_that_also_receives_a_payment_is_not_change() {
    let sender = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x8805eaf629140c223ece7e00000000000000aa01",
    );
    let receiver = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x0423def991ca6720065c1300000000000000bb02",
    );
    let (flags, payers, json) = change_marks_and_payers(
        MockServer::start().await,
        vec![
            (change_rule_cell(56_975_641_624, sender, None), "0x".into()),
            (change_rule_cell(56_975_652_497, sender, None), "0x".into()),
            (change_rule_cell(9_090_356_811, receiver, None), "0x".into()),
        ],
        vec![change_rule_cell(
            56_975_641_624 + 56_975_652_497 + 9_090_356_811 - 1_000,
            receiver,
            None,
        )],
    )
    .await;
    assert_eq!(json["fee"], "1000", "{json}");
    assert_eq!(
        payers,
        vec![(0, (56_975_641_624u64 + 56_975_652_497).to_string())],
        "{json}"
    );
    assert_eq!(flags, vec![false], "{json}");
}

/// Lane E7 · a Nervos DAO withdrawal whose compensation lands beside the
/// principal in one plain cell (mainnet 0x10c32e3c…; the numbers of
/// `pending_dao_withdrawal_is_served_with_its_exact_fee`: 300 CKB, 15.8 CKB of
/// compensation, a 0.00001 CKB fee). The cell holds more than the owner put
/// in: not change. No lock's balance fell, so nobody is named as the payer, as
/// before. Where the compensation does not cover the fee (an equal accumulated
/// rate), the cell holds less than the owner put in: change, and the owner
/// pays the fee.
#[tokio::test]
async fn a_nervos_dao_withdrawal_is_change_only_where_it_returns_less_than_went_in() {
    // 60 bytes of args: the cell occupies 142 CKB, the test vector's figure.
    let args = format!("0x{}", "44".repeat(60));
    let owner = (TEST_SECP_LOCK_CODE_HASH, args.as_str());
    let deposit_block_number: u64 = 1_000;
    let request_capacity: u64 = 300_00000000;
    let fee: u64 = 1_000;
    for (request_ar, compensation, change, payer) in [
        (11_000u64, 15_80000000u64, false, None),
        (10_000, 0, true, Some(fee)),
    ] {
        let server = MockServer::start().await;
        mount_header_rpc(
            &server,
            deposit_block_number,
            &format!("0x{}", "b0".repeat(32)),
            10_000,
        )
        .await;
        mount_header_rpc(
            &server,
            2_000,
            &format!("0x{}", "b1".repeat(32)),
            request_ar,
        )
        .await;
        let (flags, payers, json) = change_marks_and_payers(
            server,
            vec![(
                change_rule_cell(
                    request_capacity,
                    owner,
                    Some(serde_json::json!({
                        "code_hash": ckbadger_indexer::parser::dao::DAO_CODE_HASH,
                        "hash_type": "type",
                        "args": "0x",
                    })),
                ),
                format!("0x{}", hex::encode(deposit_block_number.to_le_bytes())),
            )],
            vec![change_rule_cell(
                request_capacity + compensation - fee,
                owner,
                None,
            )],
        )
        .await;
        assert_eq!(json["fee"], fee.to_string(), "{json}");
        assert_eq!(
            payers,
            payer
                .map(|outflow: u64| vec![(0, outflow.to_string())])
                .unwrap_or_default(),
            "AR {request_ar}: {json}"
        );
        assert_eq!(flags, vec![change], "AR {request_ar}: {json}");
    }
}

/// A type script standing in for a token's (xUDT's on mainnet): the rule reads
/// only whether a cell has a type script.
fn change_rule_token() -> serde_json::Value {
    serde_json::json!({
        "code_hash": format!("0x{}", "99".repeat(32)),
        "hash_type": "type",
        "args": "0x",
    })
}

/// Lane E7 · a pool whose plain reserve grows by a sliver while its token cell
/// keeps its capacity (mainnet 0x398d6872…, a UTXOSwap fill: the pool took
/// 0.00996994 CKB for the tokens it gave). The pool's outputs hold more than it
/// put in, so its reserve is not change. A rule that set the lock's plain
/// outputs against ALL its inputs (the token cell's capacity counted as spare)
/// would call it change: it is what decided the rule over that one. The
/// batcher's own cell, less the fee, stays change.
#[tokio::test]
async fn a_pool_reserve_that_grows_is_not_change() {
    let user = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x3547c9aa00000000000000000000000000000001",
    );
    let receiver = (
        TEST_SECP_LOCK_CODE_HASH,
        "0xd00c84f000000000000000000000000000000002",
    );
    let pool = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x393df33500000000000000000000000000000003",
    );
    let batcher = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x42e11d5e294aa6901d30f0d4fb50fb30222b7f54",
    );
    let token = change_rule_token;
    let (flags, payers, json) = change_marks_and_payers(
        MockServer::start().await,
        vec![
            (change_rule_cell(24_300_996_994, user, None), "0x".into()),
            (
                change_rule_cell(24_300_000_000, user, Some(token())),
                "0x".into(),
            ),
            (
                change_rule_cell(305_246_901_634_874, pool, None),
                "0x".into(),
            ),
            (
                change_rule_cell(15_400_000_000, pool, Some(token())),
                "0x".into(),
            ),
            (change_rule_cell(99_438_421_510, batcher, None), "0x".into()),
        ],
        vec![
            change_rule_cell(14_800_000_000, receiver, Some(token())),
            change_rule_cell(14_400_000_000, receiver, Some(token())),
            change_rule_cell(19_400_000_000, receiver, None),
            change_rule_cell(305_246_902_631_868, pool, None),
            change_rule_cell(15_400_000_000, pool, Some(token())),
            change_rule_cell(99_438_411_180, batcher, None),
        ],
    )
    .await;
    assert_eq!(json["fee"], "10330", "{json}");
    assert_eq!(
        payers,
        vec![(0, "48600996994".to_string()), (4, "10330".to_string())],
        "{json}"
    );
    assert_eq!(
        flags,
        vec![false, false, false, false, false, true],
        "{json}"
    );
}

/// Lane E7 · a plain cell beside a typed cell given by another: the owner put
/// in 1,000 CKB and comes out with its plain cell (999.99999 CKB) and the
/// giver's 142 CKB token cell. Its outputs hold more than it put in, and which
/// of its cells holds what it was given is no fact of the chain: not change.
/// (No transaction of the count has this shape; it is the price of the rule
/// that reads the pool above right.) The giver pays the fee.
#[tokio::test]
async fn a_plain_cell_beside_a_cell_given_by_another_is_not_change() {
    let owner = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x7777777777777777777777777777777777777777",
    );
    let giver = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x8888888888888888888888888888888888888888",
    );
    let (flags, payers, json) = change_marks_and_payers(
        MockServer::start().await,
        vec![
            (change_rule_cell(100_000_000_000, owner, None), "0x".into()),
            (
                change_rule_cell(142_00000000, giver, Some(change_rule_token())),
                "0x".into(),
            ),
        ],
        vec![
            change_rule_cell(142_00000000, owner, Some(change_rule_token())),
            change_rule_cell(100_000_000_000 - 1_000, owner, None),
        ],
    )
    .await;
    assert_eq!(json["fee"], "1000", "{json}");
    assert_eq!(payers, vec![(1, "14200000000".to_string())], "{json}");
    assert_eq!(flags, vec![false, false], "{json}");
}

/// Lane E7 · what stays change, each a shape of the count:
/// - an owner gathering its own cells (every output its own, less than it put
///   in);
/// - two parties opening a Fiber channel (mainnet 0x6c88fa92…, channel
///   0x01f14367…): each funds the channel's cell and gets its remainder back;
///   both pay;
/// - an owner sending a token out of two token cells of its own and getting
///   their spare capacity back in a plain cell (0xad8cb227…): its plain cell
///   holds more than its PLAIN inputs, yet the owner put in more than it got
///   back, so it is change (a rule by plain inputs only would drop it);
/// - a pool paying CKB out of its reserve (0x36a14913…, a UTXOSwap fill): the
///   reserve, less what it paid, is the pool's change.
#[tokio::test]
async fn change_stays_on_an_owners_own_remainder() {
    let owner = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x7777777777777777777777777777777777777777",
    );
    let (flags, payers, _) = change_marks_and_payers(
        MockServer::start().await,
        vec![
            (change_rule_cell(100_00000000, owner, None), "0x".into()),
            (change_rule_cell(200_00000000, owner, None), "0x".into()),
        ],
        vec![change_rule_cell(300_00000000 - 1_000, owner, None)],
    )
    .await;
    assert_eq!(payers, vec![(0, "1000".to_string())]);
    assert_eq!(flags, vec![true]);

    let a = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x7f0a30a2da9ee266d6f901daa52605d855c04449",
    );
    let b = (
        TEST_SECP_LOCK_CODE_HASH,
        "0xb2811a989616fdd2c5a676a798c6f9aa64eb6338",
    );
    let funding = (
        "0xe45b1f8f21bff23137035a3ab751d75b36a981deec3e7820194b9c042967f4f1",
        "0x06ddf5294a4c682731edbfc6d9093d1b057055c6",
    );
    let (flags, payers, json) = change_marks_and_payers(
        MockServer::start().await,
        vec![
            (change_rule_cell(49_999_999_456, a, None), "0x".into()),
            (change_rule_cell(9_999_982_576, a, None), "0x".into()),
            (change_rule_cell(25_000_000_006, b, None), "0x".into()),
            (change_rule_cell(15_300_599_308, b, None), "0x".into()),
        ],
        vec![
            change_rule_cell(75_000_000_000, funding, None),
            change_rule_cell(9_999_981_516, a, None),
            change_rule_cell(15_300_599_016, b, None),
        ],
    )
    .await;
    assert_eq!(json["fee"], "814", "{json}");
    assert_eq!(
        payers,
        vec![
            (0, "50000000516".to_string()),
            (2, "25000000298".to_string())
        ],
        "{json}"
    );
    assert_eq!(flags, vec![false, true, true], "{json}");

    let holder = (
        TEST_SECP_LOCK_CODE_HASH,
        "0xd00c84f000000000000000000000000000000004",
    );
    let intent = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x3547c9aa00000000000000000000000000000005",
    );
    let (flags, payers, json) = change_marks_and_payers(
        MockServer::start().await,
        vec![
            (
                change_rule_cell(14_400_000_000, holder, Some(change_rule_token())),
                "0x".into(),
            ),
            (
                change_rule_cell(14_400_000_000, holder, Some(change_rule_token())),
                "0x".into(),
            ),
        ],
        vec![
            change_rule_cell(21_200_000_000, intent, Some(change_rule_token())),
            change_rule_cell(7_599_995_575, holder, None),
        ],
    )
    .await;
    assert_eq!(json["fee"], "4425", "{json}");
    assert_eq!(payers, vec![(0, "21200004425".to_string())], "{json}");
    assert_eq!(flags, vec![false, true], "{json}");

    let user = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x3547c9aa00000000000000000000000000000006",
    );
    let receiver = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x9b81979300000000000000000000000000000007",
    );
    let pool = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x393df33500000000000000000000000000000008",
    );
    let batcher = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x42e11d5e294aa6901d30f0d4fb50fb30222b7f54",
    );
    let (flags, payers, json) = change_marks_and_payers(
        MockServer::start().await,
        vec![
            (
                change_rule_cell(21_200_000_000, user, Some(change_rule_token())),
                "0x".into(),
            ),
            (
                change_rule_cell(46_763_625_593_734, pool, None),
                "0x".into(),
            ),
            (
                change_rule_cell(15_400_000_000, pool, Some(change_rule_token())),
                "0x".into(),
            ),
            (change_rule_cell(99_981_918_900, batcher, None), "0x".into()),
        ],
        vec![
            change_rule_cell(553_250_337_795, receiver, None),
            change_rule_cell(46_231_575_255_939, pool, None),
            change_rule_cell(15_400_000_000, pool, Some(change_rule_token())),
            change_rule_cell(99_981_910_930, batcher, None),
        ],
    )
    .await;
    assert_eq!(json["fee"], "7970", "{json}");
    assert_eq!(
        payers,
        vec![
            (1, "532050337795".to_string()),
            (0, "21200000000".to_string()),
            (3, "7970".to_string()),
        ],
        "{json}"
    );
    assert_eq!(flags, vec![false, true, false, true], "{json}");
}

/// Lane E7b (the owner's ruling on READ-E7 E1, board 19 ask 2: "拿回来的少于放进去的才算找零")
/// · the boundary: a lock that comes out exactly even (its cell passes through
/// the transaction whole, as a Godwoken custodian's or a bridge committee's
/// cell does on mainnet, e.g. 0x13d43fe1…5c23, which What moved lists among
/// the "participants with no change") has no change and is not a payer. A lock
/// one shannon under even paid one shannon of the fee: it is a payer and its
/// plain output is change. Main's rule (every plain output of an input lock)
/// and lane E7's (`<=`) marked the even lock's cell; this pins `<`.
#[tokio::test]
async fn a_lock_that_comes_out_exactly_even_has_no_change_and_pays_nothing() {
    let even = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x6666666666666666666666666666666666666666",
    );
    let payer = (
        TEST_SECP_LOCK_CODE_HASH,
        "0x5555555555555555555555555555555555555555",
    );
    let (flags, payers, json) = change_marks_and_payers(
        MockServer::start().await,
        vec![
            (change_rule_cell(100_00000000, even, None), "0x".into()),
            (change_rule_cell(200_00000000, payer, None), "0x".into()),
        ],
        vec![
            change_rule_cell(100_00000000, even, None),
            change_rule_cell(200_00000000 - 1_000, payer, None),
        ],
    )
    .await;
    assert_eq!(json["fee"], "1000", "{json}");
    assert_eq!(payers, vec![(1, "1000".to_string())], "{json}");
    assert_eq!(flags, vec![false, true], "{json}");

    // One shannon under even: that lock paid one shannon of the fee.
    let (flags, payers, json) = change_marks_and_payers(
        MockServer::start().await,
        vec![
            (change_rule_cell(100_00000000, even, None), "0x".into()),
            (change_rule_cell(200_00000000, payer, None), "0x".into()),
        ],
        vec![
            change_rule_cell(100_00000000 - 1, even, None),
            change_rule_cell(200_00000000 - 999, payer, None),
        ],
    )
    .await;
    assert_eq!(json["fee"], "1000", "{json}");
    assert_eq!(
        payers,
        vec![(1, "999".to_string()), (0, "1".to_string())],
        "{json}"
    );
    assert_eq!(flags, vec![true, true], "{json}");
}

/// Lane E7 fix round (READ-E7 E6) · the committed branch of the detail route
/// (the pool tests above never reach it): a block written by the indexer's
/// live path, its transaction read back from the store and the node database.
/// Three owners each spend one genesis cell of 100,000 CKB: the first pays
/// 50,000 CKB to the second and the 1 CKB fee (its remainder is change), the
/// second comes out with 150,000 CKB (it received: not change), the third
/// passes its cell through whole (exactly even: not change, by the owner's
/// ruling of lane E7b; lane E7 marked it, as main had). Red on main's rule (it
/// marked the second's cell change too).
#[tokio::test]
async fn a_committed_transaction_marks_no_change_on_a_lock_that_received() {
    use crate::api_identity_one_id::{app_over, Written};
    use crate::api_layout_pins::{plain, Chain, FUND, GENESIS_CELLBASE};

    let mut chain = Chain::default();
    let genesis = chain.block(0, 0, vec![]);
    let inputs = (0..3)
        .map(|index| chain.input(GENESIS_CELLBASE, index))
        .collect();
    let transfer = chain.tx(
        0xe700,
        inputs,
        vec![
            plain(FUND - 50_001, 0x20),
            plain(FUND + 50_000, 0x21),
            plain(FUND, 0x22),
        ],
    );
    let hash = transfer.hash.clone();
    let block = chain.block(1, 0, vec![transfer]);
    let app = app_over(Written::Live, (chain, vec![genesis, block]), 1).await;

    let (status, json) = get_json(&app.app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["blockNumber"], 1, "{json}");
    assert_eq!(json["fee"], "100000000", "{json}");
    let payers = json["feePaidBy"].as_array().expect("feePaidBy");
    assert_eq!(payers.len(), 1, "{json}");
    assert_eq!(payers[0]["address"], json["inputs"][0]["address"], "{json}");
    assert_eq!(payers[0]["outflow"], "5000100000000", "{json}");
    let flags: Vec<bool> = json["outputs"]
        .as_array()
        .expect("outputs")
        .iter()
        .map(|output| output["isChange"].as_bool().expect("isChange"))
        .collect();
    assert_eq!(flags, vec![true, false, false], "{json}");
}

/// TX-14 / TX-15: a cell dep that supplies the code of an OUTPUT lock (a lock
/// attached here, run only when that cell is spent) names it apart from the
/// scripts that ran, and every resolved member carries its code byte size
/// and the registry name of the references it supplies.
#[tokio::test]
async fn cell_deps_name_output_locks_code_sizes_and_script_names() {
    use ckb_types::prelude::*;

    let store = test_store();
    let code_data = vec![0x7fu8; 52];
    let code_hash = ckb_types::packed::CellOutput::calc_data_hash(&code_data);
    seed_script_label(store.as_ref(), code_hash.as_slice(), 2, "Test Lock");
    let code = ckb_types::core::TransactionBuilder::default()
        .output(ckb_types::packed::CellOutput::default())
        .output_data(code_data.pack())
        .build();
    let attached = ckb_types::packed::Script::new_builder()
        .code_hash(code_hash.clone())
        .hash_type(ckb_types::core::ScriptHashType::Data1.into())
        .args(ckb_types::bytes::Bytes::from(vec![0x01]).pack())
        .build();
    let tx = ckb_types::core::TransactionBuilder::default()
        .cell_dep(
            ckb_types::packed::CellDep::new_builder()
                .out_point(
                    ckb_types::packed::OutPoint::new_builder()
                        .tx_hash(code.hash())
                        .index(0u32.pack())
                        .build(),
                )
                .dep_type(ckb_types::core::DepType::Code.into())
                .build(),
        )
        .output(
            ckb_types::packed::CellOutput::new_builder()
                .lock(attached.clone())
                .build(),
        )
        .output_data(Vec::<u8>::new().pack())
        .build();
    let tx_hash: [u8; 32] = tx.hash().unpack();
    let block = ckb_types::core::BlockBuilder::default()
        .number(77u64.pack())
        .epoch(ckb_types::core::EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(code)
        .transaction(tx)
        .build();
    let chain = seed_ckb_chain(&[block]);
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    ))
    .await;

    let (status, json) = get_json(
        &app,
        &format!("/transactions/0x{}/cell-deps", hex::encode(tx_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let attached_hash = format!("0x{}", hex::encode(attached.calc_script_hash().as_slice()));
    let member = &json[0]["resolvedCells"][0];
    assert_eq!(member["scriptHashes"], serde_json::json!([]), "{json}");
    assert_eq!(
        member["outputLockScriptHashes"],
        serde_json::json!([attached_hash]),
        "{json}"
    );
    assert_eq!(member["codeSize"], 52, "{json}");
    assert_eq!(
        member["scriptNames"],
        serde_json::json!(["Test Lock"]),
        "{json}"
    );
    assert_eq!(json[0]["scriptHashes"], serde_json::json!([]), "{json}");
    assert_eq!(
        json[0]["outputLockScriptHashes"],
        serde_json::json!([attached_hash]),
        "{json}"
    );
}

/// Lane rd/api-lock-names (T SHOULD-3): a resolved dependency names the scripts
/// it supplies by the code each pair runs. The code cell's binary is
/// registered by its data hash (`data`); one output lock references it by
/// `data`, the registry's reference ("Test Lock"), another by `data1`, the
/// same code by another reference ("Test Lock · by data1").
#[tokio::test]
async fn by_pair_cell_deps_name_each_supplied_script_by_its_pair() {
    use ckb_types::prelude::*;

    let store = test_store();
    let code_data = vec![0x7fu8; 52];
    let code_hash = ckb_types::packed::CellOutput::calc_data_hash(&code_data);
    seed_script_label(store.as_ref(), code_hash.as_slice(), 0, "Test Lock");
    let code = ckb_types::core::TransactionBuilder::default()
        .output(ckb_types::packed::CellOutput::default())
        .output_data(code_data.pack())
        .build();
    let attached = |hash_type: ckb_types::core::ScriptHashType| {
        ckb_types::packed::Script::new_builder()
            .code_hash(code_hash.clone())
            .hash_type(hash_type.into())
            .args(ckb_types::bytes::Bytes::from(vec![0x01]).pack())
            .build()
    };
    let by_data = attached(ckb_types::core::ScriptHashType::Data);
    let by_data1 = attached(ckb_types::core::ScriptHashType::Data1);
    let tx = ckb_types::core::TransactionBuilder::default()
        .cell_dep(
            ckb_types::packed::CellDep::new_builder()
                .out_point(
                    ckb_types::packed::OutPoint::new_builder()
                        .tx_hash(code.hash())
                        .index(0u32.pack())
                        .build(),
                )
                .dep_type(ckb_types::core::DepType::Code.into())
                .build(),
        )
        .output(
            ckb_types::packed::CellOutput::new_builder()
                .lock(by_data.clone())
                .build(),
        )
        .output(
            ckb_types::packed::CellOutput::new_builder()
                .lock(by_data1.clone())
                .build(),
        )
        .output_data(Vec::<u8>::new().pack())
        .output_data(Vec::<u8>::new().pack())
        .build();
    let tx_hash: [u8; 32] = tx.hash().unpack();
    let block = ckb_types::core::BlockBuilder::default()
        .number(77u64.pack())
        .epoch(ckb_types::core::EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(code)
        .transaction(tx)
        .build();
    let chain = seed_ckb_chain(&[block]);
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    ))
    .await;

    let (status, json) = get_json(
        &app,
        &format!("/transactions/0x{}/cell-deps", hex::encode(tx_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let member = &json[0]["resolvedCells"][0];
    assert_eq!(
        member["outputLockScriptHashes"].as_array().unwrap().len(),
        2,
        "{json}"
    );
    assert_eq!(
        member["scriptNames"],
        serde_json::json!(["Test Lock", "Test Lock · by data1"]),
        "{json}"
    );
}

/// Molecule table of `fields` (test helper).
fn r2b_table(fields: &[Vec<u8>]) -> Vec<u8> {
    let mut size = 4 + fields.len() * 4;
    let mut offsets = Vec::new();
    for field in fields {
        offsets.extend_from_slice(&(size as u32).to_le_bytes());
        size += field.len();
    }
    let mut bytes = (size as u32).to_le_bytes().to_vec();
    bytes.extend(offsets);
    for field in fields {
        bytes.extend(field);
    }
    bytes
}

/// Molecule `Bytes` of `content` (test helper).
fn r2b_bytes(content: &[u8]) -> Vec<u8> {
    let mut bytes = (content.len() as u32).to_le_bytes().to_vec();
    bytes.extend(content);
    bytes
}

/// TX-36: a CoBuild action whose script is a Spore in this transaction is
/// decoded with the Spore action schema (`SporeAction`, spore-contract
/// `action.mol`) and named — `TransferSpore` — while an action for a script
/// with no known schema keeps only its hashes and raw data.
#[tokio::test]
async fn detail_names_cobuild_actions_of_a_known_schema() {
    // a Spore pair by data1, as the fixture's type says
    let json = cobuild_detail_with_a_spore_type_by("data1", 2).await;
    let actions = json["witnessDetails"][0]["actions"]
        .as_array()
        .unwrap_or_else(|| panic!("CoBuild actions: {json}"));
    assert_eq!(actions.len(), 2, "{json}");
    assert_eq!(actions[0]["schema"], "spore", "{json}");
    assert_eq!(actions[0]["name"], "TransferSpore", "{json}");
    // R-7: an unknown schema is stated, not omitted: `schema` and `name` are
    // null and the action is identified by its `scriptInfoHash`.
    assert_eq!(
        actions[1].get("schema"),
        Some(&serde_json::Value::Null),
        "{json}"
    );
    assert_eq!(
        actions[1].get("name"),
        Some(&serde_json::Value::Null),
        "{json}"
    );
    assert_eq!(
        actions[1]["scriptInfoHash"],
        format!("0x{}", "11".repeat(32))
    );
    assert_eq!(actions[1]["data"], "0x01000000aa", "{json}");
}

/// resync fix round S2 (logic S2, `transaction_structure.rs:316-330`): a CoBuild
/// schema is read by the pair the type script runs, not by its code hash. The
/// Spore binary's code hash by `data2` is the same code (a registered binary
/// pair) and its actions are named; by `type` it runs no registered code (no
/// Type ID cell has that hash), so its action keeps its hashes and raw data.
#[tokio::test]
async fn detail_names_cobuild_actions_by_the_pair_the_type_runs() {
    for (label, byte, schema, name) in [
        (
            "data2",
            4,
            serde_json::json!("spore"),
            serde_json::json!("TransferSpore"),
        ),
        ("type", 1, serde_json::Value::Null, serde_json::Value::Null),
    ] {
        let json = cobuild_detail_with_a_spore_type_by(label, byte).await;
        let action = &json["witnessDetails"][0]["actions"][0];
        assert_eq!(
            (action.get("schema"), action.get("name")),
            (Some(&schema), Some(&name)),
            "the Spore binary by {label}: {json}"
        );
    }
}

/// The detail of a pending transaction whose output is typed by the Spore
/// binary (the registered Spore pair's code hash) by `hash_type_label`
/// (`hash_type_byte`), with a CoBuild witness carrying a TransferSpore
/// action for that script and one action for an unknown script.
async fn cobuild_detail_with_a_spore_type_by(
    hash_type_label: &str,
    hash_type_byte: u8,
) -> serde_json::Value {
    let network = ckbadger_indexer::parser::registry::Network::Mainnet;
    use ckbadger_indexer::parser::registry::{ProtocolScript, PROTOCOL_REGISTRY};
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let parent = pending_previous_output_hash_hex();
    mount_transaction_rpc(
        &server,
        funding_transaction_rpc_response("0x174876e800", &format!("0x{}", "33".repeat(20))),
    )
    .await;
    // the Spore binary: a registered Spore pair by data1
    let spore_code = PROTOCOL_REGISTRY
        .protocol_pairs_on(network)
        .filter(|((_, hash_type), p)| *p == ProtocolScript::SporeNft && *hash_type == 2)
        .min_by_key(|((hash, _), _)| *hash)
        .unwrap()
        .0
         .0
        .to_vec();
    let spore_id = [0x41u8; 32];
    let spore_type = serde_json::json!({
        "code_hash": format!("0x{}", hex::encode(&spore_code)),
        "hash_type": hash_type_label,
        "args": format!("0x{}", hex::encode(spore_id)),
    });
    let spore_hash =
        ckbadger_api::utils::address::compute_script_hash(&spore_code, hash_type_byte, &spore_id);
    let lock = |args: u8| {
        r2b_table(&[
            TEST_SECP_LOCK_CODE_HASH
                .trim_start_matches("0x")
                .as_bytes()
                .chunks(2)
                .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
                .collect(),
            vec![1],
            r2b_bytes(&[args; 20]),
        ])
    };
    let address = |args: u8| [0u32.to_le_bytes().to_vec(), lock(args)].concat();
    // SporeAction::TransferSpore (union item 1) { spore_id, from, to }.
    let transfer = [
        1u32.to_le_bytes().to_vec(),
        r2b_table(&[spore_id.to_vec(), address(0x33), address(0x44)]),
    ]
    .concat();
    let action = |script_hash: &[u8], data: &[u8]| {
        r2b_table(&[vec![0x11; 32], script_hash.to_vec(), r2b_bytes(data)])
    };
    let message = r2b_table(&[r2b_table(&[
        action(&spore_hash, &transfer),
        action(&[0x30; 32], &[1, 0, 0, 0, 0xaa]),
    ])]);
    let witness = [
        0xff000001u32.to_le_bytes().to_vec(),
        r2b_table(&[vec![0, 0, 0, 0], message]),
    ]
    .concat();
    let spore_data = r2b_table(&[r2b_bytes(b"text/plain"), r2b_bytes(b"hello"), vec![]]);
    let hash = pending_tx_hash_hex();
    let mut response = transaction_rpc_response(
        &hash,
        &[(&parent, 0)],
        vec![serde_json::json!({
            "capacity": "0x174876e400",
            "lock": {
                "code_hash": TEST_SECP_LOCK_CODE_HASH,
                "hash_type": "type",
                "args": format!("0x{}", "44".repeat(20)),
            },
            "type": spore_type,
        })],
        vec![format!("0x{}", hex::encode(&spore_data))],
        "pending",
        None,
    );
    response["result"]["transaction"]["witnesses"] =
        serde_json::json!([format!("0x{}", hex::encode(&witness))]);
    mount_transaction_rpc(&server, response).await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;
    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    json
}

/// R-7 (TX-36): every schema the scripts registry declares names its
/// actions through the one registry lookup — here a Spore Cluster Proxy
/// (`SporeAction::MintProxy`, union item 5, a 3-field table), which no
/// hard-coded family table knew.
#[tokio::test]
async fn detail_names_cobuild_actions_of_every_registry_schema() {
    // Spore Cluster Proxy (testnet, `docs/metadata/scripts/spore-cluster-proxy.toml`).
    let proxy_code =
        hex::decode("4349889bda064adab8f49f7dd8810d217917f7df28e9b2a1df0b74442399670a").unwrap();
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let parent = pending_previous_output_hash_hex();
    mount_transaction_rpc(
        &server,
        funding_transaction_rpc_response("0x174876e800", &format!("0x{}", "33".repeat(20))),
    )
    .await;
    let proxy_args = [0x51u8; 32];
    let proxy_hash = ckbadger_api::utils::address::compute_script_hash(&proxy_code, 2, &proxy_args);
    let lock = r2b_table(&[
        hex::decode(TEST_SECP_LOCK_CODE_HASH.trim_start_matches("0x")).unwrap(),
        vec![1],
        r2b_bytes(&[0x44; 20]),
    ]);
    let address = [0u32.to_le_bytes().to_vec(), lock].concat();
    // SporeAction::MintProxy (item 5) { cluster_id, proxy_id, to }.
    let mint_proxy = [
        5u32.to_le_bytes().to_vec(),
        r2b_table(&[vec![0x61; 32], proxy_args.to_vec(), address]),
    ]
    .concat();
    let action = r2b_table(&[vec![0x12; 32], proxy_hash.to_vec(), r2b_bytes(&mint_proxy)]);
    let message = r2b_table(&[r2b_table(&[action])]);
    let witness = [
        0xff000001u32.to_le_bytes().to_vec(),
        r2b_table(&[vec![0, 0, 0, 0], message]),
    ]
    .concat();
    let hash = pending_tx_hash_hex();
    let mut response = transaction_rpc_response(
        &hash,
        &[(&parent, 0)],
        vec![serde_json::json!({
            "capacity": "0x174876e400",
            "lock": {
                "code_hash": TEST_SECP_LOCK_CODE_HASH,
                "hash_type": "type",
                "args": format!("0x{}", "44".repeat(20)),
            },
            "type": {
                "code_hash": format!("0x{}", hex::encode(&proxy_code)),
                "hash_type": "data1",
                "args": format!("0x{}", hex::encode(proxy_args)),
            },
        })],
        vec![format!("0x{}", "61".repeat(32))],
        "pending",
        None,
    );
    response["result"]["transaction"]["witnesses"] =
        serde_json::json!([format!("0x{}", hex::encode(&witness))]);
    mount_transaction_rpc(&server, response).await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;
    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let action = &json["witnessDetails"][0]["actions"][0];
    assert_eq!(action["schema"], "spore", "{json}");
    assert_eq!(action["name"], "MintProxy", "{json}");
}

/// TX-20: the detail decodes each input and output lock's args for the lock
/// families whose args layout is specified — the same decoder table activity
/// lock calls use: a secp256k1-blake160 pubkey hash, an Omnilock auth with
/// its flags and optional fields — and leaves any other lock's args raw.
#[tokio::test]
async fn detail_decodes_lock_args_of_known_lock_families() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let parent = pending_previous_output_hash_hex();
    mount_transaction_rpc(
        &server,
        funding_transaction_rpc_response("0x174876e800", &format!("0x{}", "33".repeat(20))),
    )
    .await;
    // Omnilock (mainnet): auth flag 0x00 (secp256k1-blake160) + 20-byte
    // content, omnilock flags 0x04 (time lock) + an 8-byte since.
    let omnilock_args = [
        vec![0x00],
        vec![0x55; 20],
        vec![0x04],
        42u64.to_le_bytes().to_vec(),
    ]
    .concat();
    let hash = pending_tx_hash_hex();
    mount_transaction_rpc(
        &server,
        transaction_rpc_response(
            &hash,
            &[(&parent, 0)],
            vec![
                serde_json::json!({
                    "capacity": "0x174876e400",
                    "lock": {
                        "code_hash": "0x9b819793a64463aed77c615d6cb226eea5487ccfc0783043a587254cda2b6f26",
                        "hash_type": "type",
                        "args": format!("0x{}", hex::encode(&omnilock_args)),
                    },
                    "type": null,
                }),
                serde_json::json!({
                    "capacity": "0x0",
                    "lock": {
                        "code_hash": format!("0x{}", "99".repeat(32)),
                        "hash_type": "type",
                        "args": "0x01",
                    },
                    "type": null,
                }),
            ],
            vec!["0x".into(), "0x".into()],
            "pending",
            None,
        ),
    )
    .await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;
    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["inputs"][0]["lockArgsDecoded"],
        serde_json::json!({"lock": "secp256k1_blake160", "pubkeyHash": format!("0x{}", "33".repeat(20))}),
        "{json}"
    );
    assert_eq!(
        json["outputs"][0]["lockArgsDecoded"],
        serde_json::json!({
            "lock": "omnilock",
            "authFlag": "0",
            "authKind": "secp256k1_blake160",
            "authContent": format!("0x{}", "55".repeat(20)),
            "omnilockFlags": "4",
            "since": "42",
        }),
        "{json}"
    );
    assert!(json["outputs"][1]["lockArgsDecoded"].is_null(), "{json}");
}

// ---------------------------------------------------------------------------
// Lane R-B · R-8: lock args read by the layout the scripts registry declares.
// ---------------------------------------------------------------------------

/// JoyID (mainnet, `docs/metadata/scripts/joyid.toml`).
const JOYID_LOCK_CODE_HASH: &str =
    "0xd00c84f0ec8fd441c38bc3f87a371f547190f2fcff88e642bc5bf54b9e318323";
/// Nervape Shadow Lock (mainnet, `docs/metadata/scripts/shadow-lock.toml`).
const SHADOW_LOCK_CODE_HASH: &str =
    "0x6361d4b20d845953d9c9431bbba08905573005a71e2a2432e7e0e7c685666f24";

/// A pending transaction spending the pending fixture's parent into one output
/// per `(code hash, hash type, args)` lock.
async fn lock_args_fixture(locks: &[(&str, &str, Vec<u8>)]) -> (axum::Router, String) {
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let parent = pending_previous_output_hash_hex();
    mount_transaction_rpc(
        &server,
        funding_transaction_rpc_response("0x174876e800", &format!("0x{}", "33".repeat(20))),
    )
    .await;
    let hash = pending_tx_hash_hex();
    let outputs = locks
        .iter()
        .map(|(code_hash, hash_type, args)| {
            serde_json::json!({
                "capacity": "0x0",
                "lock": {
                    "code_hash": code_hash,
                    "hash_type": hash_type,
                    "args": format!("0x{}", hex::encode(args)),
                },
                "type": null,
            })
        })
        .collect::<Vec<_>>();
    let data = vec!["0x".to_string(); outputs.len()];
    mount_transaction_rpc(
        &server,
        transaction_rpc_response(&hash, &[(&parent, 0)], outputs, data, "pending", None),
    )
    .await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    (create_router(config).await, hash)
}

/// R-8 (TX-20): JoyID args (22 B: the 2-byte sub-type, then the 20-byte
/// pubkey hash) and Nervape Shadow Lock args (33 B: one raw prefix byte, then
/// 32 bytes) decode by the field layout their registry entries declare — the
/// same decoder path every other lock family goes through. Every Shadow Lock
/// prefix observed on mainnet (0x00, 0x01, 0x07) decodes; none is fixed.
#[tokio::test]
async fn detail_decodes_joyid_and_shadow_lock_args_by_registry_layout() {
    let joyid = [vec![0x00, 0x01], vec![0xea; 20]].concat();
    let shadow = |prefix: u8| [vec![prefix], vec![0x31; 32]].concat();
    let (app, hash) = lock_args_fixture(&[
        (JOYID_LOCK_CODE_HASH, "type", joyid),
        (SHADOW_LOCK_CODE_HASH, "data1", shadow(0x01)),
        (SHADOW_LOCK_CODE_HASH, "data1", shadow(0x00)),
        (SHADOW_LOCK_CODE_HASH, "data1", shadow(0x07)),
    ])
    .await;
    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["outputs"][0]["lockArgsDecoded"],
        serde_json::json!({
            "lock": "joyid",
            "subType": "0x0001",
            "pubkeyHash": format!("0x{}", "ea".repeat(20)),
        }),
        "{json}"
    );
    for (index, prefix) in [(1, "0x01"), (2, "0x00"), (3, "0x07")] {
        assert_eq!(
            json["outputs"][index]["lockArgsDecoded"],
            serde_json::json!({
                "lock": "shadow-lock",
                "prefix": prefix,
                "hash": format!("0x{}", "31".repeat(32)),
            }),
            "{json}"
        );
    }
    for index in 0..4 {
        assert_eq!(
            json["outputs"][index].get("lockArgsDecodeError"),
            Some(&serde_json::Value::Null),
            "{json}"
        );
    }
}

/// R-8 ruling (2026-10-31): the shape of on-chain lock args is not an
/// indexer invariant, so args that do not fit their registry layout are no
/// 500. The page still answers 200, `lockArgsDecoded` is null and
/// `lockArgsDecodeError` says why — one rule for field layouts and codecs. A
/// lock no registry entry lays out has neither.
#[tokio::test]
async fn detail_states_why_lock_args_do_not_fit_their_registry_layout() {
    let (app, hash) = lock_args_fixture(&[
        // A real mainnet JoyID cell carries 23-byte args.
        (JOYID_LOCK_CODE_HASH, "type", vec![0x00; 23]),
        (SHADOW_LOCK_CODE_HASH, "data1", vec![0x01; 32]),
        (TEST_SECP_LOCK_CODE_HASH, "type", vec![0x33; 21]),
        (
            "0x9999999999999999999999999999999999999999999999999999999999999999",
            "type",
            vec![1],
        ),
    ])
    .await;
    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    for (index, error) in [
        (
            0,
            "JoyID: args are 23 bytes, layout subType(2) + pubkeyHash(20) expects 22",
        ),
        (
            1,
            "Nervape Shadow Lock: args are 32 bytes, layout prefix(1) + hash(32) expects 33",
        ),
        (
            2,
            "Default Lock: args are 21 bytes, layout secp256k1_blake160 expects 20 bytes",
        ),
    ] {
        let output = &json["outputs"][index];
        assert_eq!(
            output.get("lockArgsDecoded"),
            Some(&serde_json::Value::Null),
            "{json}"
        );
        assert_eq!(output["lockArgsDecodeError"], error, "{json}");
    }
    assert_eq!(
        json["outputs"][3].get("lockArgsDecodeError"),
        Some(&serde_json::Value::Null),
        "no registry layout, nothing to explain: {json}"
    );
    assert!(json["outputs"][3]["lockArgsDecoded"].is_null(), "{json}");
}

// ---------------------------------------------------------------------------
// Lane R-B · R-9: an output that is a registry family's code says so (SC-K5).
// ---------------------------------------------------------------------------

/// A family "Fixture Lock" with two registered versions whose code cells are
/// indexed — v1 at block 5, v2 at block 9 — plus a binary the store observed
/// but no registry family claims. Returns the three binaries' bytes.
fn seed_code_cell_family(store: &Arc<CkbadgerStore>) -> [Vec<u8>; 3] {
    let binaries = [
        vec![0x7fu8, b'E', b'L', b'F', 1],
        vec![0x7f, b'E', b'L', b'F', 2],
        vec![0x7f, b'E', b'L', b'F', 3],
    ];
    let hashes: Vec<Vec<u8>> = binaries
        .iter()
        .map(|binary| compute_blake2b_data_hash(binary))
        .collect();
    store
        .put_script_family_direct(
            "fixture-lock",
            &ScriptFamilyInfo {
                family_id: "fixture-lock".into(),
                name: "Fixture Lock".into(),
                versions_count: 2,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_family_name_direct("Fixture Lock", "fixture-lock")
        .unwrap();
    for (index, hash) in hashes.iter().enumerate() {
        store
            .put_script_version(
                hash,
                &ScriptVersionInfo {
                    version_hash: hash.clone(),
                    family_id: (index < 2).then(|| "fixture-lock".to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
        if index < 2 {
            store
                .put_script_version_by_family_direct("fixture-lock", hash)
                .unwrap();
        }
    }
    // Index v2's code cell first in the batch: numbering is by deployment
    // position, not by write or hash order.
    let mut batch = StoreBatch::new(store.as_ref());
    for (block, hash) in [(9i64, &hashes[1]), (5, &hashes[0]), (7, &hashes[2])] {
        let tx = [block as u8; 32];
        batch.put_block_header(
            block,
            &CachedBlockHeader {
                hash: vec![0xb0 + block as u8; 32],
                timestamp: 1_700_000_000_000 + block * 10_000,
                epoch_number: 1,
                epoch_index: 0,
                epoch_length: 1800,
                dao: vec![0; 32],
                transactions_count: 1,
                uncles_count: 0,
                proposals_count: 0,
                compact_target: 0,
                miner_lock_hash: None,
                cycles: None,
                chain_time_ms: 1_700_000_000_000 + block * 10_000,
            },
        );
        batch.put_cell(
            &tx,
            0,
            &LiveCellInfo {
                capacity: 10_000_000_000,
                lock_code_hash: [0x20; 32],
                lock_hash_type: 1,
                lock_args: vec![],
                type_code_hash: None,
                type_hash_type: None,
                type_args: None,
                data_size: 5,
                udt_amount: None,
                data_hash: Some(hash.clone().try_into().unwrap()),
            },
            block,
        );
        batch.put_cell_by_data_hash(
            hash,
            block,
            &tx,
            0,
            ckbadger_store::CodeCellPlace {
                tx_index: 0,
                timestamp_ms: 0,
            },
        );
        batch.put_tx_hash_map(&tx, block, 0);
        batch.put_tx_index(
            block,
            0,
            &TxIndexEntry {
                tx_hash: tx,
                is_cellbase: false,
                timestamp: 1_700_000_000_000 + block * 10_000,
                inputs_count: 1,
                outputs_count: 1,
                fee: 0,
                tx_size: 1,
                cycles: None,
                semantic_tags: 0,
            },
        );
    }
    batch.commit().unwrap();
    binaries
}

/// R-9 (SC-K5): an output whose data is a registry family version's binary
/// carries `codeCell { scriptName, versionHash, version }` — `version` is the
/// binary's place among the family's versions in deployment order (v1 =
/// first deployed). Any other output — plain data, or a binary no registry
/// family claims — has no `codeCell`.
#[tokio::test]
async fn detail_outputs_name_the_script_and_version_a_code_cell_holds() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let binaries = seed_code_cell_family(&store);
    let server = MockServer::start().await;
    let parent = pending_previous_output_hash_hex();
    mount_transaction_rpc(
        &server,
        funding_transaction_rpc_response("0x174876e800", &format!("0x{}", "33".repeat(20))),
    )
    .await;
    let output = || {
        serde_json::json!({
            "capacity": "0x0",
            "lock": {
                "code_hash": TEST_SECP_LOCK_CODE_HASH,
                "hash_type": "type",
                "args": format!("0x{}", "44".repeat(20)),
            },
            "type": null,
        })
    };
    let hash = pending_tx_hash_hex();
    mount_transaction_rpc(
        &server,
        transaction_rpc_response(
            &hash,
            &[(&parent, 0)],
            vec![output(), output(), output(), output()],
            vec![
                format!("0x{}", hex::encode(&binaries[1])),
                format!("0x{}", hex::encode(&binaries[0])),
                format!("0x{}", hex::encode(&binaries[2])),
                "0x0102".to_string(),
            ],
            "pending",
            None,
        ),
    )
    .await;
    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;
    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let code_cell = |index: usize| json["outputs"][index].get("codeCell").cloned();
    assert_eq!(
        code_cell(0),
        Some(serde_json::json!({
            "scriptName": "Fixture Lock",
            "versionHash": format!("0x{}", hex::encode(compute_blake2b_data_hash(&binaries[1]))),
            "version": 2,
        })),
        "{json}"
    );
    assert_eq!(code_cell(1).unwrap()["version"], 1, "{json}");
    assert_eq!(code_cell(2), None, "unregistered binary: {json}");
    assert_eq!(code_cell(3), None, "plain data: {json}");
}

/// R-9 on the committed detail (the store-indexed path): the same one
/// `codeCell` rule as the pending detail.
#[tokio::test]
async fn committed_detail_outputs_name_the_script_and_version_a_code_cell_holds() {
    use ckb_types::bytes::Bytes;
    use ckb_types::core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder};
    use ckb_types::packed;
    use ckb_types::prelude::*;

    let store = test_store();
    seed_genesis_baseline(&store);
    let binaries = seed_code_cell_family(&store);
    let lock = packed::Script::new_builder()
        .code_hash(packed::Byte32::new([0x9b; 32]))
        .hash_type(ckb_types::core::ScriptHashType::Type.into())
        .args(Bytes::from(vec![0x42; 20]).pack())
        .build();
    let output = packed::CellOutput::new_builder()
        .capacity(100_000_000_000u64.pack())
        .lock(lock.clone())
        .build();
    let cellbase = TransactionBuilder::default()
        .input(packed::CellInput::new_cellbase_input(20))
        .witness(
            packed::CellbaseWitness::new_builder()
                .lock(lock)
                .build()
                .as_bytes()
                .pack(),
        )
        .build();
    let deploy = TransactionBuilder::default()
        .output(output)
        .output_data(Bytes::from(binaries[0].clone()).pack())
        .build();
    let block = BlockBuilder::default()
        .number(20u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(cellbase.clone())
        .transaction(deploy.clone())
        .build();
    let block_hash: [u8; 32] = block.hash().unpack();
    let chain = seed_ckb_chain(&[block]);
    let deploy_hash: [u8; 32] = deploy.hash().unpack();
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(20, &detail_fixture_header(block_hash, 1_700_000_500_000));
    batch.put_tx_hash_map(&deploy_hash, 20, 1);
    batch.put_tx_index(
        20,
        1,
        &TxIndexEntry {
            tx_hash: deploy_hash,
            is_cellbase: false,
            timestamp: 1_700_000_500_000,
            inputs_count: 0,
            outputs_count: 1,
            fee: 0,
            tx_size: 100,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.put_cell(
        &deploy_hash,
        0,
        &LiveCellInfo {
            capacity: 100_000_000_000,
            lock_code_hash: [0x9b; 32],
            lock_hash_type: 1,
            lock_args: vec![0x42; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: binaries[0].len() as i32,
            udt_amount: None,
            data_hash: Some(compute_blake2b_data_hash(&binaries[0]).try_into().unwrap()),
        },
        20,
    );
    batch.put_tx_actions(&make_test_tx_actions(
        &[0x77; 32],
        &deploy_hash,
        &block_hash,
        20,
        1,
        0,
        0,
    ));
    batch.commit().unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    ))
    .await;
    let (status, json) = get_json(
        &app,
        &format!("/transactions/0x{}/detail", hex::encode(deploy_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["outputs"][0]["codeCell"],
        serde_json::json!({
            "scriptName": "Fixture Lock",
            "versionHash": format!("0x{}", hex::encode(compute_blake2b_data_hash(&binaries[0]))),
            "version": 1,
        }),
        "{json}"
    );
}

/// A committed transaction whose output 0 is an xUDT-typed cell carrying
/// `data` (mainnet 0xfbe2782f…d3c11c output 11 carries 0 bytes), with the
/// token's indexed row when `token` is set. Lane B (B3).
async fn committed_tx_with_xudt_output(
    data: Vec<u8>,
    token: bool,
) -> (axum::Router, String, TestCkbChain) {
    use ckb_types::{
        core::{BlockBuilder, EpochNumberWithFraction, ScriptHashType, TransactionBuilder},
        packed,
        prelude::*,
    };
    let store = test_store();
    seed_genesis_baseline(&store);
    let server = MockServer::start().await;
    let hash = pending_tx_hash_hex();
    let hash_bytes = hex::decode(hash.strip_prefix("0x").unwrap()).unwrap();
    insert_committed_transaction(&store, &hash_bytes);
    mount_pending_transaction_rpc(&server, &hash, "pending").await;

    let lock = packed::Script::new_builder()
        .code_hash(packed::Byte32::new([0x11; 32]))
        .hash_type(1u8.into())
        .args(ckb_types::bytes::Bytes::from(vec![0; 20]).pack())
        .build();
    let xudt_code_hash: [u8; 32] =
        hex::decode(ckbadger_indexer::parser::udt::XUDT_CODE_HASH_DATA1.trim_start_matches("0x"))
            .unwrap()
            .try_into()
            .unwrap();
    let xudt = packed::Script::new_builder()
        .code_hash(packed::Byte32::new(xudt_code_hash))
        .hash_type(ScriptHashType::Data1.into())
        .args(ckb_types::bytes::Bytes::from(vec![0x08; 32]).pack())
        .build();
    let node_tx = TransactionBuilder::default()
        .input(
            packed::CellInput::new_builder()
                .previous_output(
                    packed::OutPoint::new_builder()
                        .tx_hash(packed::Byte32::new([0xab; 32]))
                        .index(0u32.pack())
                        .build(),
                )
                .build(),
        )
        .output(
            packed::CellOutput::new_builder()
                .capacity(20_000_000_000u64.pack())
                .lock(lock.clone())
                .type_(Some(xudt.clone()).pack())
                .build(),
        )
        .output_data(ckb_types::bytes::Bytes::from(data).pack())
        .build()
        .fake_hash(packed::Byte32::from_slice(&hash_bytes).unwrap());
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(
        &[0xab; 32],
        0,
        &LiveCellInfo {
            capacity: 20_000_001_234,
            lock_code_hash: [0x11; 32],
            lock_hash_type: 1,
            lock_args: vec![0; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        },
        320,
    );
    batch.put_live_cell_marker_by_outpoint(&hash_bytes, 0, 321);
    if token {
        put_token_in_batch_as_indexed(
            &mut batch,
            xudt.calc_script_hash().as_slice(),
            &TokenInfo {
                type_code_hash: xudt_code_hash.to_vec(),
                hash_type: 2,
                type_args: vec![0x08; 32],
                standard: "xudt".into(),
                name: Some("RGB++".into()),
                symbol: Some("RGB++".into()),
                decimals: Some(8),
                max_supply: None,
                first_seen_block: 300,
                icon_url: None,
                description: None,
                transfers_count: 1,
                metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
                chain_metadata: None,
            },
        );
    }
    batch.commit().unwrap();
    let block = BlockBuilder::default()
        .number(321u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1000).pack())
        .transaction(node_tx)
        .build();
    let chain = seed_ckb_chain(&[block]);
    let mut config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    config.ckb_rpc_url = server.uri();
    (create_router(config).await, hash, chain)
}

/// Lane B (B3), regression: mainnet 0xfbe2782f…d3c11c/detail answered 500
/// "building output … output_index=11 display: invalid xudt amount for token
/// 0xb5fd…". An xUDT-typed cell whose data is shorter than an amount is on-chain
/// fact (the indexer, by `UdtParser::parse_amount`, records it with no amount:
/// not a holder, moving no supply). The transaction renders; the output says
/// what it is: a cell of that token type with no readable amount, and why.
#[tokio::test]
async fn transaction_detail_describes_an_xudt_output_without_an_amount() {
    let (app, hash, _chain) = committed_tx_with_xudt_output(Vec::new(), true).await;
    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let display = &json["outputs"][0]["display"];
    assert_eq!(display["kind"], "token", "{display}");
    assert_eq!(display["standard"], "xudt");
    assert_eq!(display["amount"], serde_json::Value::Null);
    assert_eq!(
        display["noAmountReason"],
        "xUDT data is 0 bytes; an amount is its first 16 bytes (u128 LE)"
    );
    assert_eq!(display["symbol"], "RGB++");
    // The type script and the raw data are the output's own fields.
    assert_eq!(
        json["outputs"][0]["type"]["codeHash"],
        ckbadger_indexer::parser::udt::XUDT_CODE_HASH_DATA1
    );
}

/// The indexer writes a token row only from amount-bearing cells, so a type
/// whose cells never carried an amount has none; its no-amount cell is still
/// described, not a "missing indexed token metadata" error.
#[tokio::test]
async fn transaction_detail_describes_a_no_amount_xudt_output_of_an_unindexed_token() {
    let (app, hash, _chain) = committed_tx_with_xudt_output(vec![0x01; 5], false).await;
    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let display = &json["outputs"][0]["display"];
    assert_eq!(display["amount"], serde_json::Value::Null, "{display}");
    assert_eq!(
        display["noAmountReason"],
        "xUDT data is 5 bytes; an amount is its first 16 bytes (u128 LE)"
    );
    assert_eq!(display["symbol"], serde_json::Value::Null);
}

/// An amount-bearing output is read by the same rule: the first 16 bytes,
/// extension bytes after them, and no reason.
#[tokio::test]
async fn transaction_detail_reads_an_xudt_amount_by_the_indexer_rule() {
    let mut data = 100_000_000_000_u128.to_le_bytes().to_vec();
    data.extend_from_slice(&[0xee; 4]);
    let (app, hash, _chain) = committed_tx_with_xudt_output(data, true).await;
    let (status, json) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let display = &json["outputs"][0]["display"];
    assert_eq!(display["amount"], "100000000000", "{display}");
    assert_eq!(display["noAmountReason"], serde_json::Value::Null);
}

/// Review P1-1 / 27: a transaction list page reads its `activities` rows with
/// one multi_get, completed from the entries and block hashes the page
/// already holds — no `tx_index`, `activities` or `block_headers` read per
/// row (the latest page reads no header at all; the class filter one batch
/// of the page's blocks).
#[tokio::test]
async fn transaction_list_pages_read_their_actions_once_per_page() {
    use ckbadger_store::types::TAG_TOKEN;
    let store = test_store();
    let cell = LiveCellInfo {
        capacity: 10_000_000_000,
        lock_code_hash: [0x11; 32],
        lock_hash_type: 1,
        lock_args: vec![0; 20],
        type_code_hash: None,
        type_hash_type: None,
        type_args: None,
        data_size: 0,
        udt_amount: None,
        data_hash: None,
    };
    for block in 20..30i64 {
        let tx = [block as u8; 32];
        seed_committed_activity(&store, &[0x11; 32], &tx, block, 1, 100, TAG_TOKEN);
        let mut batch = StoreBatch::new(store.as_ref());
        batch.put_cell(&tx, 0, &cell, block);
        batch.commit().unwrap();
    }
    let app = create_router(test_config(store.clone())).await;
    for (path, header_reads, index_multi_gets) in [
        ("/transactions?limit=5", 0, 0),
        // The bucket page completes its rows with one tx_index read, whose
        // entries the list serves, and one header batch for its six blocks.
        ("/transactions?activity_type=token&limit=5", 6, 1),
    ] {
        store.reset_read_call_counters();
        let (status, json) = get_json(&app, path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {json}");
        assert_eq!(json["data"].as_array().unwrap().len(), 5, "{path}");
        assert_eq!(
            store.point_reads(ckbadger_store::CF_TX_INDEX),
            0,
            "{path}: no tx_index row read by key"
        );
        assert_eq!(
            store.multi_gets(ckbadger_store::CF_TX_ACTIONS),
            1,
            "{path}: one activities read for the page"
        );
        assert_eq!(
            store.multi_gets(ckbadger_store::CF_TX_INDEX),
            index_multi_gets,
            "{path}: tx_index reads for the page"
        );
        assert_eq!(
            store.point_reads(ckbadger_store::CF_BLOCK_HEADERS),
            header_reads,
            "{path}: header keys read"
        );
    }
}

/// A 500 leaves its cause in the API log, on the request's own line. On
/// mainnet (2026-11-11 08:34:26, `GET /transactions?limit=20`) the log held
/// only `status=500` and tower-http's "response failed": the message existed
/// only in the response body. The fixture is the state that request read: the
/// newest transaction's index row without its output payload.
#[tokio::test]
async fn an_internal_error_logs_its_message_with_the_request() {
    let store = test_store();
    let tx_hash = [0x7E; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    put_test_block_header(&mut batch, 5, &[0x55; 32], 1_700_000_040_000);
    batch.put_tx_hash_map(&tx_hash, 5, 0);
    batch.put_tx_index(
        5,
        0,
        &TxIndexEntry {
            tx_hash,
            is_cellbase: true,
            timestamp: 1_700_000_040_000,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 1,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let logs = LogCapture::start();

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/transactions?limit=20")
                .header("accept-encoding", "gzip")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    // The client still gets the error compressed: the log read it before.
    assert_eq!(response.headers()["content-encoding"], "gzip");

    let message = format!(
        "missing canonical output payload 0x{}:0",
        hex::encode(tx_hash)
    );
    let lines = logs.lines_with(&[
        "path=\"/api/v1/transactions\"",
        "query=\"limit=20\"",
        "status=500",
    ]);
    assert_eq!(lines.len(), 1, "one line per request: {lines:#?}");
    let line = &lines[0];
    assert!(line.contains(" ERROR "), "{line}");
    assert!(line.contains(" failed "), "{line}");
    assert!(line.contains("error_kind=\"internal_error\""), "{line}");
    assert!(line.contains(&format!("error=\"{message}\"")), "{line}");
}

/// Lane "token row and delta order", round 5: the pool route serves a pending
/// transaction's token delta above u128 exactly. A record of the mirror
/// whose one party spends 2 × u128::MAX of a token (the record the mirror
/// builds for two cells of `u128::MAX` spent together,
/// `pool::tests::a_pending_transaction_whose_token_cells_sum_above_u128_has_its_record_in_the_mirror`)
/// is listed by `/transactions/pool` with the party's `delta` and the item's
/// `amount` as exact decimal strings: the route projects a pool record with
/// the projection of a committed row, which reads the wide sum as it is.
#[tokio::test]
async fn the_pool_route_serves_a_pending_token_delta_above_u128_exactly() {
    use ckbadger_api::pool::{Interpretation, PoolStatus};
    use ckbadger_store::types::{ItemDelta, ItemKind, TAG_TOKEN};
    const TWICE_MAX: &str = "680564733841876926926749214863536422910";
    let state = test_app_state(test_config(test_store()));
    let mut record = make_test_pool_record_with(
        &[0x11; 32],
        &[0x21; 32],
        -1000,
        1000,
        PoolStatus::Pending,
        TAG_TOKEN,
        Interpretation::Complete,
    );
    record.actions.as_mut().unwrap().participants[0]
        .item_deltas
        .push(ItemDelta {
            item_id: vec![0x77; 32],
            kind: ItemKind::Token,
            magnitude: TWICE_MAX.parse().expect("a decimal amount"),
            negative: true,
        });
    state
        .pool_mirror
        .publish(healthy_pool_snapshot(vec![record]));
    let (status, body) = get_json(&router_from_state(state), "/transactions/pool").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let activity = &body["data"][0]["activity"];
    assert_eq!(
        (
            activity["participants"][0]["itemDeltas"][0]["delta"].as_str(),
            activity["items"][0]["amount"].as_str(),
            activity["items"][0]["movement"].as_str(),
        ),
        (
            Some(format!("-{TWICE_MAX}").as_str()),
            Some(TWICE_MAX),
            Some("burn")
        ),
        "the pending transaction's token delta and item: {body}"
    );
}

// ---------------------------------------------------------------------------
// Lane A2 (polish 2026-11-26, M1 step 3; finding 1.2): the transaction page
// reads once. `/transactions/{hash}/detail?activity=true` carries the
// transaction's activity, read in the request's own view: exactly what
// `/transactions/{hash}/activity` answers for the hash, and `null` exactly
// where that route answers "not found" (a transaction the store has not
// indexed: in the pool, or committed and awaiting its index). Without the
// parameter the answer is what it always was, with no `activity` key.
// ---------------------------------------------------------------------------

/// GET `path` (relative to `/api/v1`): status and the raw body.
async fn get_body(app: &axum::Router, path: &str) -> (StatusCode, axum::body::Bytes) {
    let request = Request::builder()
        .uri(format!("/api/v1{path}"))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    (
        status,
        response.into_body().collect().await.unwrap().to_bytes(),
    )
}

/// A committed transfer the store has indexed whole: 2,000 CKB of lock A in;
/// 1,500 CKB to lock B, 499.99999 CKB back to A, a fee of 1,000 shannons. Its
/// `activities` row names both parties, whose lock scripts the store knows.
async fn committed_transfer_fixture() -> (axum::Router, String) {
    use ckb_types::bytes::Bytes;
    use ckb_types::core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder};
    use ckb_types::packed;
    use ckb_types::prelude::*;
    use ckbadger_store::types::{LockScriptEntry, ParticipantDelta, ParticipantId, TAG_INPUT};

    let store = test_store();
    seed_genesis_baseline(&store);
    let secp = default_lock_code_hash();
    let (a_args, b_args) = (vec![0xa1u8; 20], vec![0xb2u8; 20]);
    let lock = |args: &[u8]| {
        packed::Script::new_builder()
            .code_hash(packed::Byte32::from_slice(&secp).unwrap())
            .hash_type(ckb_types::core::ScriptHashType::Type.into())
            .args(Bytes::copy_from_slice(args).pack())
            .build()
    };
    let output = |capacity: u64, args: &[u8]| {
        packed::CellOutput::new_builder()
            .capacity(capacity.pack())
            .lock(lock(args))
            .build()
    };
    let prev = packed::OutPoint::new_builder()
        .tx_hash(packed::Byte32::new([0x44; 32]))
        .index(0u32.pack())
        .build();
    let tx = TransactionBuilder::default()
        .input(packed::CellInput::new(prev, 0))
        .output(output(150_000_000_000, &b_args))
        .output(output(49_999_999_000, &a_args))
        .output_data(Bytes::new().pack())
        .output_data(Bytes::new().pack())
        .build();
    let tx_hash: [u8; 32] = tx.hash().unpack();
    let block = BlockBuilder::default()
        .number(7u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(tx)
        .build();
    let block_hash: [u8; 32] = block.hash().unpack();
    let chain = seed_ckb_chain(&[block]);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(7, &detail_fixture_header(block_hash, 1_700_000_000_000));
    batch.put_tx_hash_map(&tx_hash, 7, 0);
    batch.put_tx_index(
        7,
        0,
        &TxIndexEntry {
            tx_hash,
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: 2,
            fee: 1_000,
            tx_size: 300,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.put_cell(
        &[0x44; 32],
        0,
        &LiveCellInfo {
            capacity: 200_000_000_000,
            lock_code_hash: secp.clone().try_into().unwrap(),
            lock_hash_type: 1,
            lock_args: a_args.clone(),
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        },
        5,
    );
    for output in 0..2 {
        batch.put_live_cell_marker_by_outpoint(&tx_hash, output, 7);
    }
    let mut participants = Vec::new();
    for (args, ckb_delta, tags) in [
        (&a_args, -150_000_001_000i128, TAG_INPUT),
        (&b_args, 150_000_000_000, 0),
    ] {
        let lock_hash = compute_script_hash(&secp, 1, args);
        batch.put_lock_script(
            &lock_hash,
            &LockScriptEntry {
                code_hash: secp.clone(),
                hash_type: 1,
                args: args.clone(),
            },
        );
        participants.push(ParticipantDelta {
            id: ParticipantId::lock(&lock_hash).unwrap(),
            ckb_delta,
            used_delta: 0,
            item_deltas: vec![],
            tags,
            roles: 0,
        });
    }
    batch.put_tx_actions(&TxActions {
        tx_hash: tx_hash.to_vec(),
        block_hash: block_hash.to_vec(),
        block_number: 7,
        tx_index: 0,
        timestamp: 1_700_000_000_000,
        is_cellbase: false,
        protocol_actions: vec![],
        type_calls: vec![],
        lock_calls: vec![],
        recognized_type_codes: vec![],
        participants,
    });
    batch.commit().unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    ))
    .await;
    (app, format!("0x{}", hex::encode(tx_hash)))
}

/// What `?activity=true` must carry for `hash`: the activity route's 200
/// answer, which it carries verbatim.
async fn assert_detail_carries_the_activity_route_answer(app: &axum::Router, hash: &str) {
    let (status, activity) = get_json(app, &format!("/transactions/{hash}/activity")).await;
    assert_eq!(status, StatusCode::OK, "{activity}");
    assert!(
        activity.is_object(),
        "the route answers an activity: {activity}"
    );
    let (status, detail) =
        get_json(app, &format!("/transactions/{hash}/detail?activity=true")).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["hash"], hash, "{detail}");
    assert_eq!(detail["activity"], activity, "{detail}");
}

#[tokio::test]
async fn detail_asked_for_its_activity_carries_a_committed_transfer_s_activity() {
    let (app, hash) = committed_transfer_fixture().await;
    assert_detail_carries_the_activity_route_answer(&app, &hash).await;
    // what it is: the transfer's two parties, every one drawn
    let (_, detail) = get_json(&app, &format!("/transactions/{hash}/detail?activity=true")).await;
    let parties: Vec<(&str, bool)> = detail["activity"]["participants"]
        .as_array()
        .expect("participants")
        .iter()
        .map(|p| (p["ckbDelta"].as_str().unwrap(), p["address"].is_string()))
        .collect();
    assert_eq!(
        parties,
        vec![("-150000001000", true), ("150000000000", true)],
        "{detail}"
    );
}

#[tokio::test]
async fn detail_asked_for_its_activity_carries_a_cellbase_s_activity() {
    let (app, cellbase, plain) = cellbase_pays_fixture().await;
    let hash = format!("0x{}", hex::encode(cellbase));
    assert_detail_carries_the_activity_route_answer(&app, &hash).await;
    let (_, detail) = get_json(&app, &format!("/transactions/{hash}/detail?activity=true")).await;
    assert_eq!(detail["isCellbase"], true, "{detail}");
    assert_eq!(detail["activity"]["isCellbase"], true, "{detail}");
    // the block's other, plain transaction too
    assert_detail_carries_the_activity_route_answer(&app, &format!("0x{}", hex::encode(plain)))
        .await;
}

#[tokio::test]
async fn detail_asked_for_its_activity_carries_null_for_a_transaction_not_indexed_yet() {
    for status_of_the_node in ["pending", "committed"] {
        let store = test_store();
        seed_genesis_baseline(&store);
        let server = MockServer::start().await;
        let hash = pending_tx_hash_hex();
        let mut response = pending_transaction_rpc_response(&hash, status_of_the_node);
        if status_of_the_node == "committed" {
            response["result"]["tx_status"]["block_number"] = serde_json::json!("0x1092");
            response["result"]["tx_status"]["block_hash"] =
                serde_json::json!(format!("0x{}", "33".repeat(32)));
        }
        mount_transaction_rpc(&server, response).await;
        mount_transaction_rpc(
            &server,
            funding_transaction_rpc_response("0x174876e974", &format!("0x{}", "33".repeat(20))),
        )
        .await;
        let mut config = test_config(store);
        config.ckb_rpc_url = server.uri();
        let app = create_router(config).await;

        // the activity route answers "not found" for it ...
        let (status, body) = get_json(&app, &format!("/transactions/{hash}/activity")).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "{status_of_the_node}: {body}"
        );
        // ... and the detail asked for its activity carries null, plainly
        let (status, detail) =
            get_json(&app, &format!("/transactions/{hash}/detail?activity=true")).await;
        assert_eq!(status, StatusCode::OK, "{status_of_the_node}: {detail}");
        assert!(
            detail["poolStatus"].is_string(),
            "{status_of_the_node}: {detail}"
        );
        let object = detail.as_object().unwrap();
        assert!(
            object.contains_key("activity") && object["activity"].is_null(),
            "{status_of_the_node}: activity is present and null: {detail}"
        );
        // without the parameter the key is absent, the rest the same
        let (status, plain) = get_json(&app, &format!("/transactions/{hash}/detail")).await;
        assert_eq!(status, StatusCode::OK, "{status_of_the_node}: {plain}");
        assert!(
            plain.get("activity").is_none(),
            "{status_of_the_node}: {plain}"
        );
        let mut asked = detail.clone();
        asked.as_object_mut().unwrap().remove("activity");
        assert_eq!(asked, plain, "{status_of_the_node}");
    }
}

#[tokio::test]
async fn detail_not_asked_for_its_activity_answers_as_before() {
    let (app, hash) = committed_transfer_fixture().await;
    let (status, plain) = get_body(&app, &format!("/transactions/{hash}/detail")).await;
    assert_eq!(status, StatusCode::OK);
    let plain: serde_json::Value = serde_json::from_slice(&plain).unwrap();
    assert!(plain.get("activity").is_none(), "{plain}");
    // the parameter adds the one key and changes nothing else
    let (status, mut asked) =
        get_json(&app, &format!("/transactions/{hash}/detail?activity=true")).await;
    assert_eq!(status, StatusCode::OK, "{asked}");
    assert!(asked["activity"].is_object(), "{asked}");
    asked.as_object_mut().unwrap().remove("activity");
    assert_eq!(asked, plain);
}

#[tokio::test]
async fn detail_refuses_an_unknown_value_of_its_activity_parameter() {
    let (app, hash) = committed_transfer_fixture().await;
    for value in ["yes", "1", "false", "TRUE", ""] {
        let (status, body) = get_json(
            &app,
            &format!("/transactions/{hash}/detail?activity={value}"),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "activity={value}: {body}");
        assert_eq!(body["error"], "bad_request", "activity={value}: {body}");
        assert!(
            body["message"].as_str().unwrap().contains("activity"),
            "activity={value}: {body}"
        );
    }
}
