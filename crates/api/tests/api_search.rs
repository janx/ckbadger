use crate::common::*;

/// A valid mainnet address that no fixture seeds. Used to assert what search
/// answers for an address the chain has never seen.
const UNUSED_ADDRESS: &str =
    "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqdnnw7qkdnnclfkg59uzn8umtfd2kwxceqxwquc4";

#[tokio::test]
async fn test_search_empty_db() {
    let store = test_store();
    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/search?q=0x1234")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_search_hash_without_0x_returns_ambiguous_block_and_transaction() {
    let store = test_store();
    let hash = vec![0xaa; 32];

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        123,
        &CachedBlockHeader {
            hash: hash.clone(),
            timestamp: 1_700_000_000_000,
            epoch_number: 1,
            epoch_index: 0,
            epoch_length: 1000,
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
    batch.put_tx_hash_map(&hash, 123, 0);
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!("/api/v1/search?q={}", hex::encode(&hash)))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        json["normalizedQuery"],
        serde_json::Value::from(format!("0x{}", hex::encode(&hash)))
    );
    assert_eq!(json["ambiguous"], serde_json::Value::from(true));
    let result_types: Vec<_> = json["results"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["resultType"].as_str())
        .collect();
    assert!(result_types.contains(&"block"));
    assert!(result_types.contains(&"transaction"));

    // the block's number is a field of its own, never digits in the label: the reader's format
    // writes it (`Block #123`, `Transaction in Block #123`)
    let row = |kind: &str| {
        json["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["resultType"] == kind)
            .unwrap()
            .clone()
    };
    assert_eq!(row("block")["label"], "Block");
    assert_eq!(row("block")["blockNumber"], 123);
    assert_eq!(row("transaction")["label"], "Transaction in Block");
    assert_eq!(row("transaction")["blockNumber"], 123);
}

#[tokio::test]
async fn test_search_pending_transaction_hash_returns_transaction_result() {
    let store = test_store();
    let server = MockServer::start().await;
    let hash = pending_tx_hash_hex();
    mount_pending_transaction_rpc(&server, &hash, "pending").await;

    let mut config = test_config(store);
    config.ckb_rpc_url = server.uri();
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!("/api/v1/search?q={hash}"))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let results = json["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["resultType"], "transaction");
    assert_eq!(results[0]["id"], hash);
    assert_eq!(results[0]["url"], format!("/tx/{hash}"));
    assert_eq!(results[0]["label"], "Pending Transaction");
    assert_eq!(results[0]["matchKind"], "exact_hash");
    assert_eq!(json["ambiguous"], false);
}

#[tokio::test]
async fn test_search_name_matches_script_token_and_cluster_assets() {
    let store = test_store();

    let script_hash = vec![0x31; 32];
    let token_hash = vec![0x32; 32];
    let popular_token_hash = vec![0x34; 32];
    let cluster_id = vec![0x33; 32];
    let popular_cluster_id = vec![0x35; 32];

    // a family as label import leaves it: its row (one version) and its named version; the name
    // search answers the family once (last round, Q1)
    store
        .put_script_version(
            &script_hash,
            &ScriptVersionInfo {
                version_hash: script_hash.clone(),
                name: Some("Alpha Lock".to_string()),
                family_id: Some("alpha-lock".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_family_direct(
            "alpha-lock",
            &ckbadger_store::types::ScriptFamilyInfo {
                family_id: "alpha-lock".to_string(),
                name: "Alpha Lock".to_string(),
                versions_count: 1,
                ..Default::default()
            },
        )
        .unwrap();

    put_token_as_indexed(
        &store,
        &token_hash,
        &TokenInfo {
            type_code_hash: vec![0x44; 32],
            hash_type: 1,
            type_args: vec![0x55; 32],
            standard: "xudt".to_string(),
            name: Some("Alpha Token".to_string()),
            symbol: Some("ALPHA".to_string()),
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 0,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        },
    )
    .unwrap();
    put_token_as_indexed(
        &store,
        &popular_token_hash,
        &TokenInfo {
            type_code_hash: vec![0x45; 32],
            hash_type: 1,
            type_args: vec![0x56; 32],
            standard: "xudt".to_string(),
            name: Some("Alpha Popular Token".to_string()),
            symbol: Some("ALPHA2".to_string()),
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 0,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        },
    )
    .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_token_holder(&token_hash, &[0x61; 32], 100u128);
    batch.put_token_holder(&popular_token_hash, &[0x62; 32], 100u128);
    batch.put_token_holder(&popular_token_hash, &[0x63; 32], 100u128);
    batch.put_cluster_aggregate(
        &cluster_id,
        &ClusterAggregate {
            name: Some("Alpha Cluster".to_string()),
            description: None,
            total_count: 10,
            live_count: 8,
            owner_count: 2,
            owned_capacity: 800_000_000_000,
            owned_knowledge: 80_000_000_000,
            ..Default::default()
        },
    );
    batch.put_cluster_aggregate(
        &popular_cluster_id,
        &ClusterAggregate {
            name: Some("Alpha Popular Cluster".to_string()),
            description: None,
            total_count: 20,
            live_count: 16,
            owner_count: 4,
            owned_capacity: 1_600_000_000_000,
            owned_knowledge: 160_000_000_000,
            ..Default::default()
        },
    );
    batch.commit().unwrap();
    // Ten and twenty synthetic mints, followed by two and four melts. The
    // daily history sums to the eight and sixteen live spores in each agg.
    for (id, minted, melted) in [(&cluster_id, 10i128, 2i128), (&popular_cluster_id, 20, 4)] {
        store
            .put_cluster_daily_delta(
                id,
                20240115,
                &ClusterDailyDelta {
                    owned_capacity_delta: minted * 100_000_000_000,
                    owned_knowledge_delta: minted * 10_000_000_000,
                },
            )
            .unwrap();
        store
            .put_cluster_daily_delta(
                id,
                20240116,
                &ClusterDailyDelta {
                    owned_capacity_delta: -(melted * 100_000_000_000),
                    owned_knowledge_delta: -(melted * 10_000_000_000),
                },
            )
            .unwrap();
    }

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/search?q=alpha")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let rows = json["results"].as_array().unwrap();
    let expected_script_url = "/scripts/Alpha%20Lock".to_string();
    let expected_token_url = format!("/tokens/0x{}", hex::encode(&token_hash));
    let expected_cluster_url = format!("/clusters/0x{}", hex::encode(&cluster_id));
    let expected_token_order = [
        format!("0x{}", hex::encode(&popular_token_hash)),
        format!("0x{}", hex::encode(&token_hash)),
    ];
    let expected_cluster_order = [
        format!("0x{}", hex::encode(&popular_cluster_id)),
        format!("0x{}", hex::encode(&cluster_id)),
    ];

    assert!(rows.iter().any(|row| {
        row["resultType"].as_str() == Some("script")
            && row["url"].as_str() == Some(expected_script_url.as_str())
    }));
    assert!(rows.iter().any(|row| {
        row["resultType"].as_str() == Some("token")
            && row["url"].as_str() == Some(expected_token_url.as_str())
    }));
    assert!(rows.iter().any(|row| {
        row["resultType"].as_str() == Some("cluster")
            && row["url"].as_str() == Some(expected_cluster_url.as_str())
    }));

    let token_order: Vec<_> = rows
        .iter()
        .filter(|row| row["resultType"] == "token")
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(token_order, expected_token_order);

    let cluster_order: Vec<_> = rows
        .iter()
        .filter(|row| row["resultType"] == "cluster")
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(cluster_order, expected_cluster_order);
    // a cluster's fact is its holders (its owners), which orders the clusters of a name
    let cluster_facts: Vec<_> = rows
        .iter()
        .filter(|row| row["resultType"] == "cluster")
        .map(|row| row["fact"].clone())
        .collect();
    assert_eq!(
        cluster_facts,
        vec![
            serde_json::json!({ "kind": "holders", "count": 4 }),
            serde_json::json!({ "kind": "holders", "count": 2 }),
        ]
    );
}

#[tokio::test]
async fn test_search_exact_spore_hash_states_its_collection_and_number() {
    // A spore cell carries no name of its own (ObjectEntry.name is always None for
    // spores). Re-pinned on purpose (lane D6's fix round, READ-D6 D2): the route states
    // what names it, its collection's name and the number its content states (none for a
    // content that is no DOB, which is not read), and builds no label: the page writes the
    // name by its one writer, as the object's own page does (it read
    // "Cosmic Repository#0xa6a6...a6a6", a "#" before an id).
    let store = test_store();
    let cluster_id = [0xc1u8; 32];
    let spore_id = [0xa6u8; 32];

    store
        .put_spore_direct(
            &cluster_id,
            &ObjectEntry {
                unread: None,
                standard: ObjectStandard::SporeCluster,
                collection_id: None,
                token_id: None,
                owner_lock_hash: Some(vec![0x11; 32]),
                name: Some("Cosmic Repository".to_string()),
                description: None,
                is_live: true,
                created_at_block: 1,
                created_at_tx: vec![0x22; 32],
                extra: ObjectExtra::SporeCluster,
            },
        )
        .unwrap();

    store
        .put_spore_direct(
            &spore_id,
            &ObjectEntry {
                unread: None,
                standard: ObjectStandard::Spore,
                collection_id: Some(cluster_id.to_vec()),
                token_id: None,
                owner_lock_hash: Some(vec![0x33; 32]),
                name: None,
                description: None,
                is_live: true,
                created_at_block: 2,
                created_at_tx: vec![0x44; 32],
                extra: ObjectExtra::Spore {
                    content_type: "image/png".to_string(),
                    content_length: 3623,
                    media_profile: SporeMediaProfile::default(),
                },
            },
        )
        .unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let spore_id_hex = format!("0x{}", hex::encode(spore_id));
    let request = Request::builder()
        .uri(format!("/api/v1/search?q={}", spore_id_hex))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let rows = json["results"].as_array().unwrap();

    let spore_row = rows
        .iter()
        .find(|row| row["resultType"].as_str() == Some("spore"))
        .expect("expected a spore search result");

    assert!(spore_row.get("label").is_none(), "{spore_row}");
    assert_eq!(
        spore_row["spore"],
        serde_json::json!({ "collectionName": "Cosmic Repository", "number": null }),
        "{spore_row}"
    );
    assert_eq!(spore_row["id"], spore_id_hex);
    assert_eq!(spore_row["url"], format!("/objects/{spore_id_hex}"));
}

/// Lane D6's fix round (READ-D6 D2): a Spore found by a stored name is named as the
/// exact-hash hit is, by what its collection and its content state, never by a label
/// built in the route (it wrote "Spore {name}"). No writer stores a Spore's name today
/// (every Spore row's `name` is None), so the row here is put directly.
#[tokio::test]
async fn test_search_spore_name_match_states_its_names_not_a_label() {
    let store = test_store();
    let cluster_id = [0xc2u8; 32];
    let spore_id = [0xa7u8; 32];
    store
        .put_spore_direct(
            &cluster_id,
            &ObjectEntry {
                unread: None,
                standard: ObjectStandard::SporeCluster,
                collection_id: None,
                token_id: None,
                owner_lock_hash: Some(vec![0x11; 32]),
                name: Some("Cosmic Repository".to_string()),
                description: None,
                is_live: true,
                created_at_block: 1,
                created_at_tx: vec![0x22; 32],
                extra: ObjectExtra::SporeCluster,
            },
        )
        .unwrap();
    store
        .put_spore_direct(
            &spore_id,
            &ObjectEntry {
                unread: None,
                standard: ObjectStandard::Spore,
                collection_id: Some(cluster_id.to_vec()),
                token_id: None,
                owner_lock_hash: Some(vec![0x33; 32]),
                name: Some("Tiny Lantern".to_string()),
                description: None,
                is_live: true,
                created_at_block: 2,
                created_at_tx: vec![0x44; 32],
                extra: ObjectExtra::Spore {
                    content_type: "image/png".to_string(),
                    content_length: 3623,
                    media_profile: SporeMediaProfile::default(),
                },
            },
        )
        .unwrap();
    let app = create_router(test_config(store)).await;
    let request = Request::builder()
        .uri("/api/v1/search?q=lantern")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let spore_row = json["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["resultType"] == "spore")
        .unwrap_or_else(|| panic!("no spore result: {json}"));
    assert!(spore_row.get("label").is_none(), "{spore_row}");
    assert_eq!(
        spore_row["spore"],
        serde_json::json!({ "collectionName": "Cosmic Repository", "number": null }),
        "{spore_row}"
    );
    assert_eq!(spore_row["matchKind"], "name_contains");
}

#[tokio::test]
async fn test_search_cell_prefix_supports_colon_and_hex_output_index() {
    let store = test_store();
    let tx_hash = vec![0xab; 32];

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(
        &tx_hash,
        1,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![0x33; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        },
        123,
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!(
            "/api/v1/search?q=cell:{}:0x1",
            hex::encode(&tx_hash)
        ))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        json["normalizedQuery"],
        serde_json::Value::from(format!("0x{}-1", hex::encode(&tx_hash)))
    );
    assert_eq!(json["results"][0]["resultType"], "cell");
    assert_eq!(
        json["results"][0]["id"],
        serde_json::Value::from(format!("0x{}-1", hex::encode(&tx_hash)))
    );
    assert_eq!(json["results"][0]["label"], "Live cell");
    assert_eq!(
        json["results"][0]["fact"],
        serde_json::json!({ "kind": "capacity", "shannons": "10000000000" })
    );
}

#[tokio::test]
async fn test_search_exact_script_hash_uses_reference_version_resolution() {
    let store = test_store();
    let reference_hash = vec![0x93; 32];

    let mut batch = StoreBatch::new(store.as_ref());
    // Re-pinned (lane I6B): the version is of a family, as every named version
    // is (a version's name is its family's, `utils::version_words`; the row
    // held a name with no family, a state no writer makes).
    batch.put_script_family(
        "searchable",
        &ScriptFamilyInfo {
            family_id: "searchable".into(),
            name: "SearchableScript".into(),
            versions_count: 1,
            ..Default::default()
        },
    );
    batch.put_script_version(
        &reference_hash,
        &ScriptVersionInfo {
            version_hash: reference_hash.clone(),
            family_id: Some("searchable".to_string()),
            name: Some("SearchableScript".to_string()),
            lock_cells_count: 1,
            lock_live_cells_count: 1,
            ..Default::default()
        },
    );
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let reference_hash_hex = format!("0x{}", hex::encode(&reference_hash));
    let request = Request::builder()
        .uri(format!("/api/v1/search?q={}", reference_hash_hex))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let script_result = json["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["resultType"] == "script")
        .expect("script result");
    assert_eq!(
        script_result["url"],
        format!("/script/{}", reference_hash_hex)
    );
    assert_eq!(script_result["label"], "Script SearchableScript");
}

/// Every decodable CKB address resolves to a page, so searching one always
/// finds it — including the seconds before a transaction reaches the local
/// node's pool, and including an address that has never been used.
#[tokio::test]
async fn test_search_valid_address_with_no_presence_returns_one_address_result() {
    let store = test_store();
    let config = test_config(store);
    let app = create_router(config).await;

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/search?q={UNUSED_ADDRESS}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let results = json["results"].as_array().unwrap();
    assert_eq!(
        results.len(),
        1,
        "a valid address must yield exactly one result so the search bar navigates: {json:?}"
    );
    assert_eq!(results[0]["resultType"], "address");
    // nothing knows it: the label says so in the route's old words, and the row carries no
    // number (a `0 transactions` read like a count that failed)
    assert_eq!(results[0]["label"], "Address (no on-chain activity)");
    assert!(results[0]["fact"].is_null(), "{json}");
    assert_eq!(results[0]["url"], format!("/address/{UNUSED_ADDRESS}"));
}

/// An address whose only transaction is still in the node's pool is found, and
/// says so.
#[tokio::test]
async fn test_search_pool_only_address_is_labelled_pending() {
    let store = test_store();
    let config = test_config(store);
    let state = test_app_state(config);
    let lock_hash = ckbadger_api::utils::address::address_to_lock_script_hash(UNUSED_ADDRESS)
        .expect("fixture address decodes");
    state
        .pool_mirror
        .publish(healthy_pool_snapshot(vec![make_test_pool_record(
            &[0x01; 32],
            &lock_hash,
            10_000_000_000,
            1_700_000_000_000,
            ckbadger_api::pool::PoolStatus::Pending,
        )]));
    let app = create_router_with_state(state).await;

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/search?q={UNUSED_ADDRESS}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let results = json["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["label"], "Address");
    assert_eq!(
        results[0]["fact"],
        serde_json::json!({ "kind": "pendingTransactions", "count": 1 })
    );
}

/// An address the chain knows says its transactions, the figure its page states. The row once
/// said `Address (3441770 cells)`: the cells the address ever owned, live and spent, which no page
/// states (its page: 1,827 live cells, 3,441,770 transactions).
#[tokio::test]
async fn test_search_on_chain_address_reports_its_transactions() {
    let store = test_store();
    let lock_hash = ckbadger_api::utils::address::address_to_lock_script_hash(UNUSED_ADDRESS)
        .expect("fixture address decodes");
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_addr_balance(
        &lock_hash,
        &ckbadger_store::types::AddressBalance {
            balance: 10_000_000_000,
            used_capacity: 6_100_000_000,
            live_cells_count: 2,
            total_cells_count: 3,
            txs_count: 5,
            cellbase_txs_count: 0,
            first_seen_block: 1,
            first_seen_tx_idx: 0,
            last_activity_block: 9,
            last_activity_tx_idx: 0,
        },
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/search?q={UNUSED_ADDRESS}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let results = json["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["label"], "Address");
    assert_eq!(
        results[0]["fact"],
        serde_json::json!({ "kind": "transactions", "count": 5 })
    );
}

/// The result URL is the canonical encoding for the serving network, not the
/// text the user typed — the same `script_to_address` path `GET /addresses/{addr}`
/// answers with, so the search hit and the page agree on the address's identity.
#[tokio::test]
async fn test_search_address_result_url_is_the_canonical_encoding() {
    let store = test_store();
    let config = test_config(store);
    let app = create_router(config).await;

    let shouted = UNUSED_ADDRESS.to_uppercase();
    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/search?q={shouted}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let results = json["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(
        results[0]["url"],
        format!("/address/{UNUSED_ADDRESS}"),
        "an uppercase input must canonicalize to the lowercase bech32m the page uses"
    );
}

/// Lane "address without a length limit": RFC 0021 removes Bech32m's length
/// limit, so the search takes an address past the `bech32` crate's
/// 1,023-character code length and finds its page, canonical; a full address
/// of that length under the legacy checksum is refused with the checksum
/// named, as a short one is.
#[tokio::test]
async fn test_search_takes_an_address_past_the_bech32_code_length() {
    let store = test_store();
    let app = create_router(test_config(store)).await;

    for query in [
        LONG_ARGS_LOCK_ADDRESS.to_string(),
        LONG_ARGS_LOCK_ADDRESS.to_uppercase(),
    ] {
        let (status, json) = get_json(&app, &format!("/search?q={query}")).await;
        assert_eq!(status, StatusCode::OK, "{json}");
        let results = json["results"].as_array().unwrap();
        assert_eq!(results.len(), 1, "{json}");
        assert_eq!(results[0]["resultType"], "address");
        assert_eq!(results[0]["id"], LONG_ARGS_LOCK_ADDRESS);
        assert_eq!(
            results[0]["url"],
            format!("/address/{LONG_ARGS_LOCK_ADDRESS}")
        );
    }

    let (status, json) = get_json(&app, &format!("/search?q={LONG_ARGS_LEGACY_BECH32}")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    let message = json["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("require the bech32m checksum, found legacy bech32"),
        "got: {message}"
    );
}

/// A `.cell` name hashes straight to its id, so an existing name is an exact
/// hit and a name that was never registered is simply not a result.
#[tokio::test]
async fn test_search_dotcell_name_hashes_to_direct_hit() {
    let store = test_store();
    let support_id: [u8; 20] = hex::decode("62d71147ac82b83c8531126cacb0d2f072bfd94a")
        .unwrap()
        .try_into()
        .unwrap();
    {
        let mut batch = StoreBatch::new(store.as_ref());
        batch.put_identity(
            &support_id,
            &IdentityEntry {
                unread: None,
                standard: IdentityStandard::DotCell,
                owner_lock_hash: None,
                name: Some("support.cell".to_string()),
                is_live: true,
                created_at_block: 20_518_306,
                created_at_tx: vec![0xD1; 32],
                extra: IdentityExtra::DotCell {
                    label: "support".to_string(),
                    namespace_args: [0xb4; 20],
                    first_byte: 3,
                    expired_at: 1_821_507_678,
                    owner: ckbadger_store::types::ParticipantId::LockPrefix([0x57; 20]),
                    manager: ckbadger_store::types::ParticipantId::LockPrefix([0x57; 20]),
                    next_id: [0x65; 20],
                    records_hash: [0x72; 32],
                    records: Vec::new(),
                    parent_id: None,
                },
            },
        );
        batch.commit().unwrap();
    }

    let config = test_config(store);
    let app = create_router(config).await;

    for query in ["support.cell", "support"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/search?q={query}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let hit = json["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["resultType"] == "identity")
            .unwrap_or_else(|| panic!("no identity hit for {query}: {json}"));
        assert_eq!(hit["label"], "support.cell");
        assert_eq!(
            hit["url"],
            "/identities/dotcell/0x62d71147ac82b83c8531126cacb0d2f072bfd94a"
        );
        assert_eq!(hit["matchKind"], "exact");
    }

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/search?q=neverregistered")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        !json["results"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["resultType"] == "identity"),
        "a name nobody registered is not a hit: {json}"
    );
}

/// A `.cell` collection name hit links to the collection's own page — the same
/// `/identities/{slug}` route every identity standard's hit uses — not to the
/// `/objects/{id}` namespace that cannot address a sentinel.
#[tokio::test]
async fn dotcell_collection_hit_links_to_the_identities_route() {
    let store = test_store();
    {
        let mut batch = StoreBatch::new(store.as_ref());
        batch.put_identity_collection_aggregate(
            &ckbadger_store::types::DOTCELL_SENTINEL_COLLECTION,
            &IdentityCollectionAggregate {
                unread_count: 0,
                standard: IdentityStandard::DotCell,
                name: Some(".cell".to_string()),
                total_count: 3,
                live_count: 3,
                holders_count: 2,
                activities_count: 3,
            },
        );
        batch.commit().unwrap();
        // Three live names minted on one day. The indexer persists identity
        // collection capacity history in OBJECT_DAILY.
        store
            .put_mnft_daily_delta(
                &ckbadger_store::types::DOTCELL_SENTINEL_COLLECTION,
                20240115,
                &MnftDailyDelta {
                    owned_capacity_delta: 300_000_000_000,
                    owned_knowledge_delta: 30_000_000_000,
                },
            )
            .unwrap();
    }
    let config = test_config(store);
    let app = create_router(config).await;

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/search?q=.cell")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let hit = json["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["resultType"] == "object")
        .unwrap_or_else(|| panic!("no collection hit: {json}"));
    assert_eq!(
        hit["id"],
        format!(
            "0x{}",
            hex::encode(ckbadger_store::types::DOTCELL_SENTINEL_COLLECTION)
        )
    );
    assert_eq!(hit["url"], "/identities/dotcell");
    assert_eq!(
        hit["fact"],
        serde_json::json!({ "kind": "holders", "count": 2 })
    );
}

/// A bare 32-byte lock hash known only to the tx pool is an address hit
/// labelled by its pending count — the same presence rule the typed-address
/// branch uses (`address_presence`), not a second copy of it.
#[tokio::test]
async fn pool_only_lock_hash_is_an_address_hit_through_the_shared_presence_rule() {
    let store = test_store();
    let config = test_config(store);
    let state = test_app_state(config);
    let lock_hash = [0x6d; 32];
    state
        .pool_mirror
        .publish(healthy_pool_snapshot(vec![make_test_pool_record(
            &[0x02; 32],
            &lock_hash,
            10_000_000_000,
            1_700_000_000_000,
            ckbadger_api::pool::PoolStatus::Pending,
        )]));
    let app = create_router_with_state(state).await;

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/search?q=address:0x{}",
                    hex::encode(lock_hash)
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let hit = json["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["resultType"] == "address")
        .unwrap_or_else(|| panic!("no address hit: {json}"));
    assert_eq!(hit["label"], "Address");
    assert_eq!(
        hit["fact"],
        serde_json::json!({ "kind": "pendingTransactions", "count": 1 })
    );
    assert_eq!(hit["url"], format!("/address/0x{}", hex::encode(lock_hash)));
}

/// `21523.bit`'s account id on mainnet: `blake2b("21523.bit")[..20]` (CKB's personalization), the
/// key of its identity row, read from the mainnet store on 2026-11-27, where the account is not
/// live (its page answers all the same).
const DOTBIT_21523_ID: &str = "0x0000006c18b43833ffdfbdd5aba20c28c9affdc6";
/// `metastrike.bit`'s, which its live mainnet AccountCell states at `data[32..52]` (the parser's
/// fixture `MAINNET_ACCOUNT_CELL_ID`).
const DOTBIT_METASTRIKE_ID: &str = "0x1e957e9874ee9607d3e04641a55759a1661d0d18";

/// A `.bit` account's identity row as the indexer leaves it, keyed by its account id.
fn put_dotbit_account(store: &CkbadgerStore, id_hex: &str, name: &str, is_live: bool) {
    let id = hex::decode(id_hex.trim_start_matches("0x")).unwrap();
    let mut batch = StoreBatch::new(store);
    batch.put_identity(
        &id,
        &IdentityEntry {
            unread: None,
            standard: IdentityStandard::DotBit,
            owner_lock_hash: None,
            name: Some(name.to_string()),
            is_live,
            created_at_block: 8_864_628,
            created_at_tx: vec![0xB1; 32],
            extra: IdentityExtra::DotBit {
                expired_at: Some(1_703_943_088),
                registered_at: Some(1_672_407_088),
                status: Some(0),
            },
        },
    );
    batch.commit().unwrap();
}

/// The identity rows a search for `query` answers.
async fn identity_hits(app: &axum::Router, query: &str) -> Vec<serde_json::Value> {
    // a space is the one character of these queries a URI does not take as it is
    let encoded = query.replace(' ', "%20");
    let (status, json) = get_json(app, &format!("/search?q={encoded}")).await;
    assert_eq!(status, StatusCode::OK, "{query}: {json}");
    json["results"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["resultType"] == "identity")
        .cloned()
        .collect()
}

/// A `.bit` name hashes to its account id by the parser's own function, so a registered name is
/// one point lookup, as a `.cell` name is (review 2026-11-26, 5.2: `21523.bit` and `888899.bit`
/// returned nothing). The hit opens the identity page: the page's read of the item by the hit's id
/// answers, for an account no longer live too (`21523.bit` on mainnet).
#[tokio::test]
async fn test_search_dotbit_name_hashes_to_its_account_and_opens_its_page() {
    let store = test_store();
    put_dotbit_account(&store, DOTBIT_21523_ID, "21523.bit", false);
    put_dotbit_account(&store, DOTBIT_METASTRIKE_ID, "metastrike.bit", true);
    seed_creating_headers(&store);
    let app = create_router(test_config(store)).await;

    for (query, id) in [
        ("21523.bit", DOTBIT_21523_ID),
        ("metastrike.bit", DOTBIT_METASTRIKE_ID),
        (" metastrike.bit ", DOTBIT_METASTRIKE_ID),
    ] {
        let hits = identity_hits(&app, query).await;
        assert_eq!(hits.len(), 1, "{query}: {hits:?}");
        let hit = &hits[0];
        assert_eq!(hit["id"], id, "{query}");
        assert_eq!(hit["label"], query.trim(), "{query}");
        assert_eq!(hit["url"], format!("/identities/dotbit/{id}"), "{query}");
        assert_eq!(hit["matchKind"], "exact", "{query}");
    }

    // the page `/identities/dotbit/{id}` reads its item by that id
    let (status, item) = get_json(
        &app,
        &format!("/assets/identities/dotbit/items/{DOTBIT_21523_ID}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{item}");
    assert_eq!(item["name"], "21523.bit");
    assert_eq!(item["isLive"], false);
}

/// A query is the name it hashes, as the protocol hashes it: the name's bytes as written, `.bit`
/// included. Another case is another name (the parser folds none), a sub-account is a name of
/// its own that no AccountCell the index reads holds, a bare word is not a `.bit` name, and a name
/// nobody registered is not a hit.
#[tokio::test]
async fn test_search_dotbit_name_finds_only_the_name_it_hashes() {
    let store = test_store();
    put_dotbit_account(&store, DOTBIT_METASTRIKE_ID, "metastrike.bit", true);
    let app = create_router(test_config(store)).await;

    for query in [
        "MetaStrike.bit",
        "METASTRIKE.BIT",
        "sub.metastrike.bit",
        "metastrike",
        "21523.bit",
        ".bit",
    ] {
        let hits = identity_hits(&app, query).await;
        assert!(hits.is_empty(), "{query} is not metastrike.bit: {hits:?}");
    }
}

/// Rows of one name are told apart by one fact, a number (review 2026-11-26, 5.2: `Token RGB++` and
/// `Script RGB++` twice, with nothing but their hashes): two tokens of one name by their holders,
/// ordered by them (tokens are by holders across names too), and two script families of one name
/// by their live cells, ordered by them within the name (across names, families keep name order:
/// `test_search_script_families_keep_name_order_and_a_names_families_order_by_live_cells`).
#[tokio::test]
async fn test_search_same_named_tokens_and_script_families_carry_their_fact_and_order_by_it() {
    let store = test_store();
    let token = |n: u8| TokenInfo {
        type_code_hash: vec![0x44; 32],
        hash_type: 1,
        type_args: vec![n; 32],
        standard: "xudt".to_string(),
        name: Some("RGB++".to_string()),
        symbol: Some("RGB++".to_string()),
        decimals: Some(8),
        max_supply: None,
        first_seen_block: 0,
        icon_url: None,
        description: None,
        transfers_count: 0,
        metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
        chain_metadata: None,
    };
    let (few, many) = (vec![0x71; 32], vec![0x72; 32]);
    put_token_as_indexed(&store, &few, &token(0x01)).unwrap();
    put_token_as_indexed(&store, &many, &token(0x02)).unwrap();
    for (family_id, live) in [("rgbpp-lock", 9), ("rgbpp-type", 5_000)] {
        let version = family_id.as_bytes()[6];
        store
            .put_script_version(
                &[version; 32],
                &ScriptVersionInfo {
                    version_hash: vec![version; 32],
                    name: Some("RGB++".to_string()),
                    family_id: Some(family_id.to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_family_direct(
                family_id,
                &ckbadger_store::types::ScriptFamilyInfo {
                    family_id: family_id.to_string(),
                    name: "RGB++".to_string(),
                    versions_count: 1,
                    live_cells_count: live,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_token_holder(&few, &[0x61; 32], 100u128);
    for holder in [0x62u8, 0x63, 0x64] {
        batch.put_token_holder(&many, &[holder; 32], 100u128);
    }
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, "/search?q=rgb").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let rows = |kind: &str| -> Vec<(String, serde_json::Value)> {
        json["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["resultType"] == kind)
            .map(|row| (row["id"].as_str().unwrap().to_string(), row["fact"].clone()))
            .collect()
    };
    assert_eq!(
        rows("token"),
        vec![
            (
                format!("0x{}", hex::encode(&many)),
                serde_json::json!({ "kind": "holders", "count": 3 })
            ),
            (
                format!("0x{}", hex::encode(&few)),
                serde_json::json!({ "kind": "holders", "count": 1 })
            ),
        ]
    );
    assert_eq!(
        rows("script"),
        vec![
            (
                "rgbpp-type".to_string(),
                serde_json::json!({ "kind": "liveCells", "count": 5_000 })
            ),
            (
                "rgbpp-lock".to_string(),
                serde_json::json!({ "kind": "liveCells", "count": 9 })
            ),
        ]
    );
}

/// A script family found by its name keeps the name order across names, and the families of one
/// name are ordered by their live cells, the most used first (`7bc98367`). `d6d103ca` ordered
/// every match by live cells (`Order Beta`, 10,000, first); the name order alone left one name's
/// two families in their id order.
#[tokio::test]
async fn test_search_script_families_keep_name_order_and_a_names_families_order_by_live_cells() {
    let store = test_store();
    for (version, family_id, name, live) in [
        (0x81u8, "order-alpha-a", "Order Alpha", 5i64),
        (0x82, "order-alpha-b", "Order Alpha", 500),
        (0x83, "order-beta", "Order Beta", 10_000),
    ] {
        store
            .put_script_version(
                &[version; 32],
                &ScriptVersionInfo {
                    version_hash: vec![version; 32],
                    name: Some(name.to_string()),
                    family_id: Some(family_id.to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_family_direct(
                family_id,
                &ckbadger_store::types::ScriptFamilyInfo {
                    family_id: family_id.to_string(),
                    name: name.to_string(),
                    versions_count: 1,
                    live_cells_count: live,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, "/search?q=order").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let scripts: Vec<(String, serde_json::Value)> = json["results"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["resultType"] == "script")
        .map(|row| (row["id"].as_str().unwrap().to_string(), row["fact"].clone()))
        .collect();
    assert_eq!(
        scripts,
        vec![
            (
                "order-alpha-b".to_string(),
                serde_json::json!({ "kind": "liveCells", "count": 500 })
            ),
            (
                "order-alpha-a".to_string(),
                serde_json::json!({ "kind": "liveCells", "count": 5 })
            ),
            (
                "order-beta".to_string(),
                serde_json::json!({ "kind": "liveCells", "count": 10_000 })
            ),
        ],
        "{json}"
    );
}
