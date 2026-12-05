use crate::common::*;

#[tokio::test]
async fn test_spore_list_empty_db() {
    let store = test_store();
    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/spore/objects")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_cluster_detail_rejects_missing_aggregate_when_spore_index_exists() {
    let store = test_store();
    let cluster_id = [0xC9_u8; 32];
    let spore_id = [0x51_u8; 32];
    store
        .put_spore_direct(&cluster_id, &live_cluster_entry(100, [0xAA; 32]))
        .unwrap();
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_spore_by_cluster(&cluster_id, &spore_id);
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!("/spore/clusters/0x{}", hex::encode(cluster_id)),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(
        json["message"]
            .as_str()
            .unwrap_or_default()
            .contains("missing aggregate"),
        "{json}"
    );
}

#[tokio::test]
async fn test_cluster_detail_without_minted_spores_has_explicit_empty_ratio() {
    let store = test_store();
    let cluster_id = [0xCA_u8; 32];
    store
        .put_spore_direct(&cluster_id, &live_cluster_entry(100, [0xAA; 32]))
        .unwrap();
    // Indexer writes ClusterAggregate on cluster create even when empty.
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cluster_aggregate(&cluster_id, &ClusterAggregate::default());
    batch.commit().unwrap();
    seed_creating_headers(&store);
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!("/spore/clusters/0x{}", hex::encode(cluster_id)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["sporesCount"], 0);
    assert!(json["composition"]["onchainRatio"].is_null());
}

#[tokio::test]
async fn test_cluster_detail_rejects_missing_aggregate_for_empty_cluster_with_entry() {
    let store = test_store();
    let cluster_id = [0xC8_u8; 32];
    store
        .put_spore_direct(&cluster_id, &live_cluster_entry(100, [0xAA; 32]))
        .unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!("/spore/clusters/0x{}", hex::encode(cluster_id)),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap_or_default()
            .contains("missing ClusterAggregate"),
        "{json}"
    );
}

#[tokio::test]
async fn test_inferred_cluster_without_cluster_cell_has_null_creation_block() {
    let store = test_store();
    let cluster_id = [0xCB_u8; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cluster_aggregate(
        &cluster_id,
        &ClusterAggregate {
            total_count: 1,
            live_count: 1,
            owner_count: 1,
            owned_capacity: 100_000_000_000,
            owned_knowledge: 10_000_000_000,
            ..Default::default()
        },
    );
    batch.commit().unwrap();
    store
        .put_cluster_daily_delta(
            &cluster_id,
            20240115,
            &ClusterDailyDelta {
                owned_capacity_delta: 100_000_000_000,
                owned_knowledge_delta: 10_000_000_000,
            },
        )
        .unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!("/spore/clusters/0x{}", hex::encode(cluster_id)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(json["createdAtBlock"].is_null());
    // polish lane L (6.3): no creating block, so no creating time, said as null, never omitted
    assert!(json["createdBlockTimestamp"].is_null(), "{json}");
    assert!(json
        .as_object()
        .unwrap()
        .contains_key("createdBlockTimestamp"));
}

#[tokio::test]
async fn test_cluster_capacity_chart_and_cluster_capacity_fields() {
    let store = test_store();
    // The last delta day is complete only after the indexed clock advances.
    // the tip, and the cluster's creating block (123, which every cluster answer reads the time
    // of; polish lane L, 6.3) inside the chart's days, so it moves no day of the chart
    seed_block_headers_at(
        &store,
        &[
            (0, utc_ms("2024-01-18T00:00:00Z")),
            (123, utc_ms("2024-01-15T00:00:00Z")),
        ],
    );
    let cluster_id = [0x42u8; 32];
    let cluster_id_hex = format!("0x{}", hex::encode(cluster_id));

    let cluster_entry = ObjectEntry {
        unread: None,
        standard: ObjectStandard::SporeCluster,
        collection_id: None,
        token_id: None,
        owner_lock_hash: Some(vec![0x11; 32]),
        name: Some("Test Cluster".to_string()),
        description: None,
        is_live: true,
        created_at_block: 123,
        created_at_tx: vec![0x22; 32],
        extra: ObjectExtra::SporeCluster,
    };
    store.put_spore_direct(&cluster_id, &cluster_entry).unwrap();
    store
        .put_cluster_daily_delta(
            &cluster_id,
            20240115,
            &ClusterDailyDelta {
                owned_capacity_delta: 100,
                owned_knowledge_delta: 60,
            },
        )
        .unwrap();
    store
        .put_cluster_daily_delta(
            &cluster_id,
            20240117,
            &ClusterDailyDelta {
                owned_capacity_delta: -20,
                owned_knowledge_delta: -10,
            },
        )
        .unwrap();

    // Write aggregate with cumulative totals (sum of daily deltas: 100-20=80, 60-10=50)
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cluster_aggregate(
        &cluster_id,
        &ClusterAggregate {
            owned_capacity: 80,
            owned_knowledge: 50,
            ..Default::default()
        },
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!(
            "/api/v1/spore/clusters/{}/charts/capacity-history",
            cluster_id_hex
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["title"], "Test Cluster Capacity History");
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 3);
    assert_eq!(data[0]["values"]["occupiedCapacity"], "60");
    assert_eq!(data[0]["values"]["freeCapacity"], "40");
    assert_eq!(data[1]["values"]["occupiedCapacity"], "60");
    assert_eq!(data[1]["values"]["freeCapacity"], "40");
    assert_eq!(data[2]["values"]["occupiedCapacity"], "50");
    assert_eq!(data[2]["values"]["freeCapacity"], "30");

    let request = Request::builder()
        .uri(format!(
            "/api/v1/spore/clusters/{}/charts/capacity-history?from=2024-01-16&to=2024-01-16",
            cluster_id_hex
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["date"], "2024-01-16");
    assert_eq!(data[0]["values"]["occupiedCapacity"], "60");
    assert_eq!(data[0]["values"]["freeCapacity"], "40");

    let request = Request::builder()
        .uri(format!("/api/v1/spore/clusters/{}", cluster_id_hex))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["ownedCapacity"], "80");
    assert_eq!(json["ownedKnowledge"], "50");
    assert_eq!(json["composition"]["tier"], "unknown");
    // polish lane L (6.3): when it was created, its creating block's header time in ms, as a cell
    // version's `timestamp` is written
    assert_eq!(json["createdAtBlock"], 123);
    assert_eq!(
        json["createdBlockTimestamp"],
        utc_ms("2024-01-15T00:00:00Z").to_string(),
        "{json}"
    );
}

#[tokio::test]
async fn test_spore_cluster_holders_supports_pagination() {
    let store = test_store();
    let cluster_id = [0x52u8; 32];
    let owner_a = [0x11u8; 32];
    let owner_b = [0x22u8; 32];

    store
        .put_spore_direct(
            &cluster_id,
            &ObjectEntry {
                unread: None,
                standard: ObjectStandard::SporeCluster,
                collection_id: None,
                token_id: None,
                owner_lock_hash: Some(owner_a.to_vec()),
                name: Some("Holders Cluster".to_string()),
                description: None,
                is_live: true,
                created_at_block: 88,
                created_at_tx: vec![0x33; 32],
                extra: ObjectExtra::SporeCluster,
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cluster_owner_count(&cluster_id, &owner_a, 3);
    batch.put_cluster_owner_count(&cluster_id, &owner_b, 1);
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;
    let request = Request::builder()
        .uri(format!(
            "/api/v1/spore/clusters/0x{}/holders?limit=1",
            hex::encode(cluster_id)
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(json["total"], 2);
    assert_eq!(json["data"].as_array().unwrap().len(), 1);
    assert_eq!(
        json["data"][0]["lockScriptHash"],
        format!("0x{}", hex::encode(owner_a))
    );
    assert_eq!(json["data"][0]["itemCount"], 3);
    // lane exactness, part A (A3): the rank of the page's first row, the route's
    assert_eq!(json["firstRank"], 1, "{json}");
    // polish lane K (4.3): the live items the whole ranking holds (3 + 1), the whole a holder's
    // share is of, in the page's own response
    assert_eq!(json["liveItems"], 4, "{json}");
    let next_cursor = json["nextCursor"].as_str().expect("next cursor");

    let request = Request::builder()
        .uri(format!(
            "/api/v1/spore/clusters/0x{}/holders?limit=1&cursor={}",
            hex::encode(cluster_id),
            next_cursor
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["data"].as_array().unwrap().len(), 1);
    assert_eq!(
        json["data"][0]["lockScriptHash"],
        format!("0x{}", hex::encode(owner_b))
    );
    assert_eq!(json["data"][0]["itemCount"], 1);
    assert_eq!(json["firstRank"], 2, "{json}");
}

/// lane exactness, part A2 (S1): a holders cursor is a place in the ranking (count desc, lock asc), not a row that
/// must still be there. Page one ends at owner_a (3 items); owner_a then sends one item to a new
/// holder, owner_c, and later sends its last ones away: page two starts at the first row after
/// the place (3, owner_a), and its firstRank counts the rows before it in that read, never a 400.
#[tokio::test]
async fn cluster_holders_start_a_page_after_the_cursor_s_place_when_its_holder_moved() {
    let store = test_store();
    let cluster_id = [0xC5u8; 32];
    let (owner_a, owner_b, owner_c) = ([0x0Au8; 32], [0x0Bu8; 32], [0x0Cu8; 32]);
    store
        .put_spore_direct(
            &cluster_id,
            &ObjectEntry {
                unread: None,
                standard: ObjectStandard::SporeCluster,
                collection_id: None,
                token_id: None,
                owner_lock_hash: None,
                name: Some("Moving".into()),
                description: None,
                is_live: true,
                created_at_block: 0,
                created_at_tx: vec![0x01; 32],
                extra: ObjectExtra::SporeCluster,
            },
        )
        .unwrap();
    let set = |owner: &[u8; 32], count: i64| {
        let mut batch = StoreBatch::new(store.as_ref());
        batch.put_cluster_owner_count(&cluster_id, owner, count);
        batch.commit().unwrap();
    };
    set(&owner_a, 3);
    set(&owner_b, 1);
    let app = create_router(test_config(store.clone())).await;
    let path = format!("/spore/clusters/0x{}/holders", hex::encode(cluster_id));
    let (status, first) = get_json(&app, &format!("{path}?limit=1")).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let cursor = first["nextCursor"].as_str().unwrap().to_string();

    // owner_a sends one item to owner_c: the ranking is now b 1, c 1 after a 2, by lock
    set(&owner_a, 2);
    set(&owner_c, 1);
    let (status, second) = get_json(&app, &format!("{path}?limit=1&cursor={cursor}")).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    // the place (3, a) lies before every row now: the page starts at the first, a at 2, rank 1
    assert_eq!(
        second["data"][0]["lockScriptHash"],
        format!("0x{}", hex::encode(owner_a))
    );
    assert_eq!(second["firstRank"], 1, "{second}");

    // owner_a's items all leave: it is no longer in the ranking, and the page after its place
    // starts at b, rank 1
    set(&owner_a, 0);
    let (status, third) = get_json(&app, &format!("{path}?limit=1&cursor={cursor}")).await;
    assert_eq!(status, StatusCode::OK, "{third}");
    assert_eq!(
        third["data"][0]["lockScriptHash"],
        format!("0x{}", hex::encode(owner_b))
    );
    assert_eq!(third["firstRank"], 1, "{third}");
}

#[tokio::test]
async fn test_spore_cluster_activities_supports_action_filter() {
    let (core_store, append_only_store) = split_test_stores();
    let cluster_id = [0x62u8; 32];
    let mint_tx = vec![0x91; 32];
    let transfer_tx = vec![0x92; 32];
    let burn_tx = vec![0x93; 32];

    // Register cluster so existence check passes
    core_store
        .put_spore_direct(
            &cluster_id,
            &ObjectEntry {
                unread: None,
                standard: ObjectStandard::SporeCluster,
                collection_id: None,
                token_id: None,
                owner_lock_hash: Some(vec![0x21; 32]),
                name: Some("Activities Cluster".to_string()),
                description: None,
                is_live: true,
                created_at_block: 80,
                created_at_tx: vec![0x31; 32],
                extra: ObjectExtra::SporeCluster,
            },
        )
        .unwrap();

    // Write pre-computed collection activities (the index the handler now reads)
    let mut core_batch = StoreBatch::new(core_store.as_ref());
    core_batch.put_tx_hash_map(&mint_tx, 100, 0);
    core_batch.put_tx_hash_map(&transfer_tx, 200, 0);
    core_batch.put_tx_hash_map(&burn_tx, 300, 0);
    core_batch.put_tx_index(
        100,
        0,
        &TxIndexEntry {
            tx_hash: mint_tx.as_slice().try_into().unwrap(),
            is_cellbase: false,
            timestamp: 1_700_000_100,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 100,
            cycles: None,
            semantic_tags: 0,
        },
    );
    core_batch.put_tx_index(
        200,
        0,
        &TxIndexEntry {
            tx_hash: transfer_tx.as_slice().try_into().unwrap(),
            is_cellbase: false,
            timestamp: 1_700_000_200,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 100,
            cycles: None,
            semantic_tags: 0,
        },
    );
    core_batch.put_tx_index(
        300,
        0,
        &TxIndexEntry {
            tx_hash: burn_tx.as_slice().try_into().unwrap(),
            is_cellbase: false,
            timestamp: 1_700_000_300,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 100,
            cycles: None,
            semantic_tags: 0,
        },
    );
    core_batch.put_block_header(
        100,
        &CachedBlockHeader {
            hash: vec![0xA1; 32],
            timestamp: 1_700_000_100,
            epoch_number: 0,
            epoch_index: 0,
            epoch_length: 1,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_100,
        },
    );
    core_batch.put_block_header(
        200,
        &CachedBlockHeader {
            hash: vec![0xA2; 32],
            timestamp: 1_700_000_200,
            epoch_number: 0,
            epoch_index: 0,
            epoch_length: 1,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_200,
        },
    );
    core_batch.put_block_header(
        300,
        &CachedBlockHeader {
            hash: vec![0xA3; 32],
            timestamp: 1_700_000_300,
            epoch_number: 0,
            epoch_index: 0,
            epoch_length: 1,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_300,
        },
    );
    core_batch.commit().unwrap();

    let mut append_batch = StoreBatch::new(append_only_store.as_ref());
    append_batch.put_object_collection_activity(
        &cluster_id,
        100,
        0,
        &ObjectCollectionActivityEntry {
            tx_hash: mint_tx.clone(),
            block_hash: vec![0xA1; 32],
            timestamp_ms: 1_700_000_100,
            actions: vec![AssetAction::Mint],
        },
    );
    append_batch.put_object_collection_activity(
        &cluster_id,
        200,
        0,
        &ObjectCollectionActivityEntry {
            tx_hash: transfer_tx.clone(),
            block_hash: vec![0xA2; 32],
            timestamp_ms: 1_700_000_200,
            actions: vec![AssetAction::Transfer],
        },
    );
    append_batch.put_object_collection_activity(
        &cluster_id,
        300,
        0,
        &ObjectCollectionActivityEntry {
            tx_hash: burn_tx.clone(),
            block_hash: vec![0xA3; 32],
            timestamp_ms: 1_700_000_300,
            actions: vec![AssetAction::Burn],
        },
    );
    append_batch.commit().unwrap();

    let config = test_config_with_append_only(core_store, append_only_store);
    let app = create_router(config).await;

    // All activities — newest first
    let request = Request::builder()
        .uri(format!(
            "/api/v1/spore/clusters/0x{}/activities?limit=20",
            hex::encode(cluster_id)
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["data"].as_array().unwrap().len(), 3);
    assert_eq!(json["data"][0]["blockNumber"], 300);
    assert_eq!(json["data"][0]["actions"][0], "burn");
    assert_eq!(json["data"][1]["blockNumber"], 200);
    assert_eq!(json["data"][1]["actions"][0], "transfer");
    assert_eq!(json["data"][2]["blockNumber"], 100);
    assert_eq!(json["data"][2]["actions"][0], "mint");

    // Action filter
    let request = Request::builder()
        .uri(format!(
            "/api/v1/spore/clusters/0x{}/activities?limit=20&action=transfer",
            hex::encode(cluster_id)
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["data"].as_array().unwrap().len(), 1);
    assert_eq!(json["data"][0]["actions"][0], "transfer");

    // Invalid action filter
    let request = Request::builder()
        .uri(format!(
            "/api/v1/spore/clusters/0x{}/activities?action=invalid",
            hex::encode(cluster_id)
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_spore_capacity_chart_and_spore_capacity_fields() {
    let store = test_store();
    // The last delta day is complete only after the indexed clock advances.
    seed_block_headers_at(&store, &[(0, utc_ms("2024-01-18T00:00:00Z"))]);
    let spore_id = [0x77u8; 32];
    let spore_id_hex = format!("0x{}", hex::encode(spore_id));

    let spore_entry = ObjectEntry {
        unread: None,
        standard: ObjectStandard::Spore,
        collection_id: None,
        token_id: None,
        owner_lock_hash: Some(vec![0xAA; 32]),
        name: None,
        description: None,
        is_live: true,
        created_at_block: 321,
        created_at_tx: vec![0xBB; 32],
        extra: ObjectExtra::Spore {
            content_type: "image/png".to_string(),
            content_length: 1024,
            media_profile: SporeMediaProfile::default(),
        },
    };
    store.put_spore_direct(&spore_id, &spore_entry).unwrap();
    store
        .put_spore_daily_delta(
            &spore_id,
            20240115,
            &SporeDailyDelta {
                owned_capacity_delta: 100,
                owned_knowledge_delta: 61,
            },
        )
        .unwrap();
    store
        .put_spore_daily_delta(
            &spore_id,
            20240117,
            &SporeDailyDelta {
                owned_capacity_delta: -20,
                owned_knowledge_delta: -11,
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    seed_spore_cell(
        &mut batch,
        &spore_id,
        Some(SPORE_CODE_HASH),
        [0xbb; 32],
        0,
        321,
        None,
    );
    batch.commit().unwrap();
    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!(
            "/api/v1/spore/objects/{}/charts/capacity-history",
            spore_id_hex
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["title"], "Spore Capacity History");
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 3);
    assert_eq!(data[1]["values"]["occupiedCapacity"], "61");
    assert_eq!(data[1]["values"]["freeCapacity"], "39");
    assert_eq!(data[2]["values"]["occupiedCapacity"], "50");
    assert_eq!(data[2]["values"]["freeCapacity"], "30");

    let request = Request::builder()
        .uri(format!(
            "/api/v1/spore/objects/{}/charts/capacity-history?from=2024-01-16&to=2024-01-16",
            spore_id_hex
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["date"], "2024-01-16");
    assert_eq!(data[0]["values"]["occupiedCapacity"], "61");
    assert_eq!(data[0]["values"]["freeCapacity"], "39");

    let request = Request::builder()
        .uri(format!("/api/v1/spore/objects/{}", spore_id_hex))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["ownedCapacity"], "80");
    assert_eq!(json["ownedKnowledge"], "50");
}

#[tokio::test]
async fn test_spore_decode_endpoint_returns_pending_without_cached_result() {
    let store = test_store();
    let spore_id = [0x55u8; 32];
    let spore_id_hex = format!("0x{}", hex::encode(spore_id));

    let spore_entry = ObjectEntry {
        unread: None,
        standard: ObjectStandard::Spore,
        collection_id: None,
        token_id: None,
        owner_lock_hash: Some(vec![0xAA; 32]),
        name: None,
        description: None,
        is_live: true,
        created_at_block: 321,
        created_at_tx: vec![0xBB; 32],
        extra: ObjectExtra::Spore {
            content_type: "dob/0".to_string(),
            content_length: 128,
            media_profile: SporeMediaProfile::default(),
        },
    };
    store.put_spore_direct(&spore_id, &spore_entry).unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!("/api/v1/spore/objects/{}/decode", spore_id_hex))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["status"], "pending");
    assert_eq!(json["sporeId"], spore_id_hex);
    assert_eq!(json["contentType"], "dob/0");
    assert_eq!(json["traits"], serde_json::json!([]));
    assert!(json["issues"].as_array().unwrap().iter().any(|issue| issue
        .as_str()
        .is_some_and(|s| s.contains("background worker"))));
}

/// `dob_decoded` is `Validated`: not rolled back, so a reader resolves the
/// canonical spore before it reads the cached decode. A decode cached for a
/// spore that is not (or no longer) canonical serves nothing, whatever the
/// requested media hash.
#[tokio::test]
async fn test_media_of_a_non_canonical_spore_is_not_served_from_the_decode_cache() {
    let store = test_store();
    let spore_id = [0x56u8; 32];
    let spore_id_hex = format!("0x{}", hex::encode(spore_id));
    let cached_hash = "ab".repeat(32);
    store
        .put_dob_decoded_direct(
            &spore_id,
            &DobDecodedEntry {
                steps: vec![ckbadger_store::DobDecodedStep {
                    step: 0,
                    media_type: "image/svg+xml".to_string(),
                    size: 29,
                    hash: cached_hash.clone(),
                    traits: vec![],
                }],
                media_sources: vec![],
                decoded_at: 1700000000,
            },
        )
        .unwrap();
    let app = create_router(test_config(store)).await;

    for hash in [cached_hash, "cd".repeat(32)] {
        let request = Request::builder()
            .uri(format!("/api/v1/spore/objects/{spore_id_hex}/media/{hash}"))
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{hash}");
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(
            json.to_string().contains("Spore not found"),
            "{hash}: the canonical spore is resolved first: {json}"
        );
    }
}

/// `render_spore_svg` resolves the canonical spore before it reads the
/// cached decode too: an inline SVG cached for a spore that is not (or no
/// longer) canonical is not rendered.
#[tokio::test]
async fn test_render_of_a_non_canonical_spore_is_not_served_from_the_decode_cache() {
    let store = test_store();
    let spore_id = [0x57u8; 32];
    let spore_id_hex = format!("0x{}", hex::encode(spore_id));
    store
        .put_dob_decoded_direct(
            &spore_id,
            &DobDecodedEntry {
                steps: vec![ckbadger_store::DobDecodedStep {
                    step: 0,
                    media_type: "text/plain".to_string(),
                    size: 0,
                    hash: "ab".repeat(32),
                    traits: vec![DobDecodedTrait {
                        name: "image".to_string(),
                        value: "<svg xmlns='http://www.w3.org/2000/svg'></svg>".to_string(),
                    }],
                }],
                media_sources: vec![],
                decoded_at: 1700000000,
            },
        )
        .unwrap();
    let app = create_router(test_config(store)).await;

    let request = Request::builder()
        .uri(format!("/api/v1/spore/objects/{spore_id_hex}/render"))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        json.to_string().contains("Spore not found"),
        "the canonical spore is resolved first: {json}"
    );
}

#[tokio::test]
async fn test_spore_decode_endpoint_returns_decoded_from_cache() {
    let store = test_store();
    let spore_id = [0x55u8; 32];
    let spore_id_hex = format!("0x{}", hex::encode(spore_id));

    let spore_entry = ObjectEntry {
        unread: None,
        standard: ObjectStandard::Spore,
        collection_id: None,
        token_id: None,
        owner_lock_hash: Some(vec![0xAA; 32]),
        name: None,
        description: None,
        is_live: true,
        created_at_block: 321,
        created_at_tx: vec![0xBB; 32],
        extra: ObjectExtra::Spore {
            content_type: "dob/0".to_string(),
            content_length: 128,
            media_profile: SporeMediaProfile::default(),
        },
    };
    store.put_spore_direct(&spore_id, &spore_entry).unwrap();

    let decoded_entry = DobDecodedEntry {
        steps: vec![ckbadger_store::DobDecodedStep {
            step: 0,
            media_type: "image/svg+xml".to_string(),
            size: 29,
            hash: "abc123".to_string(),
            traits: vec![
                DobDecodedTrait {
                    name: "Background".to_string(),
                    value: "red".to_string(),
                },
                DobDecodedTrait {
                    name: "Level".to_string(),
                    value: "11".to_string(),
                },
            ],
        }],
        media_sources: vec![],
        decoded_at: 1700000000,
    };
    store
        .put_dob_decoded_direct(&spore_id, &decoded_entry)
        .unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!("/api/v1/spore/objects/{}/decode", spore_id_hex))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["status"], "decoded");
    assert_eq!(json["sporeId"], spore_id_hex);
    assert_eq!(json["contentType"], "dob/0");
    let traits = json["traits"].as_array().unwrap();
    assert_eq!(traits.len(), 2);
    assert_eq!(traits[0]["name"], "Background");
    assert_eq!(traits[0]["value"], "red");
    assert_eq!(traits[1]["name"], "Level");
    assert_eq!(traits[1]["value"], "11");
    let media = json["media"].as_array().unwrap();
    // The one step output is the picture: nothing is drawn beside it.
    assert_eq!(media.len(), 1);
    assert_eq!(media[0]["mediaType"], "image/svg+xml");
    assert_eq!(media[0]["size"], 29);
    assert_eq!(media[0]["hash"], "abc123");
    assert_eq!(media[0]["step"], 0);
    assert_eq!(json.get("render"), Some(&serde_json::Value::Null), "{json}");
    assert!(json["issues"].as_array().unwrap().is_empty());
}

/// The owner's report (2026-11-18): `/objects/0x7075…c7ba`, a DOB/1 object whose
/// traits hold its picture as an SVG, did not render. `/decode` listed the picture
/// `/render` draws among the decoder's stored outputs, with `size: 0` and `hash: ""`:
/// values the API does not have, since the picture is drawn on request and no byte of
/// it is stored. The page refused the empty hash. Every `media` entry is a stored
/// output with its sha256, size, step and blob URL; the drawn picture is `render`,
/// with its media type and URL and nothing else.
#[tokio::test]
async fn test_decode_of_a_dob1_object_names_its_drawn_picture_apart_from_its_stored_outputs() {
    let store = test_store();
    let spore_id = [0x70u8; 32];
    let spore_id_hex = format!("0x{}", hex::encode(spore_id));
    let spore_entry = ObjectEntry {
        unread: None,
        standard: ObjectStandard::Spore,
        collection_id: None,
        token_id: None,
        owner_lock_hash: Some(vec![0xAA; 32]),
        name: None,
        description: None,
        is_live: true,
        created_at_block: 321,
        created_at_tx: vec![0xBB; 32],
        extra: ObjectExtra::Spore {
            content_type: "dob/1".to_string(),
            content_length: 128,
            media_profile: SporeMediaProfile::default(),
        },
    };
    store.put_spore_direct(&spore_id, &spore_entry).unwrap();
    // The two steps of the reported object, as the worker stored them: the DOB/0
    // traits, then the DOB/1 step whose IMAGE trait is the SVG.
    let dob0_hash = "d0111ca8e5ef2f8c740252b8b9b7f72774561a3db8466556f1ccd56b7de0d606";
    let dob1_hash = "7a8245b77f07febc016d2520e46ee499da9a499f1c10dc7964ac2d56f7af37b0";
    store
        .put_dob_decoded_direct(
            &spore_id,
            &DobDecodedEntry {
                steps: vec![
                    ckbadger_store::DobDecodedStep {
                        step: 0,
                        media_type: "application/json".to_string(),
                        size: 456,
                        hash: dob0_hash.to_string(),
                        traits: vec![DobDecodedTrait {
                            name: "CellNumber".to_string(),
                            value: "5".to_string(),
                        }],
                    },
                    ckbadger_store::DobDecodedStep {
                        step: 1,
                        media_type: "application/json".to_string(),
                        size: 22953,
                        hash: dob1_hash.to_string(),
                        traits: vec![DobDecodedTrait {
                            name: "IMAGE".to_string(),
                            value: "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 300 300'></svg>"
                                .to_string(),
                        }],
                    },
                ],
                media_sources: vec![],
                decoded_at: 1700000000,
            },
        )
        .unwrap();
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, &format!("/spore/objects/{spore_id_hex}/decode")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["status"], "decoded");
    let media = json["media"].as_array().unwrap();
    for (i, entry) in media.iter().enumerate() {
        let hash = entry["hash"].as_str().unwrap_or_default();
        assert!(
            hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "media[{i}] is no stored output: it has no sha256 the API holds: {entry}"
        );
        assert_eq!(
            entry["url"],
            format!("/spore/objects/{spore_id_hex}/media/{hash}"),
            "media[{i}]: {entry}"
        );
    }
    assert_eq!(
        json["media"],
        serde_json::json!([
            {
                "mediaType": "application/json",
                "size": 456,
                "hash": dob0_hash,
                "step": 0,
                "url": format!("/spore/objects/{spore_id_hex}/media/{dob0_hash}"),
            },
            {
                "mediaType": "application/json",
                "size": 22953,
                "hash": dob1_hash,
                "step": 1,
                "url": format!("/spore/objects/{spore_id_hex}/media/{dob1_hash}"),
            },
        ])
    );
    assert_eq!(
        json["render"],
        serde_json::json!({
            "mediaType": "image/svg+xml",
            "url": format!("/spore/objects/{spore_id_hex}/render"),
        })
    );
}

#[tokio::test]
async fn test_decode_endpoint_reports_failed_with_reason() {
    use ckbadger_store::types::{DobDecodeFailure, DobDecodeFailureCategory};

    let store = test_store();
    let spore_id = [0x55u8; 32];
    let spore_id_hex = format!("0x{}", hex::encode(spore_id));

    // A dob/0 spore whose decode was attempted and deterministically failed.
    let spore_entry = ObjectEntry {
        unread: None,
        standard: ObjectStandard::Spore,
        collection_id: Some(vec![0x11; 32]),
        token_id: None,
        owner_lock_hash: Some(vec![0xAA; 32]),
        name: None,
        description: None,
        is_live: true,
        created_at_block: 321,
        created_at_tx: vec![0xBB; 32],
        extra: ObjectExtra::Spore {
            content_type: "dob/0".to_string(),
            content_length: 128,
            media_profile: SporeMediaProfile::default(),
        },
    };
    store.put_spore_direct(&spore_id, &spore_entry).unwrap();

    // Record a persisted Failed outcome (mirrors the worker recording a
    // deterministic failure via StoreBatch::put_dob_decode_failure).
    let mut batch = StoreBatch::new(&store);
    batch.put_dob_decode_failure(
        &spore_id,
        &DobDecodeFailure {
            category: DobDecodeFailureCategory::ClusterMetadataInvalid,
            message: "cluster description is not valid JSON: expected value at line 1".to_string(),
            failed_at: 1_700_000_000,
        },
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!("/api/v1/spore/objects/{}/decode", spore_id_hex))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["status"], "failed");
    assert_eq!(json["sporeId"], spore_id_hex);
    assert_eq!(json["contentType"], "dob/0");
    assert_eq!(json["traits"], serde_json::json!([]));
    assert_eq!(json["media"], serde_json::json!([]));
    // The recorded reason is surfaced verbatim as the sole issue.
    assert!(json["issues"][0]
        .as_str()
        .unwrap()
        .contains("not valid JSON"));
}

#[tokio::test]
async fn test_spore_decode_endpoint_non_dob_returns_pending_with_content_type() {
    let store = test_store();
    let spore_id = [0x66u8; 32];
    let spore_id_hex = format!("0x{}", hex::encode(spore_id));

    let spore_entry = ObjectEntry {
        unread: None,
        standard: ObjectStandard::Spore,
        collection_id: None,
        token_id: None,
        owner_lock_hash: Some(vec![0xAA; 32]),
        name: None,
        description: None,
        is_live: true,
        created_at_block: 500,
        created_at_tx: vec![0xCC; 32],
        extra: ObjectExtra::Spore {
            content_type: "image/png".to_string(),
            content_length: 4096,
            media_profile: SporeMediaProfile::default(),
        },
    };
    store.put_spore_direct(&spore_id, &spore_entry).unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!("/api/v1/spore/objects/{}/decode", spore_id_hex))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["status"], "pending");
    assert_eq!(json["sporeId"], spore_id_hex);
    assert_eq!(json["contentType"], "image/png");
    assert_eq!(json["traits"], serde_json::json!([]));
}

#[tokio::test]
async fn test_spore_decode_endpoint_returns_not_found_for_missing_spore() {
    let store = test_store();
    let missing_id_hex = format!("0x{}", hex::encode([0x99u8; 32]));

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!("/api/v1/spore/objects/{}/decode", missing_id_hex))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

fn live_spore_entry(
    created_at_block: i64,
    owner: [u8; 32],
    cluster_id: Option<[u8; 32]>,
) -> ObjectEntry {
    ObjectEntry {
        unread: None,
        standard: ObjectStandard::Spore,
        collection_id: cluster_id.map(|c| c.to_vec()),
        token_id: None,
        owner_lock_hash: Some(owner.to_vec()),
        name: None,
        description: None,
        is_live: true,
        created_at_block,
        created_at_tx: vec![0x99; 32],
        extra: ObjectExtra::Spore {
            content_type: "text/plain".to_string(),
            content_length: 4,
            media_profile: SporeMediaProfile::default(),
        },
    }
}

fn live_cluster_entry(created_at_block: i64, owner: [u8; 32]) -> ObjectEntry {
    ObjectEntry {
        unread: None,
        standard: ObjectStandard::SporeCluster,
        collection_id: None,
        token_id: None,
        owner_lock_hash: Some(owner.to_vec()),
        name: Some("Walk Cluster".to_string()),
        description: None,
        is_live: true,
        created_at_block,
        created_at_tx: vec![0x98; 32],
        extra: ObjectExtra::SporeCluster,
    }
}

/// Follow `nextCursor` from `base` (which must already contain a query string)
/// until exhaustion, collecting `id_field` from every row.
async fn walk_paginated_ids(app: &axum::Router, base: &str, id_field: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..50 {
        let path = match &cursor {
            Some(c) => format!("{base}&cursor={c}"),
            None => base.to_string(),
        };
        let (status, json) = get_json(app, &path).await;
        assert_eq!(status, StatusCode::OK, "walk request {path} failed: {json}");
        for row in json["data"].as_array().expect("data array") {
            ids.push(row[id_field].as_str().expect("id string").to_string());
        }
        match json["nextCursor"].as_str() {
            Some(next) => cursor = Some(next.to_string()),
            None => return ids,
        }
    }
    panic!("pagination did not terminate within 50 pages");
}

fn assert_ids_exactly_once(ids: &[String], expected: &[String]) {
    let unique: std::collections::HashSet<&String> = ids.iter().collect();
    assert_eq!(
        unique.len(),
        ids.len(),
        "pagination returned duplicate rows: {ids:?}"
    );
    let expected_set: std::collections::HashSet<&String> = expected.iter().collect();
    let got_set: std::collections::HashSet<&String> = ids.iter().collect();
    assert_eq!(
        got_set, expected_set,
        "pagination lost or invented rows: got {ids:?}, expected {expected:?}"
    );
}

/// C5 regression: a block holding more spores than the page limit must still be
/// fully listable. The old numeric block cursor resumed with a strict
/// `created_at_block < cursor` comparison, irrecoverably skipping every
/// remaining entry of the cursor's block (5,806/37,291 mainnet spores lost).
#[tokio::test]
async fn test_spore_objects_pagination_walks_same_block_group_completely() {
    let store = test_store();
    let owner = [0xAA_u8; 32];
    // 7 spores in one block + 3 in neighboring blocks = 10 total.
    let mut expected = Vec::new();
    for b in 1u8..=7 {
        store
            .put_spore_direct(&[b; 32], &live_spore_entry(100, owner, None))
            .unwrap();
        expected.push(format!("0x{}", hex::encode([b; 32])));
    }
    for (b, block) in [(8u8, 99i64), (9, 98), (10, 97)] {
        store
            .put_spore_direct(&[b; 32], &live_spore_entry(block, owner, None))
            .unwrap();
        expected.push(format!("0x{}", hex::encode([b; 32])));
    }

    let app = create_router(test_config(store)).await;
    let ids = walk_paginated_ids(&app, "/spore/objects?limit=2", "sporeId").await;
    assert_ids_exactly_once(&ids, &expected);
}

/// C5 regression for `/spore/clusters/{id}/spores`: same strict-`<` defect.
#[tokio::test]
async fn test_spores_by_cluster_pagination_walks_same_block_group_completely() {
    let store = test_store();
    let owner = [0xAA_u8; 32];
    let cluster_id = [0xCC_u8; 32];
    store
        .put_spore_direct(&cluster_id, &live_cluster_entry(50, owner))
        .unwrap();

    let mut expected = Vec::new();
    for b in 1u8..=7 {
        store
            .put_spore_direct(&[b; 32], &live_spore_entry(100, owner, Some(cluster_id)))
            .unwrap();
        expected.push(format!("0x{}", hex::encode([b; 32])));
    }

    let app = create_router(test_config(store)).await;
    let base = format!(
        "/spore/clusters/0x{}/spores?limit=2",
        hex::encode(cluster_id)
    );
    let ids = walk_paginated_ids(&app, &base, "sporeId").await;
    assert_ids_exactly_once(&ids, &expected);
}

/// C5 regression for `/spore/clusters`: several clusters created in one block
/// must all be listable across pages.
#[tokio::test]
async fn test_spore_clusters_pagination_walks_same_block_group_completely() {
    let store = test_store();
    let owner = [0xAA_u8; 32];
    let mut expected = Vec::new();
    for b in 1u8..=5 {
        let cluster_id = [b; 32];
        store
            .put_spore_direct(&cluster_id, &live_cluster_entry(100, owner))
            .unwrap();
        let mut batch = StoreBatch::new(store.as_ref());
        batch.put_cluster_aggregate(
            &cluster_id,
            &ClusterAggregate {
                total_count: 1,
                live_count: 1,
                owner_count: 1,
                owned_capacity: 100_000_000_000,
                owned_knowledge: 10_000_000_000,
                ..Default::default()
            },
        );
        batch.commit().unwrap();
        store
            .put_cluster_daily_delta(
                &cluster_id,
                20240115,
                &ClusterDailyDelta {
                    owned_capacity_delta: 100_000_000_000,
                    owned_knowledge_delta: 10_000_000_000,
                },
            )
            .unwrap();
        expected.push(format!("0x{}", hex::encode(cluster_id)));
    }

    seed_creating_headers(&store);
    let app = create_router(test_config(store)).await;
    let ids = walk_paginated_ids(&app, "/spore/clusters?limit=2", "clusterId").await;
    assert_ids_exactly_once(&ids, &expected);
}

/// The composite `{block}:{0x-id}` cursor is strictly validated on every spore
/// list endpoint; the legacy numeric-only block cursor is rejected too.
#[tokio::test]
async fn test_spore_list_endpoints_reject_malformed_cursors() {
    let store = test_store();
    let cluster_id = [0x11_u8; 32];
    store
        .put_spore_direct(&cluster_id, &live_cluster_entry(10, [0xAA; 32]))
        .unwrap();
    let app = create_router(test_config(store)).await;

    let endpoints = [
        "/spore/objects".to_string(),
        "/spore/clusters".to_string(),
        format!("/spore/clusters/0x{}/spores", hex::encode(cluster_id)),
        format!("/spore/owner/0x{}", hex::encode([0xAA_u8; 32])),
    ];
    let bad_cursors = [
        "abc",      // no separator
        "1:zz",     // id not 0x-prefixed hex
        "-3:0xab",  // negative block number
        "1:2:3",    // extra colon
        "100",      // legacy numeric-only cursor form (breaking change: rejected)
        "1:",       // empty id part
        ":0xab",    // empty block part
        "1:0x",     // empty hex after prefix
        "1:0xabcd", // id is not 32 bytes
    ];
    for endpoint in &endpoints {
        for cursor in &bad_cursors {
            let (status, json) = get_json(&app, &format!("{endpoint}?cursor={cursor}")).await;
            assert_eq!(
                status,
                StatusCode::BAD_REQUEST,
                "expected 400 for cursor {cursor:?} on {endpoint}, got {status}: {json}"
            );
        }
    }
}

/// A cursor pointing at the last row of a block resumes exactly at the next
/// entry — the first row of the following block, or the next id in-block.
#[tokio::test]
async fn test_spore_objects_cursor_resumes_exactly_after_block_boundary() {
    let store = test_store();
    let owner = [0xAA_u8; 32];
    store
        .put_spore_direct(&[0x01; 32], &live_spore_entry(100, owner, None))
        .unwrap();
    store
        .put_spore_direct(&[0x02; 32], &live_spore_entry(100, owner, None))
        .unwrap();
    store
        .put_spore_direct(&[0x03; 32], &live_spore_entry(99, owner, None))
        .unwrap();

    let app = create_router(test_config(store)).await;

    // Cursor at the last row of block 100 -> resume at block 99.
    let cursor = format!("100:0x{}", hex::encode([0x02_u8; 32]));
    let (status, json) = get_json(&app, &format!("/spore/objects?cursor={cursor}")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 1);
    assert_eq!(
        data[0]["sporeId"],
        format!("0x{}", hex::encode([0x03_u8; 32]))
    );

    // Cursor mid-block -> resume at the next id within the same block.
    let cursor = format!("100:0x{}", hex::encode([0x01_u8; 32]));
    let (status, json) = get_json(&app, &format!("/spore/objects?cursor={cursor}")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 2);
    assert_eq!(
        data[0]["sporeId"],
        format!("0x{}", hex::encode([0x02_u8; 32]))
    );
    assert_eq!(
        data[1]["sporeId"],
        format!("0x{}", hex::encode([0x03_u8; 32]))
    );
}

#[tokio::test]
async fn test_spore_objects_valid_cursor_on_empty_list_returns_empty_page() {
    let store = test_store();
    let app = create_router(test_config(store)).await;

    let cursor = format!("5:0x{}", hex::encode([0xFF_u8; 32]));
    let (status, json) = get_json(&app, &format!("/spore/objects?cursor={cursor}")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(json["data"].as_array().unwrap().is_empty());
    assert!(json["nextCursor"].is_null());
}

/// C6 regression: live CLUSTER cells must not appear as rows of the spore
/// objects/owner lists (their `/spore/objects/{id}` detail 404s — dead links).
/// The cluster must still be served by the cluster list and cluster detail.
#[tokio::test]
async fn test_spore_objects_and_owner_lists_exclude_cluster_cells() {
    let store = test_store();
    let owner = [0xAA_u8; 32];
    let cluster_id = [0xC1_u8; 32];
    let spore_id = [0x51_u8; 32];

    store
        .put_spore_direct(&cluster_id, &live_cluster_entry(100, owner))
        .unwrap();
    store
        .put_spore_direct(&spore_id, &live_spore_entry(101, owner, Some(cluster_id)))
        .unwrap();
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cluster_aggregate(
        &cluster_id,
        &ClusterAggregate {
            total_count: 1,
            live_count: 1,
            owner_count: 1,
            owned_capacity: 100_000_000_000,
            owned_knowledge: 10_000_000_000,
            ..Default::default()
        },
    );
    batch.commit().unwrap();
    store
        .put_cluster_daily_delta(
            &cluster_id,
            20240115,
            &ClusterDailyDelta {
                owned_capacity_delta: 100_000_000_000,
                owned_knowledge_delta: 10_000_000_000,
            },
        )
        .unwrap();

    seed_creating_headers(&store);
    let app = create_router(test_config(store)).await;
    let spore_hex = format!("0x{}", hex::encode(spore_id));
    let cluster_hex = format!("0x{}", hex::encode(cluster_id));

    // Objects list: only the spore, never the cluster cell.
    let (status, json) = get_json(&app, "/spore/objects").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let data = json["data"].as_array().unwrap();
    assert_eq!(
        data.len(),
        1,
        "objects list must contain only the spore: {json}"
    );
    assert_eq!(data[0]["sporeId"], spore_hex);

    // Owner list: same exclusion (a cluster row there is the same dead link).
    let (status, json) = get_json(&app, &format!("/spore/owner/0x{}", hex::encode(owner))).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let data = json["data"].as_array().unwrap();
    assert_eq!(
        data.len(),
        1,
        "owner list must contain only the spore: {json}"
    );
    assert_eq!(data[0]["sporeId"], spore_hex);

    // The cluster is still served by the cluster surfaces.
    let (status, json) = get_json(&app, "/spore/clusters").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let clusters = json["data"].as_array().unwrap();
    assert!(
        clusters.iter().any(|c| c["clusterId"] == cluster_hex),
        "cluster missing from cluster list: {json}"
    );
    let (status, _json) = get_json(&app, &format!("/spore/clusters/{cluster_hex}")).await;
    assert_eq!(status, StatusCode::OK);
}

/// C7 regression: `sporesCount` on cluster detail and cluster list rows must be
/// the LIVE spore count, matching the live-based items list / holders /
/// composition next to it — not the ever-minted total including melted spores.
#[tokio::test]
async fn test_cluster_spores_count_is_live_count_on_detail_and_list() {
    let store = test_store();
    let cluster_id = [0xC7_u8; 32];
    let cluster_hex = format!("0x{}", hex::encode(cluster_id));

    store
        .put_spore_direct(&cluster_id, &live_cluster_entry(100, [0xAA; 32]))
        .unwrap();
    // 5 ever-minted, 2 live (3 melted) — the aggregate the indexer maintains
    // through the melt/consume path.
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cluster_aggregate(
        &cluster_id,
        &ClusterAggregate {
            total_count: 5,
            live_count: 2,
            owner_count: 2,
            owned_capacity: 200_000_000_000,
            owned_knowledge: 20_000_000_000,
            ..Default::default()
        },
    );
    batch.commit().unwrap();
    // Five spores minted; three later melted. Only the two live spores retain
    // owned capacity, matching the aggregate's live_count and capacity sums.
    store
        .put_cluster_daily_delta(
            &cluster_id,
            20240115,
            &ClusterDailyDelta {
                owned_capacity_delta: 500_000_000_000,
                owned_knowledge_delta: 50_000_000_000,
            },
        )
        .unwrap();
    store
        .put_cluster_daily_delta(
            &cluster_id,
            20240116,
            &ClusterDailyDelta {
                owned_capacity_delta: -300_000_000_000,
                owned_knowledge_delta: -30_000_000_000,
            },
        )
        .unwrap();

    seed_creating_headers(&store);
    let headers = store.clone();
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, &format!("/spore/clusters/{cluster_hex}")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["sporesCount"], 2,
        "detail sporesCount must be live count: {json}"
    );
    // polish lane L (6.3): the cluster states its creating block's time
    assert_created_block_time(&headers, &json);

    let (status, json) = get_json(&app, "/spore/clusters").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let row = json["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["clusterId"] == cluster_hex)
        .expect("cluster row present");
    assert_eq!(
        row["sporesCount"], 2,
        "list sporesCount must be live count: {json}"
    );
    // and so does its row of the list (one header read for the served page)
    assert_created_block_time(&headers, row);
}

#[tokio::test]
async fn test_get_spore_returns_not_found_for_cluster_entry() {
    let store = test_store();
    let cluster_id = [0x44u8; 32];
    let cluster_id_hex = format!("0x{}", hex::encode(cluster_id));

    store
        .put_spore_direct(
            &cluster_id,
            &ObjectEntry {
                unread: None,
                standard: ObjectStandard::SporeCluster,
                collection_id: None,
                token_id: None,
                owner_lock_hash: Some(vec![0x11; 32]),
                name: Some("Test Cluster".to_string()),
                description: None,
                is_live: true,
                created_at_block: 100,
                created_at_tx: vec![0x22; 32],
                extra: ObjectExtra::SporeCluster,
            },
        )
        .unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    // GET /spore/objects/{cluster_id} should return 404
    let request = Request::builder()
        .uri(format!("/api/v1/spore/objects/{}", cluster_id_hex))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // GET /spore/objects/{cluster_id}/activities should also return 404
    let request = Request::builder()
        .uri(format!(
            "/api/v1/spore/objects/{}/activities",
            cluster_id_hex
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

/// Mainnet Spore deployment `0x4a4dce1d…` (data1).
const SPORE_CODE_HASH: [u8; 32] = [
    0x4a, 0x4d, 0xce, 0x1d, 0xf3, 0xdf, 0xff, 0xf7, 0xf8, 0xb2, 0xcd, 0x7d, 0xff, 0x73, 0x03, 0xdf,
    0x3b, 0x61, 0x50, 0xc9, 0x78, 0x8c, 0xb7, 0x5d, 0xcf, 0x67, 0x47, 0x24, 0x71, 0x32, 0xb9, 0xf5,
];

/// One canonical spore cell: output `index` of `tx` at `block`, typed by
/// (`type_code`, data1, `spore_id`) — or untyped with `type_code = None` —
/// live, or consumed by `consumer` = (tx, block) which the tx index also holds.
#[allow(clippy::too_many_arguments)]
fn seed_spore_cell(
    batch: &mut StoreBatch<'_>,
    spore_id: &[u8; 32],
    type_code: Option<[u8; 32]>,
    tx: [u8; 32],
    index: i16,
    block: i64,
    consumer: Option<([u8; 32], i64)>,
) {
    let lock_code = [0x41; 32];
    let lock_args = vec![0x02; 20];
    let cell = LiveCellInfo {
        capacity: 300_00000000,
        lock_code_hash: lock_code,
        lock_hash_type: 1,
        lock_args,
        type_code_hash: (type_code.map(|code| code.to_vec())).map(|hash| hash.try_into().unwrap()),
        type_hash_type: type_code.map(|_| 2),
        type_args: type_code.map(|_| spore_id.to_vec()),
        data_size: 0,
        udt_amount: None,
        data_hash: None,
    };
    let index_tx = |batch: &mut StoreBatch<'_>, hash: [u8; 32], block: i64| {
        batch.put_tx_hash_map(&hash, block, 1);
        batch.put_tx_index(
            block,
            1,
            &TxIndexEntry {
                tx_hash: hash,
                is_cellbase: false,
                timestamp: 1_700_000_000_000 + block,
                inputs_count: 1,
                outputs_count: 4,
                fee: 0,
                tx_size: 200,
                cycles: None,
                semantic_tags: 0,
            },
        );
    };
    index_tx(batch, tx, block);
    batch.put_item_outpoint(ckbadger_store::ItemById::Spore, &tx, index, spore_id);
    match consumer {
        None => batch.put_cell(&tx, index, &cell, block),
        Some((consumer, consumed_at)) => {
            index_tx(batch, consumer, consumed_at);
            // `index_tx` indexes every transaction at tx index 1.
            batch.put_consumed_cell(&tx, index, &cell, block, consumed_at, 1);
        }
    }
}

fn plain_spore_entry(is_live: bool) -> ObjectEntry {
    ObjectEntry {
        unread: None,
        standard: ObjectStandard::Spore,
        collection_id: None,
        token_id: None,
        owner_lock_hash: Some(vec![0xAA; 32]),
        name: None,
        description: None,
        is_live,
        created_at_block: 321,
        created_at_tx: vec![0xBB; 32],
        extra: ObjectExtra::Spore {
            content_type: "image/png".to_string(),
            content_length: 1024,
            media_profile: SporeMediaProfile::default(),
        },
    }
}

/// Review E: `ownedCapacity`/`ownedKnowledge` were one `Option` meaning two
/// things — never computed (every list sent null) and always computed (the
/// detail). Lists no longer carry the fields; the detail carries them as
/// required exact strings.
#[tokio::test]
async fn test_spore_lists_omit_owned_capacity_and_the_detail_requires_it() {
    let store = test_store();
    let spore_id = [0x78u8; 32];
    store
        .put_spore_direct(&spore_id, &plain_spore_entry(true))
        .unwrap();
    store
        .put_spore_daily_delta(
            &spore_id,
            20240115,
            &SporeDailyDelta {
                owned_capacity_delta: 100,
                owned_knowledge_delta: 61,
            },
        )
        .unwrap();
    let mut batch = StoreBatch::new(store.as_ref());
    seed_spore_cell(
        &mut batch,
        &spore_id,
        Some(SPORE_CODE_HASH),
        [0xbb; 32],
        0,
        321,
        None,
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;

    let (status, list) = get_json(&app, "/spore/objects").await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let item = &list["data"][0];
    assert_eq!(
        item["sporeId"],
        format!("0x{}", hex::encode(spore_id)),
        "{list}"
    );
    assert!(item.get("ownedCapacity").is_none(), "{list}");
    assert!(item.get("ownedKnowledge").is_none(), "{list}");

    let (status, detail) =
        get_json(&app, &format!("/spore/objects/0x{}", hex::encode(spore_id))).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["ownedCapacity"], "100", "{detail}");
    assert_eq!(detail["ownedKnowledge"], "61", "{detail}");
}

/// A live spore's deltas sum to its live cell's capacity, so it always has a
/// non-zero history row; none at all is corruption, not a zero.
#[tokio::test]
async fn test_live_spore_without_capacity_history_is_an_error() {
    let store = test_store();
    let spore_id = [0x79u8; 32];
    store
        .put_spore_direct(&spore_id, &plain_spore_entry(true))
        .unwrap();
    let app = create_router(test_config(store)).await;

    let (status, json) =
        get_json(&app, &format!("/spore/objects/0x{}", hex::encode(spore_id))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap_or_default();
    assert!(message.contains(&hex::encode(spore_id)), "{json}");
}

/// A spore created and melted within one UTC+8 day nets to zero that day, and
/// zero-net day rows are not stored: no history is that spore's exact state.
/// It owns 0, said explicitly.
#[tokio::test]
async fn test_melted_spore_without_capacity_history_owns_zero() {
    let store = test_store();
    let spore_id = [0x7au8; 32];
    store
        .put_spore_direct(&spore_id, &plain_spore_entry(false))
        .unwrap();
    let mut batch = StoreBatch::new(store.as_ref());
    seed_spore_cell(
        &mut batch,
        &spore_id,
        Some(SPORE_CODE_HASH),
        [0xbb; 32],
        0,
        321,
        Some(([0xcc; 32], 330)),
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;

    let (status, json) =
        get_json(&app, &format!("/spore/objects/0x{}", hex::encode(spore_id))).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["ownedCapacity"], "0", "{json}");
    assert_eq!(json["ownedKnowledge"], "0", "{json}");
}

/// A melted spore's cell is gone, so its deltas must net to zero; a remainder
/// is corruption reported with the spore, not served as owned capacity.
#[tokio::test]
async fn test_melted_spore_with_a_capacity_remainder_is_an_error() {
    let store = test_store();
    let spore_id = [0x7bu8; 32];
    store
        .put_spore_direct(&spore_id, &plain_spore_entry(false))
        .unwrap();
    store
        .put_spore_daily_delta(
            &spore_id,
            20240115,
            &SporeDailyDelta {
                owned_capacity_delta: 100,
                owned_knowledge_delta: 61,
            },
        )
        .unwrap();
    let app = create_router(test_config(store)).await;

    let (status, json) =
        get_json(&app, &format!("/spore/objects/0x{}", hex::encode(spore_id))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap_or_default()
            .contains(&hex::encode(spore_id)),
        "{json}"
    );
}

#[tokio::test]
async fn redesign_spore_detail_returns_live_outpoint_and_separate_mint() {
    let store = test_store();
    let id = [0x81; 32];
    let live_tx = [0x92; 32];
    store
        .put_spore_direct(&id, &plain_spore_entry(true))
        .unwrap();
    store
        .put_spore_daily_delta(
            &id,
            20240115,
            &SporeDailyDelta {
                owned_capacity_delta: 100,
                owned_knowledge_delta: 61,
            },
        )
        .unwrap();
    let mut batch = StoreBatch::new(&store);
    seed_spore_cell(
        &mut batch,
        &id,
        Some(SPORE_CODE_HASH),
        [0xbb; 32],
        0,
        321,
        Some((live_tx, 400)),
    );
    seed_spore_cell(
        &mut batch,
        &id,
        Some(SPORE_CODE_HASH),
        live_tx,
        1,
        400,
        None,
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, body) = get_json(&app, &format!("/spore/objects/0x{}", hex::encode(id))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["createdAtTx"], format!("0x{}", "bb".repeat(32)));
    assert_eq!(body["txHash"], format!("0x{}", hex::encode(live_tx)));
    assert_eq!(body["outputIndex"], 1);
}

/// OB-2: the detail carries the spore cell's own type script hash (the key
/// Omiga's item page uses). Mainnet Nervape 3x spore 0x51c75ad6… under the
/// `0x4a4dce1d…` data1 deployment hashes to 0x303e7b5e….
#[tokio::test]
async fn spore_detail_serves_its_cell_type_script_hash() {
    let store = test_store();
    let id: [u8; 32] =
        hex::decode("51c75ad6c509e05ec5933e32093a5b32eeab7fe59dbe9ecc05546306002796f2")
            .unwrap()
            .try_into()
            .unwrap();
    store
        .put_spore_direct(&id, &plain_spore_entry(true))
        .unwrap();
    store
        .put_spore_daily_delta(
            &id,
            20240115,
            &SporeDailyDelta {
                owned_capacity_delta: 100,
                owned_knowledge_delta: 61,
            },
        )
        .unwrap();
    let mut batch = StoreBatch::new(store.as_ref());
    seed_spore_cell(
        &mut batch,
        &id,
        Some(SPORE_CODE_HASH),
        [0xbb; 32],
        0,
        321,
        None,
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, body) = get_json(&app, &format!("/spore/objects/0x{}", hex::encode(id))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["typeScriptHash"],
        "0x303e7b5e16db979e24e79690a8f3a3436cffd00e8c60b40e067db097136cc998"
    );
}

/// A melted spore names its last cell's type script — not its first, and not
/// one rebuilt from a known deployment.
#[tokio::test]
async fn melted_spore_detail_uses_its_last_cells_type_script() {
    let store = test_store();
    let id = [0x7cu8; 32];
    store
        .put_spore_direct(&id, &plain_spore_entry(false))
        .unwrap();
    let later_deployment = [0x5d; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    seed_spore_cell(
        &mut batch,
        &id,
        Some(SPORE_CODE_HASH),
        [0xbb; 32],
        0,
        321,
        Some(([0xcc; 32], 330)),
    );
    seed_spore_cell(
        &mut batch,
        &id,
        Some(later_deployment),
        [0xcc; 32],
        2,
        330,
        Some(([0xdd; 32], 340)),
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, body) = get_json(&app, &format!("/spore/objects/0x{}", hex::encode(id))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["typeScriptHash"],
        format!(
            "0x{}",
            hex::encode(compute_script_hash(&later_deployment, 2, &id))
        )
    );
}

#[tokio::test]
async fn spore_detail_without_cell_type_script_is_an_error() {
    let store = test_store();
    let id = [0x7du8; 32];
    store
        .put_spore_direct(&id, &plain_spore_entry(false))
        .unwrap();
    let mut batch = StoreBatch::new(store.as_ref());
    seed_spore_cell(
        &mut batch,
        &id,
        None,
        [0xbb; 32],
        0,
        321,
        Some(([0xcc; 32], 330)),
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, body) = get_json(&app, &format!("/spore/objects/0x{}", hex::encode(id))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    let message = body["message"].as_str().unwrap();
    assert!(
        message.contains(&hex::encode(id)) && message.contains("has no type script"),
        "{message}"
    );
}
