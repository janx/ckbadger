use crate::common::*;

async fn mock_indexed_node_tip(config: &mut AppConfig) -> MockServer {
    let tip = config.store.get_sync_tip_block().unwrap().unwrap().0;
    let rpc = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({"method":"get_tip_block_number"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "result": format!("0x{tip:x}")
        })))
        .mount(&rpc)
        .await;
    config.ckb_rpc_url = rpc.uri();
    rpc
}

#[tokio::test]
async fn network_stats_does_not_report_synced_when_node_tip_rpc_fails() {
    let store = test_store();
    seed_block_headers_at(&store, &[(0, 1_700_000_000_000)]);
    let mut header = store.get_block_header(0).unwrap().unwrap();
    header.compact_target = 0x190d_f964;
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(0, &header);
    batch.commit().unwrap();
    let rpc = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({"method":"get_tip_block_number"}),
        ))
        .respond_with(ResponseTemplate::new(503))
        .mount(&rpc)
        .await;
    let mut config = test_config(store);
    config.ckb_rpc_url = rpc.uri();
    let app = create_router(config).await;
    let (status, json) = get_json(&app, "/statistics/network").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(json["message"]
        .as_str()
        .unwrap()
        .contains("failed to read CKB node tip"));
}

#[tokio::test]
async fn network_transaction_window_uses_effective_time_when_raw_tip_moves_backward() {
    let store = test_store();
    let raw_earlier_ms = 1_700_337_600_000i64; // exact UTC hour
    let effective_ms = raw_earlier_ms + 5_400_000; // next hour + 30 minutes
    seed_block_headers_at(
        &store,
        &[
            (0, raw_earlier_ms),
            (1, effective_ms),
            (2, raw_earlier_ms + 1_800_000),
        ],
    );
    let mut batch = StoreBatch::new(store.as_ref());
    // The tip's raw timestamp moves back an hour, so its effective time stays
    // at the prior block's 21:30 prefix maximum.
    for (number, chain_time_ms) in [(0, raw_earlier_ms), (1, effective_ms), (2, effective_ms)] {
        let mut header = store.get_block_header(number).unwrap().unwrap();
        header.compact_target = 0x190d_f964;
        header.chain_time_ms = chain_time_ms;
        batch.put_block_header(number, &header);
    }
    batch.commit().unwrap();
    for (hour_ms, count) in [(raw_earlier_ms, 13), (raw_earlier_ms + 3_600_000, 7)] {
        store
            .put_hourly_stats(
                &chrono::DateTime::from_timestamp_millis(hour_ms)
                    .unwrap()
                    .format("%Y%m%d%H")
                    .to_string(),
                &HourlyStats {
                    hour: hour_ms / 1000,
                    blocks_count: 1,
                    transactions_count: count,
                    cells_created: 0,
                    cells_consumed: 0,
                    capacity_transferred: 0,
                },
            )
            .unwrap();
    }
    let mut config = test_config(store);
    let _rpc = mock_indexed_node_tip(&mut config).await;
    let app = create_router(config).await;
    let (status, json) = get_json(&app, "/statistics/network").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["transactionsPerDay"], "320");
}

/// Lane rd/api-lock-names, fix round M1: `/statistics/network` states the
/// layout the domain store was built with (`storeLayout`), so the verify
/// check `store_layout_matches_build` sees a skipped re-sync: the stamp's
/// value on a stamped store, `null` on one not stamped.
///
/// Resync fix round NOTE-8: a store stamped with another layout too, so the
/// test tells the stamp read from the store from the build's own number
/// (a route that answered `STORE_LAYOUT` would pass the stamped case alone).
/// The test router opens no store and reads no layout check, so it can show
/// what the route reads; it cannot show what the API serves: `run_api`
/// refuses a store of another layout, or with rows and no stamp, before
/// this route answers (`entry::api_store_readiness`), so in a running API
/// the route meets this build's stamp only, and the verify check sees
/// another one only from an API of the build that wrote it.
#[tokio::test]
async fn network_stats_state_the_store_layout() {
    for stamp in [
        Some(ckbadger_store::STORE_LAYOUT),
        Some(ckbadger_store::STORE_LAYOUT - 1),
        None,
    ] {
        let store = test_store();
        seed_block_headers_at(&store, &[(0, 1_700_337_600_000)]);
        if let Some(stamp) = stamp {
            store.set_store_layout(stamp).unwrap();
        }
        let mut config = test_config(store);
        let _rpc = mock_indexed_node_tip(&mut config).await;
        let app = create_router(config).await;
        let (status, json) = get_json(&app, "/statistics/network").await;
        assert_eq!(status, StatusCode::OK, "{json}");
        match stamp {
            Some(stamp) => assert_eq!(json["storeLayout"], stamp, "{json}"),
            None => assert!(json["storeLayout"].is_null(), "{json}"),
        }
    }
}

#[tokio::test]
async fn test_network_stats_reports_initializing_before_genesis() {
    let store = test_store();
    let mut config = test_config(store);
    config.ckb_network = "testnet".to_string();
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/statistics/network")
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["error"], "initializing");
    assert!(json["message"].as_str().unwrap().contains("block header"));
}

/// A node at `tip`, whatever the store holds.
async fn mock_node_tip(config: &mut AppConfig, tip: i64) -> MockServer {
    let rpc = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({"method":"get_tip_block_number"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "result": format!("0x{tip:x}")
        })))
        .mount(&rpc)
        .await;
    config.ckb_rpc_url = rpc.uri();
    rpc
}

/// Round 5 of lane "rvom harvest, no re-sync" (the owner's word of 2026-11-24, "fix"): with no
/// indexer running for five hours, the store 1,985 blocks behind the node, the home page said
/// "BULK SYNCING…" with a speed and an estimated time, because `syncStatus` was decided from the
/// lag alone and its speed was the last one recorded. It states two facts now, never mixed: how
/// far behind the node the store is (`blocksBehind`) and whether its indexer is writing
/// (`indexer`, read from the runtime status the indexer keeps: a run whose heartbeat is recent, a
/// recorded shutdown, a run marked active whose heartbeat stopped, or no run at all). A speed, an
/// estimated time, "normal" and "bulk" only while it writes and is behind; "synced" only while
/// it writes at the tip; "stalled" whenever it does not write, at any lag.
///
/// The heartbeats are 5 s and an hour old against a bound of 60 s (the bound's two sides are the
/// unit tests' `sync_status` and the store crate's, with the times given); a fresh store (no
/// header, no run) is `test_network_stats_reports_initializing_before_genesis`, unchanged.
#[tokio::test]
async fn network_stats_sync_status_states_the_lag_and_whether_the_indexer_writes() {
    use ckbadger_store::types::RuntimeStatus;
    const SYNCED: i64 = 1_000;
    const EMA: f64 = 39.17;
    let now = chrono::Utc::now().timestamp();
    let recent = now - 5;
    let long_ago = now - 3_600;
    let run = |active: bool| RuntimeStatus {
        active_run_id: active.then(|| "run-7".to_string()),
        last_run_id: Some("run-7".to_string()),
        run_started_at: long_ago - 600,
        last_heartbeat_block: SYNCED,
        last_heartbeat_target_block: SYNCED,
        last_heartbeat_stage: Some("tip_sync".to_string()),
        ..Default::default()
    };
    let states: Vec<(&str, RuntimeStatus, serde_json::Value)> = vec![
        (
            "running",
            RuntimeStatus {
                last_heartbeat_at: recent,
                ..run(true)
            },
            serde_json::json!({"state": "running", "heartbeatAt": recent}),
        ),
        (
            "stopped",
            RuntimeStatus {
                last_heartbeat_at: long_ago,
                last_shutdown_at: long_ago,
                last_shutdown_reason: Some("run_completed".to_string()),
                last_exit_code: Some(0),
                ..run(false)
            },
            serde_json::json!({
                "state": "stopped", "stoppedAt": long_ago, "reason": "run_completed", "exitCode": 0
            }),
        ),
        (
            "silent",
            RuntimeStatus {
                last_heartbeat_at: long_ago,
                ..run(true)
            },
            serde_json::json!({"state": "silent", "heartbeatAt": long_ago}),
        ),
        (
            "no run recorded",
            RuntimeStatus::default(),
            serde_json::json!({"state": "none"}),
        ),
    ];
    // every case answered before the verdict, so a failure shows them all
    let mut wrong = Vec::new();
    for (name, runtime, indexer) in states {
        for lag in [0i64, 150, 2_000] {
            let store = test_store();
            seed_block_headers_at(&store, &[(SYNCED, 1_700_337_600_000)]);
            store
                .update_sync_status(|s| {
                    s.tip_block_number = SYNCED;
                    s.sync_ema_rate = Some(EMA);
                })
                .unwrap();
            store.set_runtime_status(&runtime).unwrap();
            let tip = SYNCED + lag;
            let mut config = test_config(store);
            let _rpc = mock_node_tip(&mut config, tip).await;
            let app = create_router(config).await;
            let (status, json) = get_json(&app, "/statistics/network").await;
            assert_eq!(status, StatusCode::OK, "{name}, {lag} behind: {json}");

            let writing = name == "running";
            let (mode, eta) = match lag {
                _ if !writing => ("stalled", None),
                0 => ("synced", None),
                150 => ("normal", Some("4s")),
                _ => ("bulk", Some("51s")),
            };
            let speed = eta.map(|_| EMA);
            let expected = serde_json::json!({
                "isSyncing": eta.is_some(),
                "syncedBlock": SYNCED,
                "tipBlock": tip,
                "blocksBehind": lag,
                "progress": (SYNCED as f64 / tip as f64 * 100.0).min(100.0),
                "estimatedTime": eta,
                "chartDataMayBeIncomplete": lag > 1_000,
                "blocksPerSecond": speed,
                "emaBlocksPerSecond": speed,
                "txsPerSecond": null,
                "emaTxsPerSecond": null,
                "syncMode": mode,
                "startedAt": null,
                "elapsedTime": null,
                "totalTime": null,
                "indexer": indexer,
            });
            if json["syncStatus"] != expected {
                wrong.push(format!(
                    "{name}, {lag} behind: answered {}\n  expected {expected}",
                    json["syncStatus"]
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[tokio::test]
async fn test_network_stats_rejects_zero_difficulty_for_existing_tip() {
    let store = test_store();
    seed_block_headers_at(&store, &[(0, 1_700_000_000_000)]);
    let mut header = store.get_block_header(0).unwrap().unwrap();
    header.compact_target = 0;
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(0, &header);
    batch.commit().unwrap();
    let mut config = test_config(store);
    let _rpc = mock_indexed_node_tip(&mut config).await;
    let app = create_router(config).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/statistics/network")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert!(String::from_utf8_lossy(&body).contains("zero difficulty"));
}

#[tokio::test]
async fn test_network_stats_reports_unknown_averages_with_one_header() {
    let store = test_store();
    seed_block_headers_at(&store, &[(0, 1_700_000_000_000)]);
    let mut header = store.get_block_header(0).unwrap().unwrap();
    header.compact_target = 0x190df964;
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(0, &header);
    batch.commit().unwrap();
    let mut config = test_config(store);
    let _rpc = mock_indexed_node_tip(&mut config).await;
    let app = create_router(config).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/statistics/network")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json: serde_json::Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert!(json["avgBlockTime"].is_null(), "{json}");
    assert!(json["estimatedEpochTime"].is_null(), "{json}");
    assert!(json["tps"].is_null(), "{json}");
    assert!(json["transactionsPerMinute"].is_null(), "{json}");
    assert!(json["transactionsPerDay"].is_null(), "{json}");
}

/// Review finding 12 (D10): `/statistics/network` names its tip block's hash
/// and transaction count, from the tip header it already reads, so a page
/// showing the tip needs no `/blocks/{n}` request of its own. Both fields are
/// the ones `/blocks/{latestBlock}` serves for that block.
#[tokio::test]
async fn network_stats_name_the_tip_blocks_hash_and_transaction_count() {
    let store = test_store();
    seed_block_headers_at(
        &store,
        &[(499, 1_700_000_000_000), (500, 1_700_000_010_000)],
    );
    let mut header = store.get_block_header(500).unwrap().unwrap();
    header.hash = vec![0x5a; 32];
    header.transactions_count = 3;
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(500, &header);
    batch.commit().unwrap();
    let mut config = test_config(store);
    let rpc = mock_indexed_node_tip(&mut config).await;
    // Block 500 is not finalized yet: `/blocks/500` serves no reward.
    mount_block_economic_state_not_finalized(&rpc).await;
    let app = create_router(attach_block_evidence(config, &[500])).await;

    let (status, stats) = get_json(&app, "/statistics/network").await;
    assert_eq!(status, StatusCode::OK, "{stats}");
    assert_eq!(stats["latestBlock"], 500);
    assert_eq!(stats["latestBlockHash"], format!("0x{}", "5a".repeat(32)));
    assert_eq!(stats["latestBlockTransactionsCount"], 3);

    let (status, block) = get_json(&app, "/blocks/500").await;
    assert_eq!(status, StatusCode::OK, "{block}");
    assert_eq!(stats["latestBlockHash"], block["hash"]);
    assert_eq!(
        stats["latestBlockTransactionsCount"],
        block["transactionsCount"]
    );
}

/// Ask 5 (the owner, 2026-11-27): the tip a page shows (the status line, the header strip, the
/// first page of `/blocks` and `/transactions`, all read from this answer every 10 s) trails the
/// indexer by at most the answer's cache life plus that interval, and the life is 5 s (it was
/// 10 s, so ~20 s behind at worst). Within its life the answer is the one computed: a block
/// written meanwhile is not in it. Five seconds after it was computed, the next request computes
/// it again and names the new tip. The 5 s is written here, not read from the constant, so a
/// longer life fails the test. With `--nocapture` it prints what the uncached and the cached
/// answers took on this store.
#[tokio::test]
async fn network_stats_answer_names_a_new_tip_five_seconds_after_it_was_computed() {
    const LIFE: std::time::Duration = std::time::Duration::from_secs(5);
    let store = test_store();
    seed_block_headers_at(
        &store,
        &[(499, 1_700_000_000_000), (500, 1_700_000_010_000)],
    );
    let mut config = test_config(store.clone());
    let _rpc = mock_node_tip(&mut config, 501).await;
    let app = create_router(config).await;

    let started = std::time::Instant::now();
    let (status, first) = get_json(&app, "/statistics/network").await;
    let uncached = started.elapsed();
    // The answer was cached before this instant, so it has expired 5 s after it.
    let answered = std::time::Instant::now();
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["latestBlock"], 500, "{first}");

    seed_block_headers_at(&store, &[(501, 1_700_000_020_000)]);
    let cached_started = std::time::Instant::now();
    let (status, within) = get_json(&app, "/statistics/network").await;
    let cached = cached_started.elapsed();
    assert_eq!(status, StatusCode::OK, "{within}");
    assert!(
        started.elapsed() < LIFE,
        "the test's premise: the second request came within 5 s of the first ({:?})",
        started.elapsed()
    );
    assert_eq!(
        within["latestBlock"], 500,
        "within its life the answer is the cached one: {within}"
    );

    tokio::time::sleep_until(tokio::time::Instant::from_std(
        answered + LIFE + std::time::Duration::from_millis(50),
    ))
    .await;
    let (status, after) = get_json(&app, "/statistics/network").await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(
        after["latestBlock"], 501,
        "5 s after it was computed the answer is computed again: {after}"
    );
    println!(
        "network stats on the test store: uncached answer {} us, cached answer {} us",
        uncached.as_micros(),
        cached.as_micros()
    );
}

/// The tip's header with its epoch set to `(number, index, length)`, as the indexer stores it.
fn set_epoch(store: &CkbadgerStore, block: i64, (number, index, length): (i64, i32, i32)) {
    let mut header = store.get_block_header(block).unwrap().unwrap();
    header.compact_target = 0x190d_f964;
    header.epoch_number = number;
    header.epoch_index = index;
    header.epoch_length = length;
    let mut batch = StoreBatch::new(store);
    batch.put_block_header(block, &header);
    batch.commit().unwrap();
}

/// Regression: a chain whose tip is genesis (a fresh local chain that has mined nothing) answered
/// 500 "invalid epoch progress on block 0: index=0, length=0". CKB builds the genesis header with
/// the zero epoch (`build_genesis`: `EpochNumberWithFraction::new_unchecked(0, 0, 0)`): the
/// handler serves what the header states and no estimate (the header states no length).
#[tokio::test]
async fn network_stats_serves_the_genesis_tips_zero_epoch() {
    let store = test_store();
    seed_block_headers_at(&store, &[(0, 1_573_852_190_812)]);
    set_epoch(&store, 0, (0, 0, 0));
    let mut config = test_config(store);
    let _rpc = mock_indexed_node_tip(&mut config).await;
    let app = create_router(config).await;
    let (status, json) = get_json(&app, "/statistics/network").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["latestBlock"], 0);
    assert_eq!(json["epoch"], "0(0/0)");
    assert!(json["estimatedEpochTime"].is_null(), "{json}");
}

/// The zero epoch is the genesis header's alone: on any later tip it is a decode or write bug.
#[tokio::test]
async fn network_stats_refuses_the_zero_epoch_after_genesis() {
    let store = test_store();
    seed_block_headers_at(&store, &[(0, 1_573_852_190_812), (1, 1_573_852_285_428)]);
    set_epoch(&store, 0, (0, 0, 0));
    set_epoch(&store, 1, (0, 0, 0));
    let mut config = test_config(store);
    let _rpc = mock_indexed_node_tip(&mut config).await;
    let app = create_router(config).await;
    let (status, json) = get_json(&app, "/statistics/network").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .contains("block 1: epoch 0(0/0) is the genesis header's alone"),
        "{json}"
    );
}

#[tokio::test]
async fn test_network_stats_rejects_corrupt_sync_progress() {
    let store = test_store();
    seed_block_headers_at(&store, &[(0, 1_700_000_000_000)]);
    let mut header = store.get_block_header(0).unwrap().unwrap();
    header.compact_target = 0x190df964;
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(0, &header);
    batch.commit().unwrap();
    store.put_sync_progress(b"not-json").unwrap();
    let mut config = test_config(store);
    let _rpc = mock_indexed_node_tip(&mut config).await;
    let app = create_router(config).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/statistics/network")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert!(String::from_utf8_lossy(&body).contains("invalid sync progress"));
}

#[tokio::test]
async fn test_network_stats_allows_zero_chain_time_span_without_a_rate() {
    let store = test_store();
    seed_block_headers_at(&store, &[(0, 1_700_000_000_000), (1, 1_700_000_000_000)]);
    let mut batch = StoreBatch::new(store.as_ref());
    for number in 0..=1 {
        let mut header = store.get_block_header(number).unwrap().unwrap();
        header.compact_target = 0x190df964;
        batch.put_block_header(number, &header);
    }
    batch.commit().unwrap();
    let mut config = test_config(store);
    let _rpc = mock_indexed_node_tip(&mut config).await;
    let app = create_router(config).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/statistics/network")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json: serde_json::Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(json["avgBlockTime"], "0.00s");
    assert_eq!(json["estimatedEpochTime"], "0s");
    assert!(json["hashRate"].is_null());
}

#[tokio::test]
async fn test_network_stats_rejects_invalid_tip_timestamp() {
    let store = test_store();
    seed_block_headers_at(&store, &[(0, i64::MAX)]);
    let mut header = store.get_block_header(0).unwrap().unwrap();
    header.compact_target = 0x190df964;
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(0, &header);
    batch.commit().unwrap();
    let mut config = test_config(store);
    let _rpc = mock_indexed_node_tip(&mut config).await;
    let app = create_router(config).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/statistics/network")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert!(
        String::from_utf8_lossy(&body)
            .contains("invalid timestamp on sync tip block 0: 9223372036854775807 ms"),
        "{}",
        String::from_utf8_lossy(&body)
    );
}

#[tokio::test]
async fn test_knowledge_size_chart_rejects_missing_complete_day_dao_snapshot() {
    let store = test_store();
    seed_genesis_baseline(&store);
    store
        .put_daily_stats(
            "20260101",
            &DailyStats {
                knowledge_size: Some(100),
                ..Default::default()
            },
        )
        .unwrap();
    seed_tip_block_on_utc8_day(&store, 40, "2026-01-03");
    let app = create_router(test_config(store)).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/charts/knowledge-size")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert!(String::from_utf8_lossy(&body)
        .contains("missing DAO daily snapshot for complete knowledge-size date 2026-01-01"));
}

#[tokio::test]
async fn test_uncle_rate_rejects_zero_block_daily_row() {
    let store = test_store();
    store
        .put_daily_block_stats(
            "20260101",
            &DailyBlockStats {
                difficulty_sum: 0,
                block_count: 0,
                total_uncles: 1,
            },
        )
        .unwrap();
    seed_tip_block_on_utc8_day(&store, 40, "2026-01-03");
    let app = create_router(test_config(store)).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/charts/uncle-rate")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert!(String::from_utf8_lossy(&body)
        .contains("daily block stats for 20260101 has invalid block_count=0"));
}

#[tokio::test]
async fn test_hardforks_endpoint_returns_default_timeline() {
    let store = test_store();
    let mut config = test_config(store);
    let rpc = MockServer::start().await;
    mount_consensus_rpc(&rpc, mainnet_get_consensus_result()).await;
    config.ckb_rpc_url = rpc.uri();
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/hardforks")
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(json["network"], "mainnet");
    if let Ok(dir) = std::env::var("D7_FIXTURE_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            std::path::Path::new(&dir).join("hardforks-mainnet.json"),
            serde_json::to_vec_pretty(&json).unwrap(),
        )
        .unwrap();
    }
    assert_eq!(json["tipEpoch"], 0);
    assert_eq!(json["tipBlock"], 0);
    // R-10: no indexed header yet, so neither end of the timeline is known.
    assert!(json["genesisTimestampMs"].is_null(), "{json}");
    assert!(json["tipTimestampMs"].is_null(), "{json}");
    assert!(json["events"].as_array().unwrap().len() >= 2);
    assert_eq!(json["events"][0]["status"], "upcoming");
    assert_eq!(json["events"][1]["status"], "upcoming");
    assert_eq!(json["consensusFeatures"].as_array().unwrap().len(), 9);
    assert!(json["consensusFeatures"]
        .as_array()
        .unwrap()
        .iter()
        .any(|feature| feature["rfc"] == "0032" && feature["activationEpoch"] == 5414));
    assert!(json["scriptDeployments"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn hardforks_exposes_earliest_indexed_code_cell_per_named_script_version() {
    let store = test_store();
    let family_id = "known-lock";
    let version_hash = vec![0x33; 32];
    let second_version_hash = vec![0x22; 32];
    let early_tx = vec![0x55; 32];
    let later_same_block_tx = vec![0x44; 32];
    let later_tx = vec![0x66; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        family_id,
        &ScriptFamilyInfo {
            family_id: family_id.into(),
            name: "Known Lock".into(),
            versions_count: 2,
            ..Default::default()
        },
    );
    batch.put_script_version(
        &version_hash,
        &ScriptVersionInfo {
            version_hash: version_hash.clone(),
            family_id: Some(family_id.into()),
            name: Some("Known Lock v2".into()),
            // Registered in two forms: by data1 hash and by Type ID.
            registered_references: vec![(version_hash.clone(), 2), (vec![0x99; 32], 1)],
            ..Default::default()
        },
    );
    batch.put_script_version(
        &second_version_hash,
        &ScriptVersionInfo {
            version_hash: second_version_hash.clone(),
            family_id: Some(family_id.into()),
            name: Some("Known Lock v3".into()),
            ..Default::default()
        },
    );
    // A store with an indexed tip has its genesis header (R-10 reads it).
    batch.put_block_header(
        0,
        &CachedBlockHeader {
            hash: vec![0xee; 32],
            timestamp: 1_573_852_190_812,
            epoch_number: 0,
            epoch_index: 0,
            epoch_length: 1000,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_573_852_190_812,
        },
    );
    for (block, tx_index, tx, timestamp) in [
        (10, 0, &early_tx, 1_700_000_000_000i64),
        (10, 1, &later_same_block_tx, 1_700_000_000_000i64),
        (11, 0, &later_tx, 1_700_000_600_000i64),
    ] {
        batch.put_block_header(
            block,
            &CachedBlockHeader {
                hash: vec![block as u8; 32],
                timestamp,
                epoch_number: 42,
                epoch_index: 0,
                epoch_length: 1800,
                dao: vec![0; 32],
                transactions_count: if block == 10 { 2 } else { 1 },
                uncles_count: 0,
                proposals_count: 0,
                compact_target: 0,
                miner_lock_hash: None,
                cycles: None,
                chain_time_ms: timestamp,
            },
        );
        let code_hash = if tx_index == 1 && block == 10 {
            &second_version_hash
        } else {
            &version_hash
        };
        batch.put_cell(
            tx,
            0,
            &LiveCellInfo {
                capacity: 10_000_000_000,
                lock_code_hash: [0x20; 32],
                lock_hash_type: 1,
                lock_args: vec![],
                type_code_hash: None,
                type_hash_type: None,
                type_args: None,
                data_size: 32,
                udt_amount: None,
                data_hash: Some(code_hash.clone().try_into().unwrap()),
            },
            block,
        );
        batch.put_cell_by_data_hash(
            code_hash,
            block,
            tx,
            0,
            code_cell_place(u32::try_from(tx_index).unwrap(), timestamp),
        );
        batch.put_tx_hash_map(tx, block, tx_index);
        batch.put_tx_index(
            block,
            tx_index,
            &TxIndexEntry {
                tx_hash: tx.as_slice().try_into().unwrap(),
                is_cellbase: false,
                timestamp,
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

    let mut config = test_config(store.clone());
    let rpc = MockServer::start().await;
    mount_consensus_rpc(&rpc, mainnet_get_consensus_result()).await;
    config.ckb_rpc_url = rpc.uri();
    let app = create_router(config).await;
    let (status, body) = get_json(&app, "/hardforks").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let marks = body["scriptDeployments"].as_array().unwrap();
    assert_eq!(
        marks.len(),
        2,
        "one mark per version, even when one has two code cells"
    );
    assert_eq!(marks[0]["familyName"], "Known Lock");
    // Re-pinned (lane I6B): a version's name is its family's
    // (`utils::version_words`), and the rows' own copies are not read. The
    // re-pin follows that rule: a copy that differs from its family's name is
    // a state a rename makes (a Type ID lineage version keeps the words it
    // was born with, and label import renames the family row only), so it is
    // not a broken fixture; the names "Known Lock v2" / "v3" stand for such
    // copies.
    assert_eq!(marks[0]["versionName"], "Known Lock");
    assert_eq!(
        marks[0]["versionHash"],
        format!("0x{}", hex::encode(&version_hash))
    );
    assert_eq!(
        marks[0]["codeCellTxHash"],
        format!("0x{}", hex::encode(early_tx))
    );
    assert_eq!(marks[0]["codeCellOutputIndex"], 0);
    assert_eq!(marks[0]["txIndex"], 0);
    assert_eq!(marks[0]["blockNumber"], 10);
    assert_eq!(marks[0]["timestampMs"], 1_700_000_000_000i64);
    assert_eq!(marks[0]["epochNumber"], 42);
    // CH-40 / CH-42: the hash types the version is registered under, VM lane order.
    assert_eq!(marks[0]["hashTypes"], serde_json::json!(["type", "data1"]));
    assert_eq!(marks[1]["hashTypes"], serde_json::json!([]));
    assert_eq!(marks[1]["versionName"], "Known Lock");
    assert_eq!(
        marks[1]["versionHash"],
        format!("0x{}", hex::encode(&second_version_hash))
    );
    assert_eq!(
        marks[1]["codeCellTxHash"],
        format!("0x{}", hex::encode(&later_same_block_tx))
    );
    assert_eq!(marks[1]["blockNumber"], 10);
    assert_eq!(marks[1]["txIndex"], 1);
    if let Ok(dir) = std::env::var("D7_FIXTURE_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            std::path::Path::new(&dir).join("hardforks-deployments.json"),
            serde_json::to_vec_pretty(&body).unwrap(),
        )
        .unwrap();
    }
    let stale_tx = vec![0x77; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(
        &stale_tx,
        0,
        &LiveCellInfo {
            capacity: 10_000_000_000,
            lock_code_hash: [0x20; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 32,
            udt_amount: None,
            data_hash: Some([0x99; 32]),
        },
        12,
    );
    batch.put_cell_by_data_hash(
        &version_hash,
        12,
        &stale_tx,
        0,
        ckbadger_store::CodeCellPlace {
            tx_index: 0,
            timestamp_ms: 0,
        },
    );
    batch.commit().unwrap();
    // Lane "scripts list": the marker is read from the code index alone, the
    // first block's rows of each version; a later row whose cell carries
    // another binary moves no marker, and the row's cell is no longer read on
    // a request. That a row's cell carries the key's binary is held against
    // the chain by verify (`code_index_values_match_chain`, its fault test
    // `code_index_check_finds_a_row_whose_cell_carries_another_binary`).
    let (status, after) = get_json(&app, "/hardforks").await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(
        after["scriptDeployments"], body["scriptDeployments"],
        "a later code index row moves no first deployment"
    );
}

/// The Type ID type script of the fixtures' binding tests: `type`, TYPE_ID's
/// code hash, `args`; its hash is the reference a script names by `type`.
fn type_id_script(args: &[u8]) -> ([u8; 32], Vec<u8>) {
    let code_hash: [u8; 32] =
        hex::decode("00000000000000000000000000000000000000000000000000545950455f4944")
            .unwrap()
            .try_into()
            .unwrap();
    (code_hash, args.to_vec())
}

/// One indexed block of the binding fixtures: its header (`timestamp`, `epoch`).
fn put_binding_fixture_header(batch: &mut StoreBatch, block: i64, timestamp: i64, epoch: i64) {
    batch.put_block_header(
        block,
        &CachedBlockHeader {
            hash: vec![block as u8; 32],
            timestamp,
            epoch_number: epoch,
            epoch_index: 0,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: 4,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: timestamp,
        },
    );
}

/// One code cell of the binding fixtures: `binary` at `tx:output`, created by
/// the transaction at `tx_index` of `block`, under `type_script` or none.
#[allow(clippy::too_many_arguments)]
fn put_binding_fixture_code_cell(
    batch: &mut StoreBatch,
    binary: &[u8],
    block: i64,
    tx: &[u8],
    tx_index: u32,
    output: i16,
    timestamp: i64,
    type_script: Option<&([u8; 32], Vec<u8>)>,
) {
    batch.put_cell(
        tx,
        output,
        &LiveCellInfo {
            capacity: 10_000_000_000,
            lock_code_hash: [0x20; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: type_script.map(|(code_hash, _)| *code_hash),
            type_hash_type: type_script.map(|_| 1),
            type_args: type_script.map(|(_, args)| args.clone()),
            data_size: 32,
            udt_amount: None,
            data_hash: Some(binary.try_into().unwrap()),
        },
        block,
    );
    batch.put_cell_by_data_hash(
        binary,
        block,
        tx,
        output,
        code_cell_place(tx_index, timestamp),
    );
}

/// Polish lane H3 (board 6, ask 1, (a)): the `type` lane is the chain's. A
/// known version stands on it at each block where it was bound to a Type ID,
/// read from the store's own record (`ScriptVersionInfo.type_id_deployments`,
/// written inline by the indexer and undone with its block), each binding with
/// the code cell that made it: its transaction, its block's time and epoch. A
/// version bound twice has two bindings; a version the registry declares under
/// no hash type has a lane once it is bound; a version the registry declares
/// under `type` by a reference that is no Type ID (a generic type script) has
/// no binding. The `type` lane counts the versions with a binding (it counted
/// the registry's `type` declarations: here three, the bound ones are two).
#[tokio::test]
async fn hardforks_places_a_known_version_at_each_block_it_was_bound_to_a_type_id() {
    let store = test_store();
    let family_id = "bound-lock";
    let type_id = type_id_script(&[0x01; 32]);
    let type_id_hash = ckbadger_common::script_hash(&type_id.0, 1, &type_id.1).to_vec();
    // a generic type script (not TYPE_ID): a `type` reference with no binding
    let generic = ([0x6e; 32], vec![0x02; 8]);
    let generic_hash = ckbadger_common::script_hash(&generic.0, 1, &generic.1).to_vec();
    let other_generic_hash = vec![0x6f; 32];
    let (v1, v2, v3, v4) = (
        vec![0x31; 32],
        vec![0x32; 32],
        vec![0x33; 32],
        vec![0x34; 32],
    );
    let (tx_a, tx_b, tx_c, tx_copy, tx_g, tx_h) = (
        vec![0xa1; 32],
        vec![0xb1; 32],
        vec![0xc1; 32],
        vec![0xd1; 32],
        vec![0xe1; 32],
        vec![0xf1; 32],
    );
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        family_id,
        &ScriptFamilyInfo {
            family_id: family_id.into(),
            name: "Bound Lock".into(),
            versions_count: 4,
            ..Default::default()
        },
    );
    for (version, name, registered, bindings) in [
        // registered by its Type ID; bound at 10, then again at 30 after v2
        (
            &v1,
            "Bound Lock v1",
            vec![(type_id_hash.clone(), 1u8)],
            vec![(type_id_hash.clone(), 10i64), (type_id_hash.clone(), 30)],
        ),
        // registered under no hash type, bound at 20
        (
            &v2,
            "Bound Lock v2",
            vec![],
            vec![(type_id_hash.clone(), 20)],
        ),
        // registered by `type` through generic type scripts: never bound
        (
            &v3,
            "Bound Lock v3",
            vec![(generic_hash.clone(), 1)],
            vec![],
        ),
        (
            &v4,
            "Bound Lock v4",
            vec![(other_generic_hash.clone(), 1)],
            vec![],
        ),
    ] {
        batch.put_script_version(
            version,
            &ScriptVersionInfo {
                version_hash: version.clone(),
                family_id: Some(family_id.into()),
                name: Some(name.into()),
                registered_references: registered,
                type_id_deployments: bindings,
                ..Default::default()
            },
        );
    }
    for (block, timestamp, epoch) in [
        (0, 1_573_852_190_812i64, 0i64),
        (10, 1_600_000_000_000, 7),
        (12, 1_600_000_100_000, 7),
        (15, 1_600_000_200_000, 8),
        (20, 1_650_000_000_000, 9),
        (30, 1_700_000_000_000, 11),
    ] {
        put_binding_fixture_header(&mut batch, block, timestamp, epoch);
    }
    // v1 under the Type ID at 10 (the block's second transaction), a plain
    // copy of it earlier in the same block (its first transaction, no type
    // script: no binding, so the pairing must read which of the two is under
    // the Type ID), under the Type ID again at 30 (output 2 of the block's
    // first transaction)
    put_binding_fixture_code_cell(
        &mut batch,
        &v1,
        10,
        &tx_a,
        1,
        0,
        1_600_000_000_000,
        Some(&type_id),
    );
    put_binding_fixture_code_cell(&mut batch, &v1, 10, &tx_copy, 0, 0, 1_600_000_000_000, None);
    put_binding_fixture_code_cell(
        &mut batch,
        &v1,
        30,
        &tx_c,
        0,
        2,
        1_700_000_000_000,
        Some(&type_id),
    );
    put_binding_fixture_code_cell(
        &mut batch,
        &v2,
        20,
        &tx_b,
        3,
        1,
        1_650_000_000_000,
        Some(&type_id),
    );
    put_binding_fixture_code_cell(
        &mut batch,
        &v3,
        15,
        &tx_g,
        0,
        0,
        1_600_000_200_000,
        Some(&generic),
    );
    put_binding_fixture_code_cell(&mut batch, &v4, 15, &tx_h, 1, 0, 1_600_000_200_000, None);
    batch.commit().unwrap();

    let mut config = test_config(store);
    let rpc = MockServer::start().await;
    mount_consensus_rpc(&rpc, mainnet_get_consensus_result()).await;
    config.ckb_rpc_url = rpc.uri();
    let app = create_router(config).await;
    let (status, body) = get_json(&app, "/hardforks").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // fix round 2 (READ-H3-2 R3): `/hardforks/events` answers the head of
    // `/hardforks`, field for field, from the one computation
    let (status, events) = get_json(&app, "/hardforks/events").await;
    assert_eq!(status, StatusCode::OK, "{events}");
    let head_keys = [
        "network",
        "tipEpoch",
        "tipBlock",
        "events",
        "consensusFeatures",
    ];
    let mut keys: Vec<&str> = events
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    let mut expected = head_keys.to_vec();
    expected.sort_unstable();
    assert_eq!(keys, expected, "{events}");
    for key in head_keys {
        assert_eq!(events[key], body[key], "{key}: {events} vs {body}");
    }
    let hex32 = |bytes: &[u8]| format!("0x{}", hex::encode(bytes));
    let binding =
        |block: i64, timestamp: i64, epoch: i64, tx: &[u8], tx_index: i64, output: i64| {
            serde_json::json!({
                "typeIdHash": hex32(&type_id_hash),
                "blockNumber": block,
                "timestampMs": timestamp,
                "epochNumber": epoch,
                "txHash": hex32(tx),
                "txIndex": tx_index,
                "outputIndex": output,
                // fix round (READ-H3 H7): the registry names T1 for the
                // family (v1's registered form), so each binding says so
                "registeredForFamily": true,
            })
        };
    let marks = body["scriptDeployments"].as_array().unwrap();
    let of = |version: &[u8]| {
        marks
            .iter()
            .find(|mark| mark["versionHash"] == hex32(version))
            .unwrap_or_else(|| panic!("no mark for {}: {body}", hex32(version)))
    };
    assert_eq!(
        of(&v1)["typeIdBindings"],
        serde_json::json!([
            binding(10, 1_600_000_000_000, 7, &tx_a, 1, 0),
            binding(30, 1_700_000_000_000, 11, &tx_c, 0, 2),
        ]),
        "a version bound twice has two bindings, in chain order: {body}"
    );
    assert_eq!(
        of(&v2)["typeIdBindings"],
        serde_json::json!([binding(20, 1_650_000_000_000, 9, &tx_b, 3, 1)]),
        "{body}"
    );
    assert_eq!(of(&v2)["hashTypes"], serde_json::json!([]), "{body}");
    for unbound in [&v3, &v4] {
        assert_eq!(
            of(unbound)["typeIdBindings"],
            serde_json::json!([]),
            "{body}"
        );
        assert_eq!(
            of(unbound)["hashTypes"],
            serde_json::json!(["type"]),
            "{body}"
        );
    }
    assert_eq!(body["hashTypeLanes"][0]["hashType"], "type", "{body}");
    assert_eq!(
        body["hashTypeLanes"][0]["knownVersions"], 2,
        "the type lane counts the versions bound to a Type ID: {body}"
    );
}

/// Polish lane H3, fix round (READ-H3 H1, the blocker): a dot is a binding
/// only where the Type ID STARTS running the version. The store's
/// `type_id_deployments` gets an entry every time a Type ID's code cell is
/// created, also when the same code is re-created to change the cell's lock
/// or capacity; the first round sent each entry as a binding. Under one Type
/// ID, in chain order (block, transaction index): v1 at 10 (its first code: a
/// binding), v1 at 12 re-created by the transaction that consumed the cell of
/// 10 (no binding), v2 at 15 (a change: a binding), a version of no family at
/// 17, v1 at 20 (a return to an earlier version: a binding), v1 at 30 after
/// the Type ID cell of 20 was consumed at 25 by a transaction that left no
/// code cell (the Type ID ran no code in between: a binding), v1 at 32
/// re-created by the transaction that consumed the cell of 30 (no binding).
#[tokio::test]
async fn hardforks_draws_a_binding_only_where_the_type_id_starts_running_the_version() {
    let store = test_store();
    let type_id = type_id_script(&[0x0b; 32]);
    let type_id_hash = ckbadger_common::script_hash(&type_id.0, 1, &type_id.1).to_vec();
    let (v1, v2, unknown) = (vec![0x61; 32], vec![0x62; 32], vec![0x63; 32]);
    let tx = |block: u8| vec![block; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        "upgraded",
        &ScriptFamilyInfo {
            family_id: "upgraded".into(),
            name: "Upgraded Lock".into(),
            versions_count: 2,
            ..Default::default()
        },
    );
    for (version, family, entries) in [
        (&v1, Some("upgraded"), vec![10i64, 12, 20, 30, 32]),
        (&v2, Some("upgraded"), vec![15]),
        (&unknown, None, vec![17]),
    ] {
        batch.put_script_version(
            version,
            &ScriptVersionInfo {
                version_hash: version.clone(),
                family_id: family.map(str::to_string),
                name: family.map(|_| "Upgraded Lock".to_string()),
                type_id_deployments: entries
                    .into_iter()
                    .map(|block| (type_id_hash.clone(), block))
                    .collect(),
                ..Default::default()
            },
        );
    }
    put_binding_fixture_header(&mut batch, 0, 1_573_852_190_812, 0);
    for (block, version, tx_index) in [
        (10i64, &v1, 0u32),
        (12, &v1, 1),
        (15, &v2, 0),
        (17, &unknown, 0),
        (20, &v1, 0),
        (30, &v1, 0),
        (32, &v1, 2),
    ] {
        let timestamp = 1_600_000_000_000 + block * 1_000;
        put_binding_fixture_header(&mut batch, block, timestamp, block);
        put_binding_fixture_code_cell(
            &mut batch,
            version,
            block,
            &tx(block as u8),
            tx_index,
            0,
            timestamp,
            Some(&type_id),
        );
    }
    // the consumptions that decide a same-version successor: 10's cell by 12's
    // transaction, 20's by a transaction at 25, 30's by 32's transaction
    for (created, consumed_at, consumer_index) in [(10i64, 12i64, 1i32), (20, 25, 0), (30, 32, 2)] {
        batch.put_consumed_cell_meta(&tx(created as u8), 0, created, consumed_at, consumer_index);
    }
    batch.commit().unwrap();

    let mut config = test_config(store);
    let rpc = MockServer::start().await;
    mount_consensus_rpc(&rpc, mainnet_get_consensus_result()).await;
    config.ckb_rpc_url = rpc.uri();
    let app = create_router(config).await;
    let (status, body) = get_json(&app, "/hardforks").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let blocks_of = |version: &[u8]| -> Vec<i64> {
        body["scriptDeployments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|mark| mark["versionHash"] == format!("0x{}", hex::encode(version)))
            .unwrap_or_else(|| panic!("no mark for 0x{}: {body}", hex::encode(version)))
            ["typeIdBindings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|binding| binding["blockNumber"].as_i64().unwrap())
            .collect()
    };
    assert_eq!(blocks_of(&v1), vec![10, 20, 30], "{body}");
    assert_eq!(blocks_of(&v2), vec![15], "{body}");
    // (READ-H3 H7) the family registers no Type ID: no binding is to one the
    // registry names for it
    for mark in body["scriptDeployments"].as_array().unwrap() {
        for binding in mark["typeIdBindings"].as_array().unwrap() {
            assert_eq!(binding["registeredForFamily"], false, "{body}");
        }
    }
    assert_eq!(body["hashTypeLanes"][0]["knownVersions"], 2, "{body}");
}

/// Polish lane H3, fix round (H1, found by the lane after the first fix): the
/// indexer writes ONE entry a version, Type ID and block, however many code
/// cells of the version the block created under the Type ID; what the Type ID
/// held just before an entry is the LAST code cell under it, not the first of
/// the entry before's block. Under one Type ID, in chain order (block,
/// transaction index): v1 at 10 tx 0 (its first code: a binding) and tx 1 (the
/// same code re-created in the block); v1 at 20 consuming 10's tx 1 cell (a
/// re-creation, no binding); v2 at 30 tx 0 (a change) and v1 at 30 tx 1 (a
/// return); v1 at 40 (a re-creation); v2 at 50 tx 0, v1 at 50 tx 1, v2 at 50
/// tx 2 (a change, a return, a return: three bindings in one block; the entry
/// of v2 at 50 stands for tx 0 and tx 2); v2 at 60 consuming 50's tx 2 cell (a
/// re-creation). The entry-by-entry reading drew v1 at 20 and v2 at 60 and
/// missed v2's return at 50 tx 2.
#[tokio::test]
async fn hardforks_reads_every_code_cell_a_block_created_under_the_type_id() {
    let store = test_store();
    let type_id = type_id_script(&[0x0c; 32]);
    let type_id_hash = ckbadger_common::script_hash(&type_id.0, 1, &type_id.1).to_vec();
    let (v1, v2) = (vec![0x71; 32], vec![0x72; 32]);
    let tx = |block: i64, index: u32| {
        let mut hash = vec![block as u8; 32];
        hash[0] = 0xa0 + index as u8;
        hash
    };
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        "recreated",
        &ScriptFamilyInfo {
            family_id: "recreated".into(),
            name: "Recreated Lock".into(),
            versions_count: 2,
            ..Default::default()
        },
    );
    for (version, entries) in [(&v1, vec![10i64, 20, 30, 40, 50]), (&v2, vec![30, 50, 60])] {
        batch.put_script_version(
            version,
            &ScriptVersionInfo {
                version_hash: version.clone(),
                family_id: Some("recreated".into()),
                name: Some("Recreated Lock".into()),
                type_id_deployments: entries
                    .into_iter()
                    .map(|block| (type_id_hash.clone(), block))
                    .collect(),
                ..Default::default()
            },
        );
    }
    put_binding_fixture_header(&mut batch, 0, 1_573_852_190_812, 0);
    let cells = [
        (10i64, 0u32, &v1),
        (10, 1, &v1),
        (20, 0, &v1),
        (30, 0, &v2),
        (30, 1, &v1),
        (40, 0, &v1),
        (50, 0, &v2),
        (50, 1, &v1),
        (50, 2, &v2),
        (60, 0, &v2),
    ];
    for (block, tx_index, version) in cells {
        let timestamp = 1_600_000_000_000 + block * 1_000;
        put_binding_fixture_header(&mut batch, block, timestamp, block);
        put_binding_fixture_code_cell(
            &mut batch,
            version,
            block,
            &tx(block, tx_index),
            tx_index,
            0,
            timestamp,
            Some(&type_id),
        );
    }
    // each Type ID cell consumed by the transaction that creates the next one
    for (cell, next) in cells.iter().zip(cells.iter().skip(1)) {
        batch.put_consumed_cell_meta(&tx(cell.0, cell.1), 0, cell.0, next.0, next.1 as i32);
    }
    batch.commit().unwrap();

    let mut config = test_config(store);
    let rpc = MockServer::start().await;
    mount_consensus_rpc(&rpc, mainnet_get_consensus_result()).await;
    config.ckb_rpc_url = rpc.uri();
    let app = create_router(config).await;
    let (status, body) = get_json(&app, "/hardforks").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let bindings_of = |version: &[u8]| -> Vec<(i64, i64, String)> {
        body["scriptDeployments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|mark| mark["versionHash"] == format!("0x{}", hex::encode(version)))
            .unwrap_or_else(|| panic!("no mark for 0x{}: {body}", hex::encode(version)))
            ["typeIdBindings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|binding| {
                (
                    binding["blockNumber"].as_i64().unwrap(),
                    binding["txIndex"].as_i64().unwrap(),
                    binding["txHash"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let at = |block: i64, index: u32| {
        (
            block,
            i64::from(index),
            format!("0x{}", hex::encode(tx(block, index))),
        )
    };
    assert_eq!(
        bindings_of(&v1),
        vec![at(10, 0), at(30, 1), at(50, 1)],
        "{body}"
    );
    assert_eq!(
        bindings_of(&v2),
        vec![at(30, 0), at(50, 0), at(50, 2)],
        "{body}"
    );
}

/// Polish lane H3: a binding the store records is a code cell the indexer saw
/// under that Type ID at that block. A binding with no such code cell is no
/// state a sync leaves: the route refuses, naming the version, the Type ID and
/// the block. Fix round 2 (READ-H3-2 R3): the refusal is the lanes' alone;
/// `/hardforks/events`, what chart pages and an activation block's page read,
/// still answers the events.
#[tokio::test]
async fn hardforks_refuses_a_type_id_binding_without_its_code_cell() {
    let store = test_store();
    let type_id = type_id_script(&[0x01; 32]);
    let type_id_hash = ckbadger_common::script_hash(&type_id.0, 1, &type_id.1).to_vec();
    let version = vec![0x41; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        "lost",
        &ScriptFamilyInfo {
            family_id: "lost".into(),
            name: "Lost Lock".into(),
            versions_count: 1,
            ..Default::default()
        },
    );
    batch.put_script_version(
        &version,
        &ScriptVersionInfo {
            version_hash: version.clone(),
            family_id: Some("lost".into()),
            name: Some("Lost Lock".into()),
            type_id_deployments: vec![(type_id_hash.clone(), 25)],
            ..Default::default()
        },
    );
    for (block, timestamp) in [
        (0, 1_573_852_190_812i64),
        (10, 1_600_000_000_000),
        (25, 1_650_000_000_000),
    ] {
        put_binding_fixture_header(&mut batch, block, timestamp, 3);
    }
    // its first code cell, a plain one at 10; nothing under the Type ID at 25
    put_binding_fixture_code_cell(
        &mut batch,
        &version,
        10,
        &[0xa2; 32],
        0,
        0,
        1_600_000_000_000,
        None,
    );
    batch.commit().unwrap();

    let mut config = test_config(store);
    let rpc = MockServer::start().await;
    mount_consensus_rpc(&rpc, mainnet_get_consensus_result()).await;
    config.ckb_rpc_url = rpc.uri();
    let app = create_router(config).await;
    let (status, body) = get_json(&app, "/hardforks").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    let message = body["message"].as_str().unwrap();
    for part in [
        format!("0x{}", hex::encode(&version)),
        format!("0x{}", hex::encode(&type_id_hash)),
        "block=25".to_string(),
    ] {
        assert!(message.contains(&part), "{part} not in {message}");
    }
    let (status, events) = get_json(&app, "/hardforks/events").await;
    assert_eq!(status, StatusCode::OK, "{events}");
    assert_eq!(events["tipBlock"], 25, "{events}");
    let ids: Vec<&str> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 2, "{events}");
    for lanes in [
        "scriptDeployments",
        "hashTypeLanes",
        "liveUse",
        "referencedEver",
    ] {
        assert!(events.get(lanes).is_none(), "{lanes} in {events}");
    }
}

/// Polish lane H3, fix round (READ-H3 H6): a binding is paired with its code
/// cell by the one pairing a script's history uses too, and the pairing is
/// checked: the code index's cell in the binding's block must stand under the
/// Type ID (its payload's type script). A lone row whose cell is a plain copy
/// pairs with nothing, and a row whose cell the append-only store does not
/// hold is refused: each an error naming the version, the Type ID and the
/// block or out point (the first pairing took a lone row unchecked, and a test
/// pinned it with a row that had no cell).
#[tokio::test]
async fn hardforks_checks_each_binding_against_its_code_cell() {
    let type_id = type_id_script(&[0x05; 32]);
    let type_id_hash = ckbadger_common::script_hash(&type_id.0, 1, &type_id.1).to_vec();
    let version = vec![0x51; 32];
    let first_tx = vec![0x52; 32];
    let bound_tx = vec![0x53; 32];
    // (the binding block's one code cell: under no type script, or no cell at all)
    for written in [Some(None), None] {
        let store = test_store();
        let mut batch = StoreBatch::new(store.as_ref());
        batch.put_script_family(
            "indexed",
            &ScriptFamilyInfo {
                family_id: "indexed".into(),
                name: "Indexed Lock".into(),
                versions_count: 1,
                ..Default::default()
            },
        );
        batch.put_script_version(
            &version,
            &ScriptVersionInfo {
                version_hash: version.clone(),
                family_id: Some("indexed".into()),
                name: Some("Indexed Lock".into()),
                type_id_deployments: vec![(type_id_hash.clone(), 20)],
                ..Default::default()
            },
        );
        for (block, timestamp) in [
            (0, 1_573_852_190_812i64),
            (10, 1_600_000_000_000),
            (20, 1_650_000_000_000),
        ] {
            put_binding_fixture_header(&mut batch, block, timestamp, 4);
        }
        put_binding_fixture_code_cell(
            &mut batch,
            &version,
            10,
            &first_tx,
            0,
            0,
            1_600_000_000_000,
            None,
        );
        match written {
            Some(type_script) => put_binding_fixture_code_cell(
                &mut batch,
                &version,
                20,
                &bound_tx,
                2,
                3,
                1_650_000_000_000,
                type_script,
            ),
            None => batch.put_cell_by_data_hash(
                &version,
                20,
                &bound_tx,
                3,
                code_cell_place(2, 1_650_000_000_000),
            ),
        }
        batch.commit().unwrap();

        let mut config = test_config(store);
        let rpc = MockServer::start().await;
        mount_consensus_rpc(&rpc, mainnet_get_consensus_result()).await;
        config.ckb_rpc_url = rpc.uri();
        let app = create_router(config).await;
        let (status, body) = get_json(&app, "/hardforks").await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
        let message = body["message"].as_str().unwrap();
        let expected = match written {
            Some(_) => format!(
                "Type ID binding has no code cell: version=0x{} type_id=0x{} block=20",
                hex::encode(&version),
                hex::encode(&type_id_hash)
            ),
            None => format!(
                "code index row names a cell the append-only store does not hold: version=0x{} block=20 outpoint=0x{}:3",
                hex::encode(&version),
                hex::encode(&bound_tx)
            ),
        };
        assert!(message.contains(&expected), "{expected} not in {message}");
    }
}

#[tokio::test]
async fn test_hardforks_endpoint_marks_activated_and_fills_activation_block() {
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
    // A store with an indexed tip has its genesis header (R-10 reads it).
    batch.put_block_header(
        0,
        &CachedBlockHeader {
            hash: vec![0xee; 32],
            timestamp: 1_573_852_190_812,
            epoch_number: 0,
            epoch_index: 0,
            epoch_length: 1000,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_573_852_190_812,
        },
    );
    batch.put_block_header(
        19_000_000,
        &CachedBlockHeader {
            hash: vec![0xaa; 32],
            timestamp: 1_700_000_000_000,
            epoch_number: 13_000,
            epoch_index: 100,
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

    let mut config = test_config_with_append_only(core_store, append_only_store);
    let rpc = MockServer::start().await;
    mount_consensus_rpc(&rpc, mainnet_get_consensus_result()).await;
    config.ckb_rpc_url = rpc.uri();
    let app = create_router(config).await;
    let request = Request::builder()
        .uri("/api/v1/hardforks")
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(json["tipEpoch"], 13_000);
    assert_eq!(json["tipBlock"], 19_000_000);
    assert_eq!(json["events"][0]["id"], "mirana-2021");
    assert_eq!(json["events"][0]["status"], "activated");
    assert_eq!(json["events"][0]["activationBlock"], 8_775_638);
    assert_eq!(json["events"][1]["id"], "meepo-2024");
    assert_eq!(json["events"][1]["status"], "activated");
}

/// R-10 (CH-40 timeline ends): `/hardforks` carries the genesis and indexed
/// tip header timestamps — the clock `scriptDeployments[].timestampMs` uses —
/// so the page needs no `/blocks/0` and `/blocks/{tipBlock}` reads.
#[tokio::test]
async fn hardforks_carries_genesis_and_tip_header_timestamps() {
    let store = test_store();
    seed_block_headers_at(
        &store,
        &[
            (0, 1_573_852_190_812),
            (1, 1_573_852_200_000),
            (2, 1_573_852_210_000),
            (3, 1_573_852_205_000),
        ],
    );
    let mut config = test_config(store);
    let rpc = MockServer::start().await;
    mount_consensus_rpc(&rpc, mainnet_get_consensus_result()).await;
    config.ckb_rpc_url = rpc.uri();
    let app = create_router(config).await;

    let (status, json) = get_json(&app, "/hardforks").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["tipBlock"], 3, "{json}");
    assert_eq!(json["genesisTimestampMs"], 1_573_852_190_812i64, "{json}");
    // The tip's own header timestamp, not the running-maximum chain time.
    assert_eq!(json["tipTimestampMs"], 1_573_852_205_000i64, "{json}");
}

#[tokio::test]
async fn test_hardforks_endpoint_rejects_unknown_network() {
    let store = test_store();
    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/hardforks?network=devnet")
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_hardforks_endpoint_uses_testnet_consensus_and_rejects_cross_network_tip() {
    let mut result = mainnet_get_consensus_result();
    result["id"] = serde_json::json!("ckb_testnet");
    for feature in result["hardfork_features"].as_array_mut().unwrap() {
        match feature["rfc"].as_str().unwrap() {
            "0032" | "0028" => feature["epoch_number"] = serde_json::json!("0xc29"),
            "0049" | "0048" => feature["epoch_number"] = serde_json::json!("0x25da"),
            _ => {}
        }
    }
    let rpc = MockServer::start().await;
    mount_consensus_rpc(&rpc, result).await;
    let mut config = test_config(test_store());
    config.ckb_network = "testnet".into();
    config.ckb_rpc_url = rpc.uri();
    let app = create_router(config).await;
    let (status, body) = get_json(&app, "/hardforks?network=testnet").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["network"], "testnet");
    assert_eq!(body["events"][0]["activationEpoch"], 3113);
    assert_eq!(body["events"][1]["activationEpoch"], 9690);
    assert_eq!(
        body["consensusFeatures"]
            .as_array()
            .unwrap()
            .iter()
            .find(|feature| feature["rfc"] == "0049")
            .unwrap()["activationEpoch"],
        9690
    );
    let (cross_status, _) = get_json(&app, "/hardforks?network=mainnet").await;
    assert_eq!(cross_status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_forks_recent_fails_on_deep_fork_invariant_violation() {
    let store = test_store();
    store
        .update_sync_status(|s| {
            s.deep_fork_detected = true;
            s.deep_fork_info = None;
        })
        .unwrap();
    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/forks/recent")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["error"], "internal_error");
    assert!(json["message"]
        .as_str()
        .unwrap()
        .contains("deep_fork_detected=true but deep_fork_info is missing"));
}

#[tokio::test]
async fn test_forks_uses_persisted_reorg_detected_at_timestamp() {
    let store = test_store();
    store
        .set_deep_fork(DeepForkInfo {
            db_tip: 100,
            db_tip_hash: vec![0x11; 32],
            chain_tip: 160,
            chain_tip_hash: vec![0x22; 32],
            depth: 60,
            fork_point: 100,
        })
        .unwrap();

    let detected_at = 1_700_000_123i64;
    seed_reorg_event_of_kind(
        &store,
        detected_at * 1000,
        100,
        60,
        0xD1,
        ckbadger_store::types::ReorgEventKind::Deep,
    );

    let expected_detected_at = chrono::DateTime::<chrono::Utc>::from_timestamp(detected_at, 0)
        .unwrap()
        .to_rfc3339();

    let config = test_config(store);
    let app = create_router(config).await;

    let request_recent = Request::builder()
        .uri("/api/v1/forks/recent")
        .body(Body::empty())
        .unwrap();
    let response_recent = app.clone().oneshot(request_recent).await.unwrap();
    assert_eq!(response_recent.status(), StatusCode::OK);
    let body_recent = response_recent
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let json_recent: serde_json::Value = serde_json::from_slice(&body_recent).unwrap();
    assert_eq!(json_recent["reorg"]["detectedAt"], expected_detected_at);
    assert_eq!(json_recent["reorg"]["eventType"], "deep");
    assert_eq!(json_recent["deepFork"]["detected"], true);
    assert_eq!(json_recent["deepFork"]["detectedAt"], expected_detected_at);

    let (status_list, json_list) = get_json(&app, "/forks").await;
    assert_eq!(status_list, StatusCode::OK, "{json_list}");
    assert_eq!(json_list["data"][0]["detectedAt"], expected_detected_at);
    assert_eq!(json_list["data"][0]["oldTipNumber"], 100);
    assert_eq!(json_list["data"][0]["newTipNumber"], 160);
    assert_eq!(json_list["data"][0]["previewStatus"], "no_old_branch");
}

#[tokio::test]
async fn test_recent_blocks_endpoint_empty_db() {
    let store = test_store();
    let mut config = test_config(store);
    config.ckb_network = "testnet".to_string();
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/statistics/recent-blocks")
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert!(json["blocks"].as_array().unwrap().is_empty());
}

fn recent_block_header(number: i64, ts_ms: i64) -> CachedBlockHeader {
    CachedBlockHeader {
        hash: vec![(number % 251) as u8; 32],
        timestamp: ts_ms,
        epoch_number: 1,
        epoch_index: 0,
        epoch_length: 1800,
        dao: vec![0; 32],
        transactions_count: 2,
        uncles_count: 0,
        proposals_count: 0,
        compact_target: 0x1a08a97e,
        miner_lock_hash: None,
        cycles: None,
        chain_time_ms: ts_ms,
    }
}

/// Regression (C4): the 24h window must never be silently truncated by a
/// fixed fetch cap. Node-proven: 2026-07-30 (UTC+8) had 10,141 blocks inside
/// 24h, while the old implementation fetched a single 10,000-block page and
/// filtered, silently dropping the oldest in-window blocks.
#[tokio::test]
async fn test_recent_blocks_covers_full_24h_window_beyond_10000_blocks() {
    let store = test_store();

    let tip_ms: i64 = 1_800_000_000_000;
    let cutoff_ms = tip_ms - 24 * 3600 * 1000;
    let in_window = 10_001i64;
    // 10,000 gaps at 8s span ~22.2h — every seeded recent block sits inside
    // the 24h window.
    let oldest_in_window_ms = tip_ms - (in_window - 1) * 8_000;
    assert!(oldest_in_window_ms > cutoff_ms);

    let mut batch = StoreBatch::new(store.as_ref());
    // Blocks 3..=10_003 are inside the window (10_001 blocks, tip = 10_003)…
    for i in 0..in_window {
        let number = 3 + i;
        batch.put_block_header(
            number,
            &recent_block_header(number, oldest_in_window_ms + i * 8_000),
        );
    }
    // …blocks 0..=2 are at/before the cutoff and must be excluded.
    for number in 0..3i64 {
        batch.put_block_header(
            number,
            &recent_block_header(number, cutoff_ms - (3 - number) * 8_000),
        );
    }
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/statistics/recent-blocks")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let blocks = json["blocks"].as_array().unwrap();

    assert_eq!(
        blocks.len(),
        in_window as usize,
        "every block inside the 24h window must be returned"
    );
    // Ascending order: first is the oldest in-window block, last is the tip.
    assert_eq!(
        blocks[0]["timestamp"].as_i64().unwrap(),
        oldest_in_window_ms
    );
    assert_eq!(
        blocks.last().unwrap()["timestamp"].as_i64().unwrap(),
        tip_ms
    );
    assert!(
        blocks
            .iter()
            .all(|b| b["timestamp"].as_i64().unwrap() > cutoff_ms),
        "blocks at/before the cutoff must be excluded"
    );
}

#[tokio::test]
async fn test_tx_stats_reads_from_derived_store() {
    let core_store = test_store();
    let append_only_store = test_append_only_store();

    let now = chrono::Utc::now();
    let now_ms = now.timestamp_millis();
    let this_hour = now.timestamp() - 60;
    let date = ckbadger_common::block_date(now);
    let date_str = date.format("%Y%m%d").to_string();

    let mut core_batch = StoreBatch::new(core_store.as_ref());
    core_batch.put_block_header(
        // The only block: the whole median-time window.
        0,
        &CachedBlockHeader {
            hash: vec![0x10; 32],
            timestamp: now_ms,
            epoch_number: 1,
            epoch_index: 10,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: now_ms,
        },
    );
    core_batch.commit().unwrap();

    core_store
        .put_hourly_stats(
            &this_hour.to_string(),
            &HourlyStats {
                hour: this_hour,
                blocks_count: 1,
                transactions_count: 77,
                cells_created: 0,
                cells_consumed: 0,
                capacity_transferred: 0,
            },
        )
        .unwrap();
    core_store
        .put_daily_stats(
            &date_str,
            &DailyStats {
                blocks_count: 1,
                transactions_count: 456,
                cells_created: 0,
                cells_consumed: 0,
                capacity_transferred: 0,
                used_capacity_created: 0,
                used_capacity_consumed: 0,
                total_live_cells: 0,
                total_dead_cells: 0,
                total_all_cells: 0,
                total_data_size: 0,
                knowledge_size: None,
                block_time_sum_ms: 0,
                block_time_count: 0,
            },
        )
        .unwrap();

    let config = test_config_with_append_only(core_store, append_only_store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/statistics/tx-stats")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["currentHour"], 77);
    assert!(!json["dailyData"].as_array().unwrap().is_empty());
    // polish lane L (6.2): a UTC+8 day without its year keeps the date's separator, `MM-DD`, the
    // one short form of a date the site writes (it was `MM/DD`)
    for day in json["dailyData"].as_array().unwrap() {
        let label = day["label"].as_str().unwrap();
        let (month, rest) = label.split_once('-').unwrap_or_else(|| panic!("{label}"));
        assert!(
            month.len() == 2 && rest.len() == 2 && label.chars().filter(|c| *c == '-').count() == 1,
            "{label}"
        );
    }
}

/// An epoch-duration bucket's label is a stated figure, its minute in hours at two decimals, cut and
/// never rounded (the D1 hand-back): 181 minutes is 3.0166… hours, "3.01" (half up it read "3.02").
/// One minute is 1.67 hundredths of an hour, so no two minutes cut to one label.
#[tokio::test]
async fn test_epoch_time_distribution_labels_cut_never_round() {
    let store = test_store();
    for (minutes, epochs) in [(180, 1), (181, 2), (182, 3), (184, 4)] {
        store.put_epoch_time_dist(minutes, epochs).unwrap();
    }
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, "/charts/epoch-time-distribution").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let labels: Vec<(String, String)> = json["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|point| {
            (
                point["date"].as_str().unwrap().to_string(),
                point["value"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let pairs = |rows: &[(&str, &str)]| {
        rows.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        labels,
        pairs(&[("3.00", "1"), ("3.01", "2"), ("3.03", "3"), ("3.06", "4")])
    );
}

/// An epoch's duration is sent as the whole ms it held, never rounded to hours (lane D1's third
/// round, M1): 14,418,000 ms is 4.005 h, which half up at two decimals read "4.01"; the target is
/// stated cut.
#[tokio::test]
async fn epoch_time_length_sends_each_duration_in_whole_ms() {
    let store = test_store();
    let start = chrono::DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    store
        .put_epoch_stats(
            1,
            &EpochStats {
                epoch_number: 1,
                start_block: 1,
                end_block: Some(1800),
                blocks_count: 1800,
                length: 1800,
                start_timestamp: start,
                end_timestamp: Some(start + chrono::Duration::milliseconds(14_418_000)),
                transactions_count: 0,
            },
        )
        .unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, "/charts/epoch-time-length").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"][0]["value"], "14418000", "{json}");
    assert_eq!(json["target"]["seconds"], 14_400, "{json}");
    assert_eq!(json["target"]["hours"], "4.00", "{json}");
}

#[tokio::test]
async fn test_epoch_time_charts_read_from_derived_store() {
    let core_store = test_store();
    let append_only_store = test_append_only_store();

    let start = chrono::Utc::now() - chrono::Duration::hours(4);
    let end = chrono::Utc::now();

    core_store.put_epoch_time_dist(240, 3).unwrap();
    core_store
        .put_epoch_stats(
            12,
            &EpochStats {
                epoch_number: 12,
                start_block: 1,
                end_block: Some(100),
                blocks_count: 100,
                length: 1800,
                start_timestamp: start,
                end_timestamp: Some(end),
                transactions_count: 200,
            },
        )
        .unwrap();

    let config = test_config_with_append_only(core_store, append_only_store);
    let app = create_router(config).await;

    let dist_request = Request::builder()
        .uri("/api/v1/charts/epoch-time-distribution")
        .body(Body::empty())
        .unwrap();
    let dist_response = app.clone().oneshot(dist_request).await.unwrap();
    assert_eq!(dist_response.status(), StatusCode::OK);
    let dist_body = dist_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let dist_json: serde_json::Value = serde_json::from_slice(&dist_body).unwrap();
    let dist_data = dist_json["data"].as_array().unwrap();
    assert!(dist_data
        .iter()
        .any(|point| point["date"] == "4.00" && point["value"] == "3"));

    let length_request = Request::builder()
        .uri("/api/v1/charts/epoch-time-length")
        .body(Body::empty())
        .unwrap();
    let length_response = app.clone().oneshot(length_request).await.unwrap();
    assert_eq!(length_response.status(), StatusCode::OK);
    let length_body = length_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let length_json: serde_json::Value = serde_json::from_slice(&length_body).unwrap();
    let length_data = length_json["data"].as_array().unwrap();
    assert_eq!(length_data.len(), 1);
    assert_eq!(length_data[0]["value2"], "100");
    // CH-12: the consensus epoch-duration target (get_consensus 0x3840 s), in the
    // chart's own unit, for the reference line.
    assert_eq!(
        length_json["target"],
        serde_json::json!({ "seconds": 14400, "hours": "4.00" }),
        "{length_json}"
    );
}

#[tokio::test]
async fn test_network_stats_reads_derived_statistics() {
    // Regression (F2/F3/F6/F7):
    //  - difficulty = current-epoch difficulty from the tip compact_target
    //    (mainnet vector 0x190df964 → 1,320,058,941,807,520,729 = "1.32 E"),
    //    not a daily average;
    //  - avgBlockTime = windowed average with ms precision (two 8s gaps →
    //    "8.00s"), not a hardcoded 10.00s;
    //  - hashRate = the window's summed per-block work over its span in true
    //    H/s ("165.00 PH/s", cut; equal to difficulty / avg seconds here because
    //    the seeded window is uniform-difficulty), not the 1000×-understated
    //    per-millisecond figure;
    //  - transactionsPerDay = the rolling last-24h rate normalized to a day
    //    (count / window_secs * 86400) from the same hourly-bucket window as
    //    tps/perMinute — not today+yesterday calendar days, and not the raw
    //    quantized-window sum.
    let core_store = test_store();
    let append_only_store = test_append_only_store();

    let now = chrono::Utc::now();
    let now_ms = now.timestamp_millis();

    let mut core_batch = StoreBatch::new(core_store.as_ref());
    for (i, block_num) in (198i64..=200).enumerate() {
        core_batch.put_block_header(
            block_num,
            &CachedBlockHeader {
                hash: vec![0x20 + i as u8; 32],
                timestamp: now_ms - (200 - block_num) * 8_000,
                epoch_number: 42,
                epoch_index: 10,
                epoch_length: 1800,
                dao: vec![0; 32],
                transactions_count: 1,
                uncles_count: 0,
                proposals_count: 0,
                compact_target: 0x190d_f964,
                miner_lock_hash: None,
                cycles: None,
                chain_time_ms: now_ms - (200 - block_num) * 8_000,
            },
        );
    }
    core_batch.commit().unwrap();

    // Two hourly buckets inside the trailing 24h window: 120 + 80 = 200.
    // One stale bucket outside the window that must NOT be counted.
    let hour_secs = 3600;
    let now_hour = (now_ms / 1000) / hour_secs * hour_secs;
    for (offset_hours, txs) in [(0i64, 120), (1, 80), (30, 999)] {
        let bucket_start = now_hour - offset_hours * hour_secs;
        core_store
            .put_hourly_stats(
                &chrono::DateTime::from_timestamp(bucket_start, 0)
                    .unwrap()
                    .format("%Y%m%d%H")
                    .to_string(),
                &HourlyStats {
                    hour: bucket_start,
                    blocks_count: 1,
                    transactions_count: txs,
                    cells_created: 0,
                    cells_consumed: 0,
                    capacity_transferred: 0,
                },
            )
            .unwrap();
    }

    let mut config = test_config_with_append_only(core_store, append_only_store);
    let _rpc = mock_indexed_node_tip(&mut config).await;
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/statistics/network")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    // perDay replicates the handler's exact normalization: 200 txs over the
    // window from the oldest included bucket start (now_hour - 3600) to the
    // tip timestamp, scaled to 86400s. The stale 999-tx bucket stays excluded
    // (a raw or wider window would inflate this far beyond the expectation).
    let window_ms = now_ms - (now_hour - 3600) * 1000;
    let numerator = 200i128 * 86_400 * 1000;
    // re-pinned for lane exactness, part A2 (S5): the rate is cut, never rounded (this was the
    // half-up quotient)
    let expected_per_day = (numerator / i128::from(window_ms)).to_string();
    assert_eq!(json["transactionsPerDay"], expected_per_day);
    assert_eq!(json["difficulty"], "1.32 E");
    assert_eq!(json["avgBlockTime"], "8.00s");
    // 1,320,058,941,807,520,729 hashes-per-block / 8s = 165,007,367,725,940,091.125 H/s, cut
    // 165.00 PH/s (re-pinned for lane exactness, part B (the third read's S3): half up it read 165.01 PH/s)
    assert_eq!(json["hashRate"], "165.00 PH/s");
}

#[tokio::test]
async fn test_network_stats_includes_hero_metrics_from_dao_snapshot() {
    let core_store = test_store();
    let append_only_store = test_append_only_store();

    let now = chrono::Utc::now();
    let now_ms = now.timestamp_millis();
    let today = ckbadger_common::block_date(now);
    let yesterday = today - chrono::Duration::days(1);
    let today_str = today.format("%Y%m%d").to_string();
    let yesterday_str = yesterday.format("%Y%m%d").to_string();

    // Minimal block header so fetch_network_stats_from_db succeeds
    let mut core_batch = StoreBatch::new(core_store.as_ref());
    core_batch.put_block_header(
        200,
        &CachedBlockHeader {
            hash: vec![0x22; 32],
            timestamp: now_ms,
            epoch_number: 42,
            epoch_index: 10,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0x190df964,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: now_ms,
        },
    );
    core_batch.commit().unwrap();

    core_store
        .put_epoch_stats(
            42,
            &EpochStats {
                epoch_number: 42,
                start_block: 1,
                end_block: None,
                blocks_count: 11,
                length: 1800,
                start_timestamp: now - chrono::Duration::seconds(110),
                end_timestamp: None,
                transactions_count: 0,
            },
        )
        .unwrap();
    core_store
        .put_daily_stats(
            &today_str,
            &DailyStats {
                blocks_count: 1,
                transactions_count: 10,
                cells_created: 0,
                cells_consumed: 0,
                capacity_transferred: 0,
                used_capacity_created: 0,
                used_capacity_consumed: 0,
                total_live_cells: 0,
                total_dead_cells: 0,
                total_all_cells: 0,
                total_data_size: 0,
                knowledge_size: None,
                block_time_sum_ms: 0,
                block_time_count: 0,
            },
        )
        .unwrap();
    core_store
        .put_daily_stats(
            &yesterday_str,
            &DailyStats {
                blocks_count: 1,
                transactions_count: 5,
                cells_created: 0,
                cells_consumed: 0,
                capacity_transferred: 0,
                used_capacity_created: 0,
                used_capacity_consumed: 0,
                total_live_cells: 0,
                total_dead_cells: 0,
                total_all_cells: 0,
                total_data_size: 0,
                knowledge_size: None,
                block_time_sum_ms: 0,
                block_time_count: 0,
            },
        )
        .unwrap();
    core_store
        .put_daily_block_stats(
            &today_str,
            &DailyBlockStats {
                difficulty_sum: 100_000_000,
                block_count: 100,
                total_uncles: 5,
            },
        )
        .unwrap();

    // Write a DAO daily snapshot with known hero metric values
    let snapshot = DaoDailySnapshot {
        date: "2026-03-10".to_string(),
        total_deposited: 50_000_000_000_000_000,
        depositors_count: 100,
        new_deposits: 5,
        withdrawals: 2,
        compensation: 100_000_000_000_000,
        cumulative_deposit_amount: 60_000_000_000_000_000,
        total_issuance: 3_500_000_000_000_000_000,
        secondary_pool: 10_000_000_000_000_000,
        occupied_capacity: 1_000_000_000_000_000_000,
        cum_miner_secondary: 5_000_000_000_000_000,
        cum_dao_compensation: 3_000_000_000_000_000,
        cum_treasury: 2_000_000_000_000_000,
        unclaimed_compensation: 0,
        frozen_phase1_compensation: 0,
        cumulative_depositors: 0,
        daily_depositor_addresses: 0,
        protocol_deposited: None,
    };
    let snapshot_key = ckbadger_store::keys::encode_stats_key(
        ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
        b"20260310",
    );
    let snapshot_value = bincode::serialize(&snapshot).unwrap();
    core_store
        .put_cf(core_store.cf_stats_dao(), &snapshot_key, &snapshot_value)
        .unwrap();

    // Genesis baseline supplies the burnt amount used in circulating-supply math.
    // Seed the mainnet 8.4B burn so the hero-metric assertion below reflects it.
    core_store
        .set_genesis_baseline(&ckbadger_store::GenesisBaseline {
            total_issuance: 3_500_000_000_000_000_000,
            burnt: 840_000_000_000_000_000,
            virtual_occupied: 0,
        })
        .unwrap();

    let mut config = test_config_with_append_only(core_store, append_only_store);
    let _rpc = mock_indexed_node_tip(&mut config).await;
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/statistics/network")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    // knowledge_size = occupied_capacity (U) − virtual_occupied, and this
    // baseline declares no burn adjustment.
    assert_eq!(json["knowledgeSize"], "1000000000000000000");
    // circulating_supply = DAO C - genesis burnt - DAO S (all unissued secondary).
    let expected_circulating: i128 =
        3_500_000_000_000_000_000 - 840_000_000_000_000_000 - 10_000_000_000_000_000;
    assert_eq!(json["circulatingSupply"], expected_circulating.to_string());
    // dao_locked = total_deposited
    assert_eq!(json["daoLocked"], "50000000000000000");
}

/// Regression: circulating supply must derive `burnt` from the seeded genesis
/// baseline, NOT from the hardcoded mainnet 8.4B constant. Seeding a distinct
/// (testnet-style) burn proves the value flows through `state.genesis_baseline()`.
#[tokio::test]
async fn test_network_stats_circulating_supply_uses_seeded_genesis_baseline() {
    let core_store = test_store();
    let append_only_store = test_append_only_store();

    let now = chrono::Utc::now();
    let now_ms = now.timestamp_millis();

    // Minimal block header so fetch_network_stats_from_db succeeds.
    let mut core_batch = StoreBatch::new(core_store.as_ref());
    core_batch.put_block_header(
        200,
        &CachedBlockHeader {
            hash: vec![0x33; 32],
            timestamp: now_ms,
            epoch_number: 42,
            epoch_index: 10,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0x190df964,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: now_ms,
        },
    );
    core_batch.commit().unwrap();

    // Distinct, non-mainnet burn (1.23M CKB) so the assertion fails if the old
    // hardcoded 8.4B constant is used instead of the baseline.
    let seeded_burnt: i128 = 123_000_000_000_000;
    let total_issuance: i128 = 3_500_000_000_000_000_000;
    let cum_treasury: i128 = 2_000_000_000_000_000;
    let secondary_pool: i128 = 10_000_000_000_000_000;
    let total_deposited: i128 = 50_000_000_000_000_000;

    let snapshot = DaoDailySnapshot {
        date: "2026-03-10".to_string(),
        total_deposited,
        depositors_count: 100,
        new_deposits: 5,
        withdrawals: 2,
        compensation: 100_000_000_000_000,
        cumulative_deposit_amount: 60_000_000_000_000_000,
        total_issuance,
        secondary_pool,
        occupied_capacity: 1_000_000_000_000_000_000,
        cum_miner_secondary: 5_000_000_000_000_000,
        cum_dao_compensation: 3_000_000_000_000_000,
        cum_treasury,
        unclaimed_compensation: 0,
        frozen_phase1_compensation: 0,
        cumulative_depositors: 0,
        daily_depositor_addresses: 0,
        protocol_deposited: None,
    };
    let snapshot_key = ckbadger_store::keys::encode_stats_key(
        ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
        b"20260310",
    );
    let snapshot_value = bincode::serialize(&snapshot).unwrap();
    core_store
        .put_cf(core_store.cf_stats_dao(), &snapshot_key, &snapshot_value)
        .unwrap();

    core_store
        .set_genesis_baseline(&ckbadger_store::GenesisBaseline {
            total_issuance,
            burnt: seeded_burnt,
            virtual_occupied: 0,
        })
        .unwrap();

    let mut config = test_config_with_append_only(core_store, append_only_store);
    let _rpc = mock_indexed_node_tip(&mut config).await;
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/statistics/network")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    let expected_circulating: i128 = total_issuance - seeded_burnt - secondary_pool;
    assert_eq!(json["circulatingSupply"], expected_circulating.to_string());
}

/// The circulating-supply hero metric must still refuse to invent a number when
/// the genesis baseline has not been derived yet, but "the indexer has not
/// written block 0 yet" is a startup state, not a server fault: it reports 503
/// `initializing` (the contract the SPA's initializing UX keys on), never a 500.
#[tokio::test]
async fn test_network_stats_reports_initializing_when_baseline_missing() {
    let core_store = test_store();
    let append_only_store = test_append_only_store();

    let now = chrono::Utc::now();
    let now_ms = now.timestamp_millis();

    let mut core_batch = StoreBatch::new(core_store.as_ref());
    core_batch.put_block_header(
        200,
        &CachedBlockHeader {
            hash: vec![0x44; 32],
            timestamp: now_ms,
            epoch_number: 42,
            epoch_index: 10,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0x190df964,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: now_ms,
        },
    );
    core_batch.commit().unwrap();

    let snapshot = DaoDailySnapshot {
        date: "2026-03-10".to_string(),
        total_deposited: 50_000_000_000_000_000,
        depositors_count: 100,
        new_deposits: 5,
        withdrawals: 2,
        compensation: 100_000_000_000_000,
        cumulative_deposit_amount: 60_000_000_000_000_000,
        total_issuance: 3_500_000_000_000_000_000,
        secondary_pool: 10_000_000_000_000_000,
        occupied_capacity: 1_000_000_000_000_000_000,
        cum_miner_secondary: 5_000_000_000_000_000,
        cum_dao_compensation: 3_000_000_000_000_000,
        cum_treasury: 2_000_000_000_000_000,
        unclaimed_compensation: 0,
        frozen_phase1_compensation: 0,
        cumulative_depositors: 0,
        daily_depositor_addresses: 0,
        protocol_deposited: None,
    };
    let snapshot_key = ckbadger_store::keys::encode_stats_key(
        ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
        b"20260310",
    );
    let snapshot_value = bincode::serialize(&snapshot).unwrap();
    core_store
        .put_cf(core_store.cf_stats_dao(), &snapshot_key, &snapshot_value)
        .unwrap();

    // Intentionally do NOT seed the genesis baseline.
    let mut config = test_config_with_append_only(core_store, append_only_store);
    let _rpc = mock_indexed_node_tip(&mut config).await;
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/statistics/network")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["error"], "initializing");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .contains("genesis baseline"),
        "message should name the missing state: {json}"
    );
}

#[tokio::test]
async fn test_daily_block_charts_read_from_derived_store() {
    let core_store = test_store();
    let append_only_store = test_append_only_store();

    core_store
        .put_daily_block_stats(
            "20260101",
            &DailyBlockStats {
                difficulty_sum: 100_000_000,
                block_count: 100,
                total_uncles: 2,
            },
        )
        .unwrap();
    core_store
        .put_daily_block_stats(
            "20260102",
            &DailyBlockStats {
                difficulty_sum: 240_000_000,
                block_count: 120,
                total_uncles: 3,
            },
        )
        .unwrap();
    // The hash-rate divisor comes from DailyStats (the copy both the bulk and
    // the live writer maintain), so every daily-block row needs its sibling.
    for (date, blocks) in [("20260101", 100), ("20260102", 120)] {
        core_store
            .put_daily_stats(
                date,
                &DailyStats {
                    blocks_count: blocks,
                    block_time_sum_ms: blocks as i64 * 10_000,
                    block_time_count: blocks,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    // 2026-01-02 holds the indexed tip block: in progress, not charted.
    seed_tip_block_on_utc8_day(&core_store, 220, "2026-01-02");

    let config = test_config_with_append_only(core_store, append_only_store);
    let app = create_router(config).await;

    for path in [
        "/api/v1/charts/hash-rate",
        "/api/v1/charts/difficulty",
        "/api/v1/charts/uncle-rate",
    ] {
        let request = Request::builder().uri(path).body(Body::empty()).unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(!json["data"].as_array().unwrap().is_empty(), "path={path}");
    }
}

#[tokio::test]
async fn test_miner_distribution_reads_from_derived_store() {
    let core_store = test_store();
    let append_only_store = test_append_only_store();

    let utc8 = chrono::FixedOffset::east_opt(ckbadger_common::CKB_UTC8_OFFSET).unwrap();
    let latest_complete_date =
        chrono::Utc::now().with_timezone(&utc8).date_naive() - chrono::Duration::days(1);
    let included_date = latest_complete_date.format("%Y%m%d").to_string();
    let excluded_date = (latest_complete_date - chrono::Duration::days(7))
        .format("%Y%m%d")
        .to_string();

    let code_hash =
        hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8").unwrap();
    let args = hex::decode("8211f1b938a107cd53b6302cc752a6fc3965638d").unwrap();
    let miner_hash = compute_script_hash(&code_hash, 1, &args);
    let mut batch = StoreBatch::new(core_store.as_ref());
    batch.put_lock_script(
        &miner_hash,
        &ckbadger_store::LockScriptEntry {
            code_hash,
            hash_type: 1,
            args,
        },
    );
    batch.commit().unwrap();

    core_store
        .put_miner_stats(
            &included_date,
            &miner_hash,
            &MinerStats {
                miner_lock_hash: miner_hash.clone(),
                blocks_count: 10,
                last_block_number: 99,
            },
        )
        .unwrap();
    core_store
        .put_miner_stats(
            &excluded_date,
            &[0x77; 32],
            &MinerStats {
                miner_lock_hash: vec![0x77; 32],
                blocks_count: 90,
                last_block_number: 1,
            },
        )
        .unwrap();
    // The indexed tip is today, so its last complete day is yesterday.
    seed_tip_block_on_utc8_day(
        &core_store,
        50,
        &(latest_complete_date + chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string(),
    );

    let config = test_config_with_append_only(core_store, append_only_store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/charts/miner-address-distribution")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["totalBlocks"], 10);
    assert_eq!(json["data"][0]["blocksMined"], 10);
    assert_eq!(json["windowDays"], 7);
    assert_eq!(
        json["fromDate"],
        (latest_complete_date - chrono::Duration::days(6))
            .format("%Y-%m-%d")
            .to_string()
    );
    assert_eq!(
        json["toDate"],
        latest_complete_date.format("%Y-%m-%d").to_string()
    );
    assert_eq!(
        json["data"][0]["minerLockHash"],
        format!("0x{}", hex::encode(&miner_hash))
    );
    assert!(json["data"][0]["address"]
        .as_str()
        .unwrap()
        .starts_with("ckb1"));
}

/// Regression (STATS-014, review B): the miner distribution's "last 7 complete
/// days" came from the wall clock. An indexer that lags the chain (here by
/// years) then reported an empty window of days it has not indexed, while
/// its own complete days went unshown. The window ends at the chain's last
/// complete day by the median-time rule.
#[tokio::test]
async fn test_miner_distribution_window_ends_at_the_chain_s_last_complete_day() {
    let store = test_store();
    for (date, blocks) in [("20240115", 10), ("20240108", 90)] {
        store
            .put_miner_stats(
                date,
                &[0x66; 32],
                &MinerStats {
                    miner_lock_hash: vec![0x66; 32],
                    blocks_count: blocks,
                    last_block_number: 1,
                },
            )
            .unwrap();
    }
    seed_tip_block_on_utc8_day(&store, 50, "2024-01-16");
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, "/charts/miner-address-distribution").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["fromDate"], "2024-01-09", "{json}");
    assert_eq!(json["toDate"], "2024-01-15", "{json}");
    assert_eq!(json["totalBlocks"], 10, "{json}");
}

#[tokio::test]
async fn test_secondary_issuance_chart_exposes_exact_verifier_values() {
    const CKB: i128 = 100_000_000;

    let core_store = test_store();
    let append_only_store = test_append_only_store();
    let snapshot = DaoDailySnapshot {
        date: "2026-08-07".to_string(),
        total_deposited: 0,
        depositors_count: 0,
        new_deposits: 0,
        withdrawals: 0,
        compensation: 10 * CKB,
        cumulative_deposit_amount: 0,
        total_issuance: 0,
        secondary_pool: 50 * CKB,
        occupied_capacity: 0,
        cum_miner_secondary: 40 * CKB,
        cum_dao_compensation: 30 * CKB,
        cum_treasury: 30 * CKB,
        unclaimed_compensation: 20 * CKB,
        frozen_phase1_compensation: 5 * CKB,
        cumulative_depositors: 0,
        daily_depositor_addresses: 0,
        protocol_deposited: None,
    };
    let snapshot_key = ckbadger_store::keys::encode_stats_key(
        ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
        b"20260807",
    );
    core_store
        .put_cf(
            core_store.cf_stats_dao(),
            &snapshot_key,
            &bincode::serialize(&snapshot).unwrap(),
        )
        .unwrap();
    seed_tip_block_on_utc8_day(&core_store, 1, "2026-08-08");

    let config = test_config_with_append_only(core_store, append_only_store);
    let app = create_router(config).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/charts/secondary-issuance")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["data"][0]["protocolTotalShannons"], "10000000000");
    assert_eq!(json["data"][0]["phase1CompensationShannons"], "500000000");
    assert_eq!(json["data"][0]["values"]["mining"], "40");
    assert_eq!(json["data"][0]["values"]["compensation"], "30");
    assert_eq!(json["data"][0]["values"]["burnt"], "30");
}

#[tokio::test]
async fn test_inflation_rate_uses_exact_trailing_year_dao_snapshots() {
    let core_store = test_store();
    let append_only_store = test_append_only_store();

    let utc8 = chrono::FixedOffset::east_opt(ckbadger_common::CKB_UTC8_OFFSET).unwrap();
    let end_date = chrono::Utc::now().with_timezone(&utc8).date_naive() - chrono::Duration::days(1);
    let incomplete_tip_date = end_date + chrono::Duration::days(1);
    let start_date = end_date - chrono::Duration::days(365);

    let snapshot = |date: chrono::NaiveDate,
                    total_issuance: i128,
                    secondary_pool: i128,
                    claimed_compensation: i128,
                    cum_miner_secondary: i128,
                    cum_dao_compensation: i128,
                    cum_treasury: i128,
                    unclaimed_compensation: i128| DaoDailySnapshot {
        date: date.format("%Y-%m-%d").to_string(),
        total_deposited: 0,
        depositors_count: 0,
        new_deposits: 0,
        withdrawals: 0,
        compensation: claimed_compensation,
        cumulative_deposit_amount: 0,
        total_issuance,
        secondary_pool,
        occupied_capacity: 0,
        cum_miner_secondary,
        cum_dao_compensation,
        cum_treasury,
        unclaimed_compensation,
        frozen_phase1_compensation: 0,
        cumulative_depositors: 0,
        daily_depositor_addresses: 0,
        protocol_deposited: None,
    };

    // C grows by 10%; exact cumulative secondary issuance
    // (miner + S + claimed) grows by 2%, leaving 8% primary dilution.
    // The chart must use that exact formula rather than summing the stacked
    // components: `cum_dao_compensation` already contains `unclaimed`, which is
    // exactly the part of S that `cum_treasury` excludes.
    let mut rows = Vec::new();
    for day_offset in 0..=365_i64 {
        let scale = i128::from(day_offset);
        let total_issuance = 1_000_000_000 + 100_000_000 * scale / 365;
        let cum_miner = 40_000_000 + 10_000_000 * scale / 365;
        let claimed = 10_000_000 + 5_000_000 * scale / 365;
        let secondary_pool = 50_000_000 + 5_000_000 * scale / 365;
        let unclaimed = 20_000_000 + 10_000_000 * scale / 365;
        let cum_dao = claimed + unclaimed;
        let treasury = secondary_pool - unclaimed;
        rows.push(snapshot(
            start_date + chrono::Duration::days(day_offset),
            total_issuance,
            secondary_pool,
            claimed,
            cum_miner,
            cum_dao,
            treasury,
            unclaimed,
        ));
    }
    rows.push(snapshot(
        incomplete_tip_date,
        1_200_000_000,
        60_000_000,
        20_000_000,
        60_000_000,
        55_000_000,
        25_000_000,
        35_000_000,
    ));

    for row in rows {
        let date_key = row.date.replace('-', "");
        let key = ckbadger_store::keys::encode_stats_key(
            ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
            date_key.as_bytes(),
        );
        core_store
            .put_cf(
                core_store.cf_stats_dao(),
                &key,
                &bincode::serialize(&row).unwrap(),
            )
            .unwrap();
    }
    let tip_timestamp = incomplete_tip_date
        .and_hms_opt(12, 0, 0)
        .unwrap()
        .and_local_timezone(utc8)
        .single()
        .unwrap()
        .timestamp_millis();
    let mut batch = StoreBatch::new(core_store.as_ref());
    // The only block: the whole median-time window, at noon of the tip day.
    batch.put_block_header(
        0,
        &CachedBlockHeader {
            hash: vec![0x55; 32],
            timestamp: tip_timestamp,
            epoch_number: 0,
            epoch_index: 1,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: tip_timestamp,
        },
    );
    batch.commit().unwrap();

    let config = test_config_with_append_only(core_store, append_only_store);
    let app = create_router(config).await;
    let request = Request::builder()
        .uri("/api/v1/charts/inflation-rate")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["date"], end_date.format("%Y-%m-%d").to_string());
    assert_eq!(data[0]["value"], "10.0000");
    assert_eq!(data[0]["value2"], "8.0000");
}

#[tokio::test]
async fn test_inflation_rate_forward_fills_testnet_genesis_blockless_days() {
    let core_store = test_store();
    let append_only_store = test_append_only_store();
    let utc8 = chrono::FixedOffset::east_opt(ckbadger_common::CKB_UTC8_OFFSET).unwrap();
    let genesis_date = chrono::NaiveDate::from_ymd_opt(2020, 5, 12).unwrap();
    let first_mined_date = chrono::NaiveDate::from_ymd_opt(2020, 5, 22).unwrap();
    let last_complete_date = chrono::NaiveDate::from_ymd_opt(2021, 5, 22).unwrap();
    let incomplete_tip_date = last_complete_date + chrono::Duration::days(1);

    let snapshot = |date: chrono::NaiveDate, total_issuance: i128| DaoDailySnapshot {
        date: date.format("%Y-%m-%d").to_string(),
        total_deposited: 0,
        depositors_count: 0,
        new_deposits: 0,
        withdrawals: 0,
        compensation: 0,
        cumulative_deposit_amount: 0,
        total_issuance,
        secondary_pool: 0,
        occupied_capacity: 0,
        cum_miner_secondary: 0,
        cum_dao_compensation: 0,
        cum_treasury: 0,
        unclaimed_compensation: 0,
        frozen_phase1_compensation: 0,
        cumulative_depositors: 0,
        daily_depositor_addresses: 0,
        protocol_deposited: None,
    };

    let mut rows = vec![snapshot(genesis_date, 1_000_000_000)];
    let mut date = first_mined_date;
    while date <= incomplete_tip_date {
        let elapsed_days = date.signed_duration_since(genesis_date).num_days();
        rows.push(snapshot(
            date,
            1_000_000_000 + i128::from(elapsed_days) * 1_000_000,
        ));
        date += chrono::Duration::days(1);
    }

    for row in rows {
        let date_key = row.date.replace('-', "");
        let key = ckbadger_store::keys::encode_stats_key(
            ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
            date_key.as_bytes(),
        );
        core_store
            .put_cf(
                core_store.cf_stats_dao(),
                &key,
                &bincode::serialize(&row).unwrap(),
            )
            .unwrap();
    }

    let tip_timestamp = incomplete_tip_date
        .and_hms_opt(12, 0, 0)
        .unwrap()
        .and_local_timezone(utc8)
        .single()
        .unwrap()
        .timestamp_millis();
    let mut batch = StoreBatch::new(core_store.as_ref());
    // Genesis, the first mined block, then 37 one-second-apart headers ending
    // at the tip. Their effective chain times are monotonic, so the tip's
    // `stats_day` marks the current incomplete day for this chart.
    let mut headers = vec![
        (0, 1_589_276_230_000), // testnet genesis: 2020-05-12 17:37:10 UTC+8
        (1, 1_590_137_711_584), // first mined block: 2020-05-22 16:55:11.584 UTC+8
    ];
    headers.extend((2..=38).map(|n| (n, tip_timestamp - (38 - n) * 1_000)));
    for (number, timestamp) in headers {
        batch.put_block_header(
            number,
            &CachedBlockHeader {
                hash: vec![number as u8; 32],
                timestamp,
                epoch_number: 0,
                epoch_index: number as i32,
                epoch_length: 1800,
                dao: vec![0; 32],
                transactions_count: 1,
                uncles_count: 0,
                proposals_count: 0,
                compact_target: 0,
                miner_lock_hash: None,
                cycles: None,
                chain_time_ms: timestamp,
            },
        );
    }
    batch.commit().unwrap();

    let config = test_config_with_append_only(core_store, append_only_store);
    let app = create_router(config).await;
    let request = Request::builder()
        .uri("/api/v1/charts/inflation-rate")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 11);
    assert_eq!(data.first().unwrap()["date"], "2021-05-12");
    assert_eq!(data.last().unwrap()["date"], "2021-05-22");
    assert!(data.iter().all(|point| point["value"] == point["value2"]));
}

#[tokio::test]
async fn test_inflation_rate_rejects_missing_snapshot_on_block_bearing_day() {
    let core_store = test_store();
    let append_only_store = test_append_only_store();
    let utc8 = chrono::FixedOffset::east_opt(ckbadger_common::CKB_UTC8_OFFSET).unwrap();
    let first_date = chrono::NaiveDate::from_ymd_opt(2026, 2, 15).unwrap();
    let missing_date = first_date + chrono::Duration::days(1);
    let next_snapshot_date = missing_date + chrono::Duration::days(1);
    let incomplete_tip_date = next_snapshot_date + chrono::Duration::days(1);

    for (date, total_issuance) in [
        (first_date, 1_000_000_000),
        (next_snapshot_date, 1_001_000_000),
        (incomplete_tip_date, 1_002_000_000),
    ] {
        let row = DaoDailySnapshot {
            date: date.format("%Y-%m-%d").to_string(),
            total_deposited: 0,
            depositors_count: 0,
            new_deposits: 0,
            withdrawals: 0,
            compensation: 0,
            cumulative_deposit_amount: 0,
            total_issuance,
            secondary_pool: 0,
            occupied_capacity: 0,
            cum_miner_secondary: 0,
            cum_dao_compensation: 0,
            cum_treasury: 0,
            unclaimed_compensation: 0,
            frozen_phase1_compensation: 0,
            cumulative_depositors: 0,
            daily_depositor_addresses: 0,
            protocol_deposited: None,
        };
        let date_key = row.date.replace('-', "");
        let key = ckbadger_store::keys::encode_stats_key(
            ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
            date_key.as_bytes(),
        );
        core_store
            .put_cf(
                core_store.cf_stats_dao(),
                &key,
                &bincode::serialize(&row).unwrap(),
            )
            .unwrap();
    }

    let timestamp = |date: chrono::NaiveDate| {
        date.and_hms_opt(12, 0, 0)
            .unwrap()
            .and_local_timezone(utc8)
            .single()
            .unwrap()
            .timestamp_millis()
    };
    let mut batch = StoreBatch::new(core_store.as_ref());
    for (number, date) in [
        (0, first_date),
        (1, missing_date),
        (2, next_snapshot_date),
        (3, incomplete_tip_date),
    ] {
        batch.put_block_header(
            number,
            &CachedBlockHeader {
                hash: vec![number as u8; 32],
                timestamp: timestamp(date),
                epoch_number: 0,
                epoch_index: number as i32,
                epoch_length: 1800,
                dao: vec![0; 32],
                transactions_count: 1,
                uncles_count: 0,
                proposals_count: 0,
                compact_target: 0,
                miner_lock_hash: None,
                cycles: None,
                chain_time_ms: timestamp(date),
            },
        );
    }
    batch.commit().unwrap();

    let config = test_config_with_append_only(core_store, append_only_store);
    let app = create_router(config).await;
    let request = Request::builder()
        .uri("/api/v1/charts/inflation-rate")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(json["message"]
        .as_str()
        .unwrap()
        .contains("missing_date=2026-02-16, first_block=1"));
}

#[tokio::test]
async fn test_hodl_wave_chart_empty_db() {
    let store = test_store();
    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/charts/hodl-wave")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["title"], "CKB HODL Wave");
    assert!(json["data"].as_array().unwrap().is_empty());
    assert_eq!(json["series"].as_array().unwrap().len(), 8);
}

#[tokio::test]
async fn test_hodl_wave_chart_with_data() {
    let store = test_store();

    // Insert test HODL wave data
    store
        .put_hodl_wave(
            "20240115",
            &ckbadger_store::types::DailyHodlWave {
                band_24h: 100_00000000,
                band_1d_1w: 200_00000000,
                band_1w_1m: 300_00000000,
                band_1m_3m: 400_00000000,
                band_3m_6m: 500_00000000,
                band_6m_1y: 600_00000000,
                band_1y_3y: 700_00000000,
                band_gt_3y: 800_00000000,
                holder_count: 42_000,
            },
        )
        .unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/charts/hodl-wave")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(json["title"], "CKB HODL Wave");
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["date"], "2024-01-15");
    // Verify holderCount is present
    assert_eq!(data[0]["values"]["holderCount"], "42000");
    // Verify percentage values are present (all should be > 0)
    let v24h: f64 = data[0]["values"]["24h"].as_str().unwrap().parse().unwrap();
    assert!(v24h > 0.0 && v24h < 100.0);
    // Series should have 8 entries
    assert_eq!(json["series"].as_array().unwrap().len(), 8);
}

/// The chart page draws five bands (the chart-hero board, lane D1): the eight age bands with their
/// young neighbours merged, oldest first. A merged band is a new figure, so it is computed here from
/// the bands' exact capacities, never summed by the page from the rounded percentages: 1 to 6
/// months is 400 + 500 of 3,600 (25.00), under 1 month 100 + 200 + 300 of 3,600 (16.666…, cut
/// 16.66, as every percentage of this route since the D1 hand-back's item 1; it was half up, 16.67).
/// Cut parts can miss a merged band by a hundredth (three thirds cut to 33.33 each, 99.99
/// together, where the whole is 100.00).
#[tokio::test]
async fn test_hodl_wave_chart_draws_five_bands_merged_from_exact_capacities() {
    let store = test_store();
    store
        .put_hodl_wave(
            "20240115",
            &ckbadger_store::types::DailyHodlWave {
                band_24h: 100_00000000,
                band_1d_1w: 200_00000000,
                band_1w_1m: 300_00000000,
                band_1m_3m: 400_00000000,
                band_3m_6m: 500_00000000,
                band_6m_1y: 600_00000000,
                band_1y_3y: 700_00000000,
                band_gt_3y: 800_00000000,
                holder_count: 42_000,
            },
        )
        .unwrap();
    let app = create_router(test_config(store)).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/charts/hodl-wave")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    let bands = json["bands"].as_array().expect("bands");
    let shape: Vec<(String, String, Vec<String>)> = bands
        .iter()
        .map(|band| {
            (
                band["key"].as_str().unwrap().to_string(),
                band["label"].as_str().unwrap().to_string(),
                band["members"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|m| m.as_str().unwrap().to_string())
                    .collect(),
            )
        })
        .collect();
    let owned = |key: &str, label: &str, members: &[&str]| {
        (
            key.to_string(),
            label.to_string(),
            members.iter().map(|m| m.to_string()).collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        shape,
        vec![
            owned("gt3y", "3 years or more", &["gt3y"]),
            owned("1y3y", "1 to 3 years", &["1y3y"]),
            owned("6m1y", "6 to 12 months", &["6m1y"]),
            owned("1m6m", "1 to 6 months", &["3m6m", "1m3m"]),
            owned("lt1m", "under 1 month", &["1w1m", "1d1w", "24h"]),
        ]
    );
    let values = &json["data"][0]["values"];
    assert_eq!(values["gt3y"], "22.22");
    assert_eq!(values["1y3y"], "19.44");
    // re-pinned for the D1 hand-back, item 1: cut, never rounded (were 16.67, 16.67, 2.78)
    assert_eq!(values["6m1y"], "16.66");
    assert_eq!(values["1m6m"], "25.00");
    assert_eq!(values["lt1m"], "16.66");
    assert_eq!(values["24h"], "2.77");
    // the eight bands stay, for the table under the chart, named in the drawn bands' words (lane
    // D1's third round, N5: one band, one spelling on the page)
    let labels: Vec<&str> = json["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|series| series["label"].as_str().unwrap())
        .collect();
    assert_eq!(
        labels,
        [
            "3 years or more",
            "1 to 3 years",
            "6 to 12 months",
            "3 to 6 months",
            "1 to 3 months",
            "1 week to 1 month",
            "1 day to 1 week",
            "under 1 day",
        ]
    );
}

/// A chart page states a percentage as the exact value cut, never rounded (the D1 hand-back,
/// item 1): a rounded share can show a digit that is not on chain. Two of three CKB unmoved for
/// three years is 66.666…%: half up 66.67, cut 66.66.
#[tokio::test]
async fn test_hodl_wave_chart_cuts_its_shares_never_rounds() {
    let store = test_store();
    store
        .put_hodl_wave(
            "20240115",
            &ckbadger_store::types::DailyHodlWave {
                band_gt_3y: 2,
                band_24h: 1,
                holder_count: 1,
                ..Default::default()
            },
        )
        .unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, "/charts/hodl-wave").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let values = &json["data"][0]["values"];
    assert_eq!(values["gt3y"], "66.66");
    assert_eq!(values["24h"], "33.33");
    assert_eq!(values["lt1m"], "33.33");
    assert_eq!(values["1m6m"], "0.00");
}

/// The whole a chart page's sentence states is the route's (the D1 hand-back, item 2): knowledge by
/// kind partitions the day's knowledge size, and the route sends that size beside its parts.
#[tokio::test]
async fn test_knowledge_composition_chart_states_its_whole() {
    let store = test_store();
    store
        .put_daily_stats("20240115", &knowledge_size_day(100_000_000_000))
        .unwrap();
    seed_tip_block_on_utc8_day(&store, 10, "2024-01-16");
    let state = test_app_state(test_config(store));
    // No typed scripts: the whole knowledge size is plain transfer cells.
    let app = router_from_state(state);
    let (status, json) = get_json(&app, "/charts/common-knowledge-composition").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let values = &json["data"][0]["values"];
    assert_eq!(values["knowledgeSize"], "1000", "{json}");
    assert_eq!(values["knowledgeSize"], values["transfer"], "{json}");
}

/// One kind per transaction (F-6): the route states the day's `activityCount`, the sum of its
/// `kindCounts`, the one number the pages' kinds partition; the DAO kind counts DAO transactions
/// and the DAO's actions are `protocolActionCounts`. Re-pinned on purpose when F-6 merged into the
/// readability line: the route stated `kindOccurrences` (52, the overlapping kinds summed) and
/// `daoCount` (4, the DAO's actions), which carried the overlap and are gone.
#[tokio::test]
async fn test_daily_activities_state_their_activities_and_kinds() {
    let store = test_store();
    store
        .put_daily_activity_stats(
            "20240115",
            &ckbadger_store::types::DailyActivityStats {
                kind_counts: ckbadger_store::ActivityKindCounts {
                    dao: 2,
                    token: 3,
                    object: 4,
                    identity: 5,
                    protocol: 1,
                    script: 6,
                    ckb: 30,
                },
                coinbase_count: 7,
                protocol_action_counts: [
                    ("dao:deposit".to_string(), 2),
                    ("dao:withdraw_complete".to_string(), 1),
                    ("dao:withdraw_request".to_string(), 1),
                ]
                .into_iter()
                .collect(),
                ..Default::default()
            },
        )
        .unwrap();
    seed_tip_block_on_utc8_day(&store, 10, "2024-01-16");
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, "/stats/daily-activities?days=0").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    // 2 + 3 + 4 + 5 + 1 + 6 + 30: the kinds partition the day's activities
    assert_eq!(json[0]["activityCount"], 51, "{json}");
    // the two DAO transactions, not their four actions
    assert_eq!(json[0]["kindCounts"]["dao"], 2, "{json}");
    assert_eq!(json[0]["protocolActionCounts"]["dao:deposit"], 2, "{json}");
    assert_eq!(json[0]["coinbaseCount"], 7, "{json}");
    for gone in ["kindOccurrences", "daoCount", "userTransactionCount"] {
        assert!(json[0].get(gone).is_none(), "{gone}: {json}");
    }
}

/// The P3 follow-up's 2b: the Transactions and Activities pages state the day's user transactions
/// as the route's figure and subtract nothing. Since F-6 that figure is `activityCount`, read from
/// the day's activity row alone (one calculation path), so the route needs no chain row. Re-pinned
/// on purpose when F-6 merged: the route stated `userTransactionCount`, the chain row's
/// transactions less the activity row's cellbases (23,000 and 22,110 here), and refused a day whose
/// chain row was missing or held fewer transactions than cellbases (the test
/// `test_daily_activities_refuse_a_day_whose_counts_disagree`). The two counts are one number
/// now; that a day's activities and cellbases are its transactions is verify S39's
/// (`daily_activity_kinds_partition_transactions`), whose tests
/// `daily_kinds_check_fails_naming_the_day_whose_transactions_are_in_no_kind` and
/// `daily_kinds_check_passes_when_kinds_and_cellbases_are_the_days_transactions` pin the refusal by
/// the day's date.
#[tokio::test]
async fn test_daily_activities_state_the_day_s_user_transactions() {
    let store = test_store();
    for (date, cellbases, activities) in [("20240114", 8_000, 23_000), ("20240115", 7_990, 22_110)]
    {
        store
            .put_daily_activity_stats(
                date,
                &ckbadger_store::types::DailyActivityStats {
                    kind_counts: ckbadger_store::ActivityKindCounts {
                        script: 1_000,
                        ckb: activities - 1_000,
                        ..Default::default()
                    },
                    coinbase_count: cellbases,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    seed_tip_block_on_utc8_day(&store, 10, "2024-01-16");
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, "/stats/daily-activities?days=0").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json[0]["activityCount"], 23_000, "{json}");
    assert_eq!(json[0]["coinbaseCount"], 8_000, "{json}");
    assert_eq!(json[1]["activityCount"], 22_110, "{json}");
    assert_eq!(json[1]["coinbaseCount"], 7_990, "{json}");
}

/// Cell size states its wholes (the D1 hand-back, item 2): the page's "of live cells" and "of it"
/// divide by the live cells and the occupied CKB the route counts from its own snapshot.
#[tokio::test]
async fn test_cell_size_chart_states_its_wholes() {
    let store = test_store();
    store
        .put_cell_distribution(
            "20240115",
            &ckbadger_store::types::DailyCellDistribution {
                size_bucket_counts: [10, 20, 30, 40, 50, 60],
                size_bucket_capacities: [
                    1_000_000_000,
                    2_000_000_000,
                    3_000_000_000,
                    4_000_000_000,
                    5_000_000_000,
                    6_000_000_050,
                ],
            },
        )
        .unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, "/charts/cell-size-distribution").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["liveCells"], "210", "{json}");
    assert_eq!(json["occupiedCapacity"], "210.0000005", "{json}");
    assert_eq!(json["data"].as_array().unwrap().len(), 6, "{json}");
}

#[tokio::test]
async fn test_asset_ecosystem_returns_expected_structure() {
    let store = test_store();
    // A complete header, DAO snapshot and genesis baseline are all required
    // for the asset percentages and Common Knowledge Size.
    seed_knowledge_size_fixture(&store, 519_967_746_700_000_000);

    // Seed one token so the warmup cache populates CACHE_KEY_ASSETS_TOKEN.
    put_token_as_indexed(
        &store,
        &[0xAA; 32],
        &TokenInfo {
            type_code_hash: vec![0x01; 32],
            hash_type: 1,
            type_args: vec![0x02; 20],
            standard: "xudt".to_string(),
            name: Some("TestToken".to_string()),
            symbol: Some("TT".to_string()),
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 1,
            icon_url: None,
            description: None,
            transfers_count: 10,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        },
    )
    .unwrap();
    // Seed holder entries in CF_TOKEN_HOLDERS so the live scan finds them.
    {
        let mut batch = StoreBatch::new(store.as_ref());
        batch.put_token_holder(&[0xAA; 32], &[0x01; 32], 500_000);
        batch.put_token_holder(&[0xAA; 32], &[0x02; 32], 500_000);
        batch.commit().unwrap();
    }
    store
        .put_token_daily_delta(
            &[0xAA; 32],
            20240101,
            &TokenDailyDelta {
                owned_capacity_delta: 500_00000000,
                owned_knowledge_delta: 300_00000000,
                tx_count: 1,
                ..Default::default()
            },
        )
        .unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/statistics/asset-ecosystem")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    // Verify top-level structure (response is the struct directly, not wrapped in "data")
    assert!(json["topTokens"].is_array(), "topTokens should be an array");
    assert!(
        json["capacityBreakdown"].is_array(),
        "capacityBreakdown should be an array"
    );
    assert!(
        json["totalLiveCapacityCkb"].is_string(),
        "totalLiveCapacityCkb should be a string"
    );
    assert!(
        json["totalKnowledgeSizeCkb"].is_string(),
        "totalKnowledgeSizeCkb should be a string"
    );

    // Verify seeded token appears in topTokens
    let top_tokens = json["topTokens"].as_array().unwrap();
    assert_eq!(top_tokens.len(), 1);
    assert_eq!(top_tokens[0]["name"], "TestToken");
    assert_eq!(top_tokens[0]["symbol"], "TT");
    assert_eq!(top_tokens[0]["holdersCount"], 2);

    // Verify capacity breakdown has the expected categories
    let breakdown = json["capacityBreakdown"].as_array().unwrap();
    let categories: Vec<&str> = breakdown
        .iter()
        .map(|c| c["category"].as_str().unwrap())
        .collect();
    assert_eq!(categories, vec!["dao", "tokens", "objects", "other"]);
}

/// Regression (C3): the capacity breakdown must be a share of TOTAL LIVE
/// CAPACITY (C − S from the tip header's DAO field), not of the snapshot
/// knowledge size. The old denominator counted occupied bytes only while the
/// dao numerator was full deposit capacity (mostly free capacity), producing
/// a self-contradictory 161% DAO share whose violation the `other` clamp
/// silently masked.
#[tokio::test]
async fn test_asset_ecosystem_breakdown_is_share_of_total_live_capacity() {
    let store = test_store();

    // Tip header DAO field with realistic mainnet magnitudes:
    // C = 47.9B CKB total issuance, S = 0.3B CKB unissued secondary
    // ⇒ total live capacity C − S = 47.6B CKB.
    let total_issuance_c: u64 = 4_790_000_000_000_000_000;
    let unissued_secondary_s: u64 = 30_000_000_000_000_000;
    let mut dao_field = vec![0u8; 32];
    dao_field[0..8].copy_from_slice(&total_issuance_c.to_le_bytes());
    dao_field[16..24].copy_from_slice(&unissued_secondary_s.to_le_bytes());

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        200,
        &CachedBlockHeader {
            hash: vec![0x66; 32],
            timestamp: 1_800_000_000_000,
            epoch_number: 42,
            epoch_index: 10,
            epoch_length: 1800,
            dao: dao_field,
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_800_000_000_000,
        },
    );
    batch.commit().unwrap();

    // DAO snapshot: 8.37B CKB deposited but only 5.2B CKB knowledge size —
    // deposits are mostly free capacity, so deposited > knowledge is the
    // structural norm, and the old knowledge denominator showed dao = 160.96%.
    let snapshot = DaoDailySnapshot {
        date: "2026-07-30".to_string(),
        total_deposited: 837_000_000_000_000_000,
        depositors_count: 100,
        new_deposits: 5,
        withdrawals: 2,
        compensation: 0,
        cumulative_deposit_amount: 0,
        total_issuance: total_issuance_c as i128,
        secondary_pool: unissued_secondary_s as i128,
        occupied_capacity: 520_000_000_000_000_000,
        cum_miner_secondary: 0,
        cum_dao_compensation: 0,
        cum_treasury: 0,
        unclaimed_compensation: 0,
        frozen_phase1_compensation: 0,
        cumulative_depositors: 0,
        daily_depositor_addresses: 0,
        protocol_deposited: None,
    };
    let snapshot_key = ckbadger_store::keys::encode_stats_key(
        ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
        b"20260730",
    );
    store
        .put_cf(
            store.cf_stats_dao(),
            &snapshot_key,
            &bincode::serialize(&snapshot).unwrap(),
        )
        .unwrap();

    // One token (500 CKB owned capacity) so the tokens share is non-zero.
    put_token_as_indexed(
        &store,
        &[0xAA; 32],
        &TokenInfo {
            type_code_hash: vec![0x01; 32],
            hash_type: 1,
            type_args: vec![0x02; 20],
            standard: "xudt".to_string(),
            name: Some("TestToken".to_string()),
            symbol: Some("TT".to_string()),
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 1,
            icon_url: None,
            description: None,
            transfers_count: 10,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        },
    )
    .unwrap();
    {
        let mut batch = StoreBatch::new(store.as_ref());
        batch.put_token_holder(&[0xAA; 32], &[0x01; 32], 500_000);
        batch.commit().unwrap();
    }
    store
        .put_token_daily_delta(
            &[0xAA; 32],
            20240101,
            &TokenDailyDelta {
                owned_capacity_delta: 500_00000000,
                owned_knowledge_delta: 300_00000000,
                tx_count: 1,
                ..Default::default()
            },
        )
        .unwrap();

    // The standalone knowledge stat is U − virtual_occupied, so the mainnet
    // baseline must be present.
    seed_genesis_baseline(&store);

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/statistics/asset-ecosystem")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    // The denominator is exposed alongside the standalone knowledge stat.
    assert_eq!(json["totalLiveCapacityCkb"], "47600000000");
    // 520_000_000_000_000_000 (U) − 504_000_000_000_000_000 (virtual occupied)
    assert_eq!(json["totalKnowledgeSizeCkb"], "160000000");

    let breakdown = json["capacityBreakdown"].as_array().unwrap();
    let pct_of = |category: &str| -> f64 {
        breakdown
            .iter()
            .find(|c| c["category"] == category)
            .unwrap_or_else(|| panic!("missing category {category}"))["percentage"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap()
    };

    // dao = 8.37B / 47.6B = 17.58% — a share of live capacity, never >100%.
    let dao_pct = pct_of("dao");
    assert!(
        (15.0..18.0).contains(&dao_pct),
        "dao share of live capacity must be ~17.58%, got {dao_pct}"
    );

    let pct_sum: f64 = ["dao", "tokens", "objects", "other"]
        .iter()
        .map(|c| pct_of(c))
        .sum();
    assert!(
        (99.9..=100.01).contains(&pct_sum),
        "category shares must partition live capacity, got {pct_sum}"
    );
}

// ============================================================
// Exact activity summary: chain-time window and cross-hour address dedup
// ============================================================

/// The page-phase review's SHOULD 5 (the P3 follow-up): the home card's script shares divided by a
/// total the page summed from scriptCounts, and its "others" row was summed in the page too. The
/// route states them: the scripts ranked by calls (ties by code hash), every call counted
/// (`scriptCalls`), and the scripts after the five largest with their calls (`scriptRest`).
#[tokio::test]
async fn test_activity_summary_24h_states_its_script_calls_and_the_rest() {
    use ckbadger_store::types::{ParticipantDelta, ParticipantId, TxActions, TypeCallEntry};
    use ckbadger_store::StoreBatch;

    let store = test_store();
    let tip_time = 1_700_000_000_000i64;
    let mut batch = StoreBatch::new(&store);
    batch.put_block_header(
        1,
        &CachedBlockHeader {
            hash: vec![1; 32],
            timestamp: tip_time,
            chain_time_ms: tip_time,
            epoch_number: 0,
            epoch_index: 0,
            epoch_length: 1,
            dao: vec![0; 32],
            transactions_count: 9,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
        },
    );
    // the calls each transaction makes, by code: 0x0a 4, 0x0b 3, 0x0c 3, 0x0d 2, 0x0e 2, 0x0f 1, 0x10 1
    let calls: [&[u8]; 4] = [
        &[0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10],
        &[0x0a, 0x0c, 0x0b, 0x0e, 0x0d],
        &[0x0b, 0x0c, 0x0a],
        &[0x0a],
    ];
    for (n, codes) in calls.iter().enumerate() {
        let tx_index = i32::try_from(n).unwrap() + 1;
        let actions = TxActions {
            tx_hash: vec![0x60 + n as u8; 32],
            block_hash: vec![1; 32],
            block_number: 1,
            tx_index,
            timestamp: tip_time,
            is_cellbase: false,
            protocol_actions: vec![],
            type_calls: codes
                .iter()
                .map(|code| TypeCallEntry {
                    type_code_hash: vec![*code; 32],
                    type_hash_type: 1,
                    type_args: vec![],
                })
                .collect(),
            lock_calls: vec![],
            recognized_type_codes: vec![],
            participants: vec![ParticipantDelta {
                id: ParticipantId::Lock([0x70 + n as u8; 32]),
                ckb_delta: 10,
                used_delta: 0,
                item_deltas: vec![],
                tags: 0,
                roles: 0,
            }],
        };
        batch.put_tx_actions(&actions);
        index_tx_of_actions(&mut batch, &actions);
    }
    // The block's cellbase, as every block has one: its `tx_index` row at position 0 and no
    // `activities` row (F-6: the window counts its cellbases from the canonical blocks' rows at
    // position 0, and refuses a block without one).
    index_tx_of_actions(
        &mut batch,
        &TxActions {
            tx_hash: vec![0x5f; 32],
            block_hash: vec![1; 32],
            block_number: 1,
            tx_index: 0,
            timestamp: tip_time,
            is_cellbase: true,
            protocol_actions: vec![],
            type_calls: vec![],
            lock_calls: vec![],
            recognized_type_codes: vec![],
            participants: vec![],
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, "/stats/activity-summary-24h").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let ranked: Vec<(String, u64)> = json["scriptCounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["codeHash"].as_str().unwrap()[..4].to_string(),
                e["count"].as_u64().unwrap(),
            )
        })
        .collect();
    let code = |b: &str, n: u64| (format!("0x{b}"), n);
    assert_eq!(
        ranked,
        vec![
            code("0a", 4),
            code("0b", 3),
            code("0c", 3),
            code("0d", 2),
            code("0e", 2),
            code("0f", 1),
            code("10", 1),
        ],
        "ranked by calls, ties by code hash: {json}"
    );
    assert_eq!(json["scriptCalls"], 16, "{json}");
    assert_eq!(
        json["scriptRest"],
        serde_json::json!({ "scripts": 2, "calls": 2 }),
        "{json}"
    );
}

/// The tests review's SHOULD 3 (the P3 follow-up): the 24 h summary's figures were pinned only on
/// a transfers-only seed, where every kind but one is 0, so a route that stated one wrongly
/// passed. Four transactions whose tags overlap (a token and an object; DAO actions beside a token
/// and a script call; an identity beside a script call), one of which takes three DAO actions.
/// Re-pinned on purpose when F-6 merged: each transaction is in exactly one kind, the activity
/// filter's, so `kindCounts` partition `activityCount`; the DAO kind counts its one transaction and
/// the three actions are `protocolActionCounts` (the route stated `daoCount` 3 and
/// `kindOccurrences` 10, the overlapping kinds summed).
#[tokio::test]
async fn test_activity_summary_24h_counts_each_transaction_in_one_kind_and_dao_actions_apart() {
    use ckbadger_store::types::{
        ParticipantDelta, ParticipantId, ProtocolAction, TxActions, TypeCallEntry, TAG_IDENTITY,
        TAG_OBJECT, TAG_TOKEN,
    };
    use ckbadger_store::StoreBatch;

    let store = test_store();
    let tip_time = 1_700_000_000_000i64;
    let mut batch = StoreBatch::new(&store);
    batch.put_block_header(
        1,
        &CachedBlockHeader {
            hash: vec![1; 32],
            timestamp: tip_time,
            chain_time_ms: tip_time,
            epoch_number: 0,
            epoch_index: 0,
            epoch_length: 1,
            dao: vec![0; 32],
            transactions_count: 5,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
        },
    );
    let call = || TypeCallEntry {
        type_code_hash: vec![0x3a; 32],
        type_hash_type: 1,
        type_args: vec![],
    };
    let dao = |action: &str| ProtocolAction::new("dao", action, serde_json::json!({}));
    // (tx index, tags, protocol actions, type calls)
    let rows: Vec<(i32, u16, Vec<ProtocolAction>, Vec<TypeCallEntry>)> = vec![
        // two deposits and a withdraw request, a token moved, a script called
        (
            1,
            TAG_TOKEN,
            vec![dao("deposit"), dao("deposit"), dao("withdraw_request")],
            vec![call()],
        ),
        // a token and an object
        (2, TAG_TOKEN | TAG_OBJECT, vec![], vec![]),
        // a plain transfer
        (3, 0, vec![], vec![]),
        // an identity and a script called
        (4, TAG_IDENTITY, vec![], vec![call()]),
    ];
    for (tx_index, tags, protocol_actions, type_calls) in rows {
        let actions = TxActions {
            tx_hash: vec![0x40 + tx_index as u8; 32],
            block_hash: vec![1; 32],
            block_number: 1,
            tx_index,
            timestamp: tip_time,
            is_cellbase: false,
            protocol_actions,
            type_calls,
            lock_calls: vec![],
            recognized_type_codes: vec![],
            participants: vec![ParticipantDelta {
                id: ParticipantId::Lock([0x50 + tx_index as u8; 32]),
                ckb_delta: 10,
                used_delta: 0,
                item_deltas: vec![],
                tags,
                roles: 0,
            }],
        };
        batch.put_tx_actions(&actions);
        index_tx_of_actions(&mut batch, &actions);
    }
    // The block's cellbase: its `tx_index` row at position 0 and no `activities` row, as the
    // indexer leaves it; the window counts it as a cellbase, in no kind.
    index_tx_of_actions(
        &mut batch,
        &TxActions {
            tx_hash: vec![0x3f; 32],
            block_hash: vec![1; 32],
            block_number: 1,
            tx_index: 0,
            timestamp: tip_time,
            is_cellbase: true,
            protocol_actions: vec![],
            type_calls: vec![],
            lock_calls: vec![],
            recognized_type_codes: vec![],
            participants: vec![],
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, "/stats/activity-summary-24h").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    // one kind each, by the classification's precedence: the DAO transaction is DAO (not a token
    // or a script call), the token-and-object one a token, the identity's an identity
    assert_eq!(json["activityCount"], 4, "{json}");
    assert_eq!(
        json["kindCounts"],
        serde_json::json!({
            "dao": 1, "token": 1, "object": 0, "identity": 1, "protocol": 0, "script": 0, "ckb": 1
        }),
        "{json}"
    );
    // the DAO's three actions, apart from the one transaction that took them
    assert_eq!(
        json["protocolActionCounts"],
        serde_json::json!({ "dao:deposit": 2, "dao:withdraw_request": 1 }),
        "{json}"
    );
    assert_eq!(json["coinbaseCount"], 1, "{json}");
    assert!(json.get("kindOccurrences").is_none(), "{json}");
    assert!(json.get("daoCount").is_none(), "{json}");
}

#[tokio::test]
async fn test_activity_summary_24h_uses_exact_chain_window_and_deduplicates_addresses() {
    use ckbadger_store::types::{ParticipantDelta, ParticipantId, TxActions};
    use ckbadger_store::StoreBatch;

    let store = test_store();
    let tip_time = 1_700_000_000_000i64;
    let cutoff = tip_time - 86_400_000;
    let mut batch = StoreBatch::new(&store);
    for (number, chain_time, raw_time) in [
        (0, cutoff - 1, cutoff - 1),
        (1, cutoff, cutoff),
        // Raw header time is older, but monotone effective chain time is in-window.
        (2, cutoff + 1, cutoff - 1),
        (3, tip_time, tip_time),
    ] {
        batch.put_block_header(
            number,
            &CachedBlockHeader {
                hash: vec![number as u8; 32],
                timestamp: raw_time,
                chain_time_ms: chain_time,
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
            },
        );
    }
    for (number, participants) in [
        (0, vec![(0xDD, 300)]),
        (1, vec![(0xCC, 200)]),
        (2, vec![(0xAA, 100)]),
        (3, vec![(0xAA, -50), (0xBB, 25)]),
    ] {
        let actions = TxActions {
            tx_hash: vec![number as u8 + 0x10; 32],
            block_hash: vec![number as u8; 32],
            block_number: number,
            tx_index: 1,
            timestamp: tip_time,
            is_cellbase: false,
            protocol_actions: vec![],
            type_calls: vec![],
            lock_calls: vec![],
            recognized_type_codes: vec![],
            participants: participants
                .into_iter()
                .map(|(hash, ckb_delta)| ParticipantDelta {
                    id: ParticipantId::Lock([hash; 32]),
                    ckb_delta,
                    used_delta: 0,
                    item_deltas: vec![],
                    tags: 0,
                    roles: 0,
                })
                .collect(),
        };
        batch.put_tx_actions(&actions);
        index_tx_of_actions(&mut batch, &actions);
        // Each block's cellbase: its `tx_index` row at position 0, and no
        // `activities` row, as the indexer leaves it.
        index_tx_of_actions(
            &mut batch,
            &TxActions {
                tx_hash: vec![number as u8 + 0x20; 32],
                tx_index: 0,
                is_cellbase: true,
                participants: vec![],
                ..actions
            },
        );
    }
    // Cross the 512-row page boundary. Every extra transaction reuses A, so
    // a paginated scan must count transactions while deduplicating addresses.
    for tx_index in 2..=521i32 {
        let actions = TxActions {
            tx_hash: vec![tx_index as u8; 32],
            block_hash: vec![2; 32],
            block_number: 2,
            tx_index,
            timestamp: tip_time,
            is_cellbase: false,
            protocol_actions: vec![],
            type_calls: vec![],
            lock_calls: vec![],
            recognized_type_codes: vec![],
            participants: vec![ParticipantDelta {
                id: ParticipantId::Lock([0xAA; 32]),
                ckb_delta: 1,
                used_delta: 0,
                item_deltas: vec![],
                tags: 0,
                roles: 0,
            }],
        };
        batch.put_tx_actions(&actions);
        index_tx_of_actions(&mut batch, &actions);
    }
    batch.commit().unwrap();
    for hour in 0..24 {
        store
            .put_hourly_activity_stats(
                &format!("20231115{hour:02}"),
                &ckbadger_store::DailyActivityStats {
                    kind_counts: ckbadger_store::ActivityKindCounts {
                        ckb: 1,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let old_started = std::time::Instant::now();
    let old_rows = store
        .list_hourly_activity_stats_since("2023111500")
        .unwrap();
    let old_elapsed = old_started.elapsed();
    assert_eq!(old_rows.len(), 24);
    let app = create_router(test_config(store.clone())).await;
    let fresh_started = std::time::Instant::now();
    let (status, json) = get_json(&app, "/stats/activity-summary-24h").await;
    let fresh_elapsed = fresh_started.elapsed();
    let cached_started = std::time::Instant::now();
    let (cached_status, cached) = get_json(&app, "/stats/activity-summary-24h").await;
    let cached_elapsed = cached_started.elapsed();
    assert_eq!(cached_status, StatusCode::OK);
    assert_eq!(cached, json);
    eprintln!(
        "activity24h fixture: old 24-bucket read={}us, exact fresh 524-tx/4-block response={}us, tip-hash cache hit={}us",
        old_elapsed.as_micros(), fresh_elapsed.as_micros(), cached_elapsed.as_micros()
    );
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["kindCounts"]["ckb"], 522,
        "all pages in (cutoff,tip] count"
    );
    assert_eq!(
        json["uniqueAddressCount"], 2,
        "same lock across hours counts once"
    );
    assert_eq!(json["activityCount"], 522);
    // Blocks 2 and 3 are in (cutoff, tip]: their two cellbases.
    assert_eq!(json["coinbaseCount"], 2);
    assert_eq!(json["totalCkbMoved"], "645");
    assert_eq!(json["hoursCovered"], 2);
    // the window's kinds, counted by the route (lists lane P3): no DAO transaction among them
    assert_eq!(json["kindCounts"]["dao"], 0);

    // A shallow reorg can replace the same-number tip before the TTL expires.
    // Its new hash must force a fresh window scan and address set.
    let mut new_tip = store.get_block_header(3).unwrap().unwrap();
    new_tip.hash = vec![0xF3; 32];
    let mut new_tx = store.get_tx_actions(3, 1, &[0x13; 32]).unwrap().unwrap();
    new_tx.block_hash = new_tip.hash.clone();
    new_tx.participants.push(ParticipantDelta {
        id: ParticipantId::Lock([0xEE; 32]),
        ckb_delta: 1,
        used_delta: 0,
        item_deltas: vec![],
        tags: 0,
        roles: 0,
    });
    let mut reorg_batch = StoreBatch::new(&store);
    reorg_batch.put_block_header(3, &new_tip);
    reorg_batch.put_tx_actions(&new_tx);
    reorg_batch.commit().unwrap();
    let (status, after_reorg) = get_json(&app, "/stats/activity-summary-24h").await;
    assert_eq!(status, StatusCode::OK, "{after_reorg}");
    assert_eq!(after_reorg["uniqueAddressCount"], 3);
    assert_eq!(after_reorg["totalCkbMoved"], "646");
}

/// Lane rd/api-lock-names (T N9): the 24 h summary's `scriptCounts` are keyed
/// by the pair and named by the code each pair runs, through the window the
/// route scans itself (`activity_window`), not only the daily rows: one
/// transaction calling the default lock by `type`, its code hash by `data` and
/// its binary by `data1` is three scripts.
#[tokio::test]
async fn activity_summary_24h_counts_and_names_each_script_by_its_pair() {
    let store = test_store();
    run_label_import_bundled(&store, "mainnet").unwrap();
    observe_default_lock_deployment(&store);
    let tip_time = 1_700_000_000_000i64;
    let mut batch = StoreBatch::new(&store);
    batch.put_block_header(
        0,
        &CachedBlockHeader {
            hash: vec![0; 32],
            timestamp: tip_time,
            chain_time_ms: tip_time,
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
        },
    );
    let default_lock = default_lock_code_hash();
    let binary = hex::decode(DEFAULT_LOCK_BINARY).unwrap();
    let actions = TxActions {
        recognized_type_codes: vec![],
        tx_hash: vec![0x10; 32],
        block_hash: vec![0; 32],
        block_number: 0,
        tx_index: 1,
        timestamp: tip_time,
        is_cellbase: false,
        protocol_actions: vec![],
        type_calls: vec![],
        lock_calls: [(&default_lock, 1i16), (&default_lock, 0), (&binary, 2)]
            .into_iter()
            .map(
                |(code_hash, hash_type)| ckbadger_store::types::LockCallEntry {
                    lock_code_hash: code_hash.clone(),
                    lock_hash_type: hash_type,
                    lock_args: vec![0x12; 20],
                },
            )
            .collect(),
        participants: vec![],
    };
    batch.put_tx_actions(&actions);
    index_tx_of_actions(&mut batch, &actions);
    // The block's cellbase, as the indexer leaves it: its `tx_index` row at
    // position 0 and no `activities` row (the window reads it there).
    index_tx_of_actions(
        &mut batch,
        &TxActions {
            tx_hash: vec![0x0f; 32],
            tx_index: 0,
            is_cellbase: true,
            lock_calls: vec![],
            ..actions.clone()
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, "/stats/activity-summary-24h").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let entries = json["scriptCounts"].as_array().unwrap();
    let entry = |code_hash: &[u8], hash_type: &str| {
        entries
            .iter()
            .find(|e| {
                e["codeHash"] == format!("0x{}", hex::encode(code_hash))
                    && e["hashType"] == hash_type
            })
            .unwrap_or_else(|| panic!("0x{} by {hash_type}: {json}", hex::encode(code_hash)))
    };
    assert_eq!(entries.len(), 3, "{json}");
    let by_type = entry(&default_lock, "type");
    assert_eq!(by_type["name"], "Default Lock", "{json}");
    assert!(by_type["nameBy"].is_null(), "{json}");
    assert_eq!(by_type["count"], 1, "{json}");
    let by_data = entry(&default_lock, "data");
    assert!(by_data["name"].is_null(), "{json}");
    assert!(by_data["nameBy"].is_null(), "{json}");
    let by_binary = entry(&binary, "data1");
    assert_eq!(by_binary["name"], "Default Lock", "{json}");
    assert_eq!(by_binary["nameBy"], "data1", "{json}");
}

// ============================================================
// F-6: a day's activity kinds are what the activity filter lists
// ============================================================

/// One complete UTC+8 day (2026-11-17) whose block 1 carries a transaction
/// of every kind, several with overlapping signals; its daily row is written
/// by the indexer's own live path (classify once, accumulate, merge into the
/// bucket). For every kind, the day's count is the number of transactions
/// `/activities?filter=<kind>` lists; the kinds sum to the day's
/// `activityCount` and to what the unfiltered feed lists ("All"); the rolling
/// 24 h window, which holds the same transactions, says the same. The DAO
/// split by action is read from `protocolActionCounts` (two deposits in one
/// transaction are one DAO transaction and two deposits).
#[tokio::test]
async fn daily_activity_kinds_are_what_the_activity_filter_lists_and_sum_to_all() {
    use ckbadger_store::types::{
        LockCallEntry, ParticipantDelta, ParticipantId, ProtocolAction, TxActions, TypeCallEntry,
        TAG_DAO, TAG_IDENTITY, TAG_LOCK_CALL, TAG_OBJECT, TAG_PROTOCOL, TAG_TOKEN, TAG_TYPE_CALL,
    };
    use ckbadger_store::{ClassifiedTxActions, DailyActivityStats, StoreBatch};

    let store = test_store();
    // 22:00 and 23:00 UTC+8 on the 17th; the tip at 00:30 on the 18th makes
    // the 17th complete, and its 24 h window still holds blocks 0 and 1.
    let times = [
        utc_ms("2026-11-17T14:00:00Z"),
        utc_ms("2026-11-17T15:00:00Z"),
        utc_ms("2026-11-17T16:30:00Z"),
    ];
    seed_block_headers_at(&store, &[(0, times[0]), (1, times[1]), (2, times[2])]);

    let tx =
        |index: i32, tags: u16, protocols: &[(&str, &str)], type_call: bool, lock_call: bool| {
            TxActions {
                recognized_type_codes: vec![],
                tx_hash: vec![0x40 + index as u8; 32],
                block_hash: vec![1; 32],
                block_number: 1,
                tx_index: index,
                timestamp: times[1],
                is_cellbase: index == 0,
                protocol_actions: protocols
                    .iter()
                    .map(|(p, a)| {
                        // A Fiber action names its cell's out point, as the
                        // indexer writes it (re-sync round B: the API
                        // resolves the action's channel from it, and refuses
                        // an action without one).
                        let metadata = if *p == "fiber" {
                            serde_json::json!({
                                "channelOutpoint": format!(
                                    "0x{}",
                                    hex::encode(ckbadger_store::keys::encode_fiber_outpoint(
                                        &[0x40 + index as u8; 32],
                                        0
                                    ))
                                )
                            })
                        } else {
                            serde_json::json!({})
                        };
                        ProtocolAction::new(*p, *a, metadata)
                    })
                    .collect(),
                type_calls: if type_call {
                    vec![TypeCallEntry {
                        type_code_hash: vec![0x77; 32],
                        type_hash_type: 1,
                        type_args: vec![],
                    }]
                } else {
                    vec![]
                },
                lock_calls: if lock_call {
                    vec![LockCallEntry {
                        lock_code_hash: vec![0x78; 32],
                        lock_hash_type: 1,
                        lock_args: vec![],
                    }]
                } else {
                    vec![]
                },
                participants: vec![ParticipantDelta {
                    id: ParticipantId::Lock([0x10 + index as u8; 32]),
                    ckb_delta: 100,
                    used_delta: 0,
                    item_deltas: vec![],
                    tags,
                    roles: 0,
                }],
            }
        };
    let txs = [
        // Block 1's cellbase: no activities row, counted as a cellbase only.
        tx(0, 0, &[], false, false),
        // Two deposits beside a token delta: one DAO transaction.
        tx(
            1,
            TAG_DAO | TAG_TOKEN | TAG_PROTOCOL,
            &[("dao", "deposit"), ("dao", "deposit")],
            false,
            false,
        ),
        // F-6: a CKB-only Fiber channel open.
        tx(2, TAG_PROTOCOL, &[("fiber", "channel_open")], false, false),
        // An RGB++ leap moving a token: Protocol before Token.
        tx(
            3,
            TAG_TOKEN | TAG_PROTOCOL,
            &[("rgbpp", "leap_to_ckb")],
            false,
            false,
        ),
        // A token transfer that also calls an unrecognized type script.
        tx(4, TAG_TOKEN | TAG_TYPE_CALL, &[], true, false),
        tx(5, TAG_OBJECT | TAG_IDENTITY, &[], false, false),
        // A `.bit` renewal: no item moves; the action decides.
        tx(
            6,
            TAG_PROTOCOL,
            &[("dotbit", "renew_account")],
            false,
            false,
        ),
        // A non-standard lock alone.
        tx(7, TAG_LOCK_CALL, &[], false, true),
        tx(8, 0, &[], false, false),
        tx(9, 0, &[], false, false),
    ];
    let mut batch = StoreBatch::new(store.as_ref());
    let mut day = DailyActivityStats::default();
    for actions in &txs {
        // The live writer's order: classify once, then the bucket row and the
        // day's counts from that one classification.
        let classified = ClassifiedTxActions::classify(actions);
        BatchWriter::accumulate_tx_activity_stats(classified, &mut day).unwrap();
        // A cellbase has its `tx_index` row and no `activities` row.
        index_tx_of_actions(&mut batch, actions);
        put_fiber_channels_of_actions(&mut batch, actions);
        if !actions.is_cellbase {
            batch.put_tx_actions(classified);
        }
    }
    // The cellbases of blocks 0 and 2, at their positions 0.
    for (block, time) in [(0, times[0]), (2, times[2])] {
        index_tx_of_actions(
            &mut batch,
            &TxActions {
                tx_hash: vec![0x30 + block as u8; 32],
                block_number: block,
                timestamp: time,
                ..tx(0, 0, &[], false, false)
            },
        );
    }
    // Block 0's cellbase, on the same day.
    BatchWriter::accumulate_tx_activity_stats(
        ClassifiedTxActions::classify(&TxActions {
            block_number: 0,
            block_hash: vec![0; 32],
            timestamp: times[0],
            ..tx(0, 0, &[], false, false)
        }),
        &mut day,
    )
    .unwrap();
    let writer = BatchWriter::new(store.clone(), store.clone());
    writer
        .update_activity_bucket_stats(
            ckbadger_store::keys::ActivityBucketKind::Daily,
            "20261117",
            &day,
            &std::collections::BTreeSet::new(),
            None,
            &mut batch,
        )
        .unwrap();
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;

    let (status, days) = get_json(&app, "/stats/daily-activities?days=0").await;
    assert_eq!(status, StatusCode::OK, "{days}");
    let row = days
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["date"] == "20261117")
        .unwrap_or_else(|| panic!("the complete day: {days}"));
    let expected = serde_json::json!({
        "dao": 1, "token": 1, "object": 1, "identity": 1, "protocol": 2, "script": 1, "ckb": 2
    });
    assert_eq!(row["kindCounts"], expected, "{row}");
    assert_eq!(row["activityCount"], 9);
    assert_eq!(row["coinbaseCount"], 2);
    assert_eq!(
        row["protocolActionCounts"]["dao:deposit"], 2,
        "actions, not transactions"
    );
    assert_eq!(row["protocolActionCounts"]["fiber:channel_open"], 1);

    let mut kinds_sum = 0;
    for kind in ckbadger_store::GlobalBucket::ALL {
        let filter = kind.as_filter();
        let (status, page) =
            get_json(&app, &format!("/activities?filter={filter}&limit=100")).await;
        assert_eq!(status, StatusCode::OK, "{filter}: {page}");
        let listed = page["data"].as_array().unwrap().len() as u64;
        assert_eq!(page["hasMore"], false, "{filter}");
        assert_eq!(
            row["kindCounts"][filter].as_u64().unwrap(),
            listed,
            "the {filter} count is what the {filter} filter lists"
        );
        kinds_sum += listed;
    }
    let (status, all) = get_json(&app, "/activities?limit=100").await;
    assert_eq!(status, StatusCode::OK, "{all}");
    assert_eq!(all["data"].as_array().unwrap().len() as u64, kinds_sum);
    assert_eq!(kinds_sum, 9, "All is the sum of the kinds");

    let (status, window) = get_json(&app, "/stats/activity-summary-24h").await;
    assert_eq!(status, StatusCode::OK, "{window}");
    assert_eq!(window["kindCounts"], expected, "{window}");
    assert_eq!(window["activityCount"], 9);
    assert_eq!(window["protocolActionCounts"]["dao:deposit"], 2);
    // The window holds blocks 0, 1 and 2: one cellbase each, from their
    // `tx_index` rows, though no cellbase has an `activities` row.
    assert_eq!(window["coinbaseCount"], 3, "{window}");
}

// ============================================================
// B3 regression: transactionsPerDay window normalization and
// tx-stats currentDay natural-day semantics
// ============================================================

#[tokio::test]
async fn test_network_stats_transactions_per_day_matches_window_rate() {
    // transactionsPerDay must be normalized over the same rolling window that
    // tps/transactionsPerMinute use (count / window_secs * 86400), not the raw
    // bucket sum: the window spans 23h between bucket-start quantization
    // edges, so the raw sum self-contradicts perMinute by ~4% (and far more
    // while the window is still filling after a rebuild).
    let core_store = test_store();
    let append_only_store = test_append_only_store();

    // Fixed reference: tip block exactly at a UTC hour boundary.
    let tip_secs: i64 = 1_700_337_600; // 2023-11-18T20:00:00Z
    let tip_ms = tip_secs * 1000;

    let mut core_batch = StoreBatch::new(core_store.as_ref());
    core_batch.put_block_header(
        200,
        &CachedBlockHeader {
            hash: vec![0x42; 32],
            timestamp: tip_ms,
            epoch_number: 42,
            epoch_index: 10,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0x190d_f964,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: tip_ms,
        },
    );
    core_batch.commit().unwrap();

    // 24 hourly buckets: the tip hour plus the 23 before it. The rolling
    // window spans from the oldest bucket start to the reference timestamp:
    // 23h = 82,800s. Total count = 24 * 60 = 1440.
    for i in 0..24i64 {
        let bucket_start = tip_secs - i * 3600;
        core_store
            .put_hourly_stats(
                &chrono::DateTime::from_timestamp(bucket_start, 0)
                    .unwrap()
                    .format("%Y%m%d%H")
                    .to_string(),
                &HourlyStats {
                    hour: bucket_start,
                    blocks_count: 1,
                    transactions_count: 60,
                    cells_created: 0,
                    cells_consumed: 0,
                    capacity_transferred: 0,
                },
            )
            .unwrap();
    }

    let mut config = test_config_with_append_only(core_store, append_only_store);
    let _rpc = mock_indexed_node_tip(&mut config).await;
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/statistics/network")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    // 1440 / 82800 * 86400 = 1502.6…, cut: 1502 — NOT the raw 1440 (re-pinned for lane exactness,
    // part A2, S5: it was rounded, 1503).
    assert_eq!(json["transactionsPerDay"], "1502");

    // Internal consistency: perDay ≈ perMinute × 1440 within perMinute's
    // one-decimal formatting granularity (0.05 × 1440 = 72) plus rounding.
    let per_minute: f64 = json["transactionsPerMinute"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let per_day: f64 = json["transactionsPerDay"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        // cut, perMinute may be up to 0.1 under its value, perDay up to 1 (lane exactness, A2)
        (per_day - per_minute * 1440.0).abs() <= 0.1 * 1440.0 + 1.0,
        "perDay ({}) must be consistent with perMinute ({}) × 1440",
        per_day,
        per_minute
    );
}

#[tokio::test]
async fn test_tx_stats_current_day_reports_natural_day_so_far() {
    // currentDay reports the natural (UTC+8) day so far — the same daily
    // bucket series that dailyData charts — while the rolling normalized
    // per-day rate lives in /statistics/network transactionsPerDay. It must
    // NOT be a third semantic (raw rolling 24h hourly sum).
    let core_store = test_store();
    let append_only_store = test_append_only_store();

    let now = chrono::Utc::now();
    let now_ms = now.timestamp_millis();
    let this_hour = now.timestamp() / 3600 * 3600;
    let date_str = ckbadger_common::block_date(now)
        .format("%Y%m%d")
        .to_string();

    let mut core_batch = StoreBatch::new(core_store.as_ref());
    core_batch.put_block_header(
        // The only block: the whole median-time window.
        0,
        &CachedBlockHeader {
            hash: vec![0x10; 32],
            timestamp: now_ms,
            epoch_number: 1,
            epoch_index: 10,
            epoch_length: 1800,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: now_ms,
        },
    );
    core_batch.commit().unwrap();

    // An hourly bucket inside the trailing 24h whose sum (77) differs from
    // today's daily bucket (456): currentDay must report the daily bucket.
    core_store
        .put_hourly_stats(
            &chrono::DateTime::from_timestamp(this_hour, 0)
                .unwrap()
                .format("%Y%m%d%H")
                .to_string(),
            &HourlyStats {
                hour: this_hour,
                blocks_count: 1,
                transactions_count: 77,
                cells_created: 0,
                cells_consumed: 0,
                capacity_transferred: 0,
            },
        )
        .unwrap();
    core_store
        .put_daily_stats(
            &date_str,
            &DailyStats {
                blocks_count: 10,
                transactions_count: 456,
                cells_created: 0,
                cells_consumed: 0,
                capacity_transferred: 0,
                used_capacity_created: 0,
                used_capacity_consumed: 0,
                total_live_cells: 0,
                total_dead_cells: 0,
                total_all_cells: 0,
                total_data_size: 0,
                knowledge_size: None,
                block_time_sum_ms: 0,
                block_time_count: 0,
            },
        )
        .unwrap();

    let config = test_config_with_append_only(core_store, append_only_store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/statistics/tx-stats")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["currentHour"], 77);
    assert_eq!(
        json["currentDay"], 456,
        "currentDay must be today's natural-day bucket, not a rolling hourly sum"
    );
}

fn seed_tx_stats_buckets(store: &CkbadgerStore, hours: &[(&str, i32)], days: &[(&str, i32)]) {
    for &(start, txs) in hours {
        let hour = utc_ms(start) / 1000;
        store
            .put_hourly_stats(
                &chrono::DateTime::from_timestamp(hour, 0)
                    .unwrap()
                    .format("%Y%m%d%H")
                    .to_string(),
                &HourlyStats {
                    hour,
                    blocks_count: 1,
                    transactions_count: txs,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    for &(date, txs) in days {
        store
            .put_daily_stats(
                date,
                &DailyStats {
                    blocks_count: 1,
                    transactions_count: txs,
                    ..Default::default()
                },
            )
            .unwrap();
    }
}

/// The `/statistics/tx-stats` contract (see `TxStatsResponse`): every bucket
/// says whether it is `complete`, by canonical monotone chain time. A tip
/// dated 14:59:58Z after a parent at 15:00:02Z cannot reopen the 14:00 hour.
#[tokio::test]
async fn test_tx_stats_marks_buckets_complete_by_chain_time_across_an_hour() {
    let store = test_store();
    seed_block_headers_at(
        &store,
        &[
            (0, utc_ms("2026-10-23T14:59:50Z")),
            (1, utc_ms("2026-10-23T15:00:02Z")),
            (2, utc_ms("2026-10-23T14:59:58Z")),
        ],
    );
    seed_tx_stats_buckets(
        &store,
        &[
            ("2026-10-23T13:00:00Z", 710),
            ("2026-10-23T14:00:00Z", 720),
            ("2026-10-23T15:00:00Z", 2),
        ],
        &[("20261022", 16_000), ("20261023", 17_000)],
    );
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, "/statistics/tx-stats").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json,
        serde_json::json!({
            "currentHour": 2,
            "currentDay": 17000,
            "hourlyData": [
                { "label": "13:00", "value": 710, "complete": true },
                { "label": "14:00", "value": 720, "complete": true },
                { "label": "15:00", "value": 2, "complete": false }
            ],
            "dailyData": [
                { "label": "10-22", "value": 16000, "complete": true },
                { "label": "10-23", "value": 17000, "complete": false }
            ]
        })
    );
}

/// Across midnight UTC+8, the parent's later clock closes 10-23 even when the
/// tip's raw timestamp goes backward.
#[tokio::test]
async fn test_tx_stats_marks_buckets_complete_by_chain_time_across_midnight() {
    let store = test_store();
    seed_block_headers_at(
        &store,
        &[
            (0, utc_ms("2026-10-23T15:59:50Z")),
            (1, utc_ms("2026-10-23T16:00:02Z")),
            (2, utc_ms("2026-10-23T15:59:58Z")),
        ],
    );
    seed_tx_stats_buckets(
        &store,
        &[
            ("2026-10-23T14:00:00Z", 720),
            ("2026-10-23T15:00:00Z", 700),
            ("2026-10-23T16:00:00Z", 3),
        ],
        &[("20261022", 16_000), ("20261023", 17_000), ("20261024", 3)],
    );
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, "/statistics/tx-stats").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json,
        serde_json::json!({
            "currentHour": 3,
            "currentDay": 3,
            "hourlyData": [
                { "label": "14:00", "value": 720, "complete": true },
                { "label": "15:00", "value": 700, "complete": true },
                { "label": "16:00", "value": 3, "complete": false }
            ],
            "dailyData": [
                { "label": "10-22", "value": 16000, "complete": true },
                { "label": "10-23", "value": 17000, "complete": true },
                { "label": "10-24", "value": 3, "complete": false }
            ]
        })
    );
}

// ---------------------------------------------------------------------------
// Daily charts stop at the day before the indexed tip block's day (STATS-013)
// ---------------------------------------------------------------------------

/// Regression: `/stats/daily-activities` served the tip block's partial day
/// as its last point (20261024 on the live stack), so the homepage's daily
/// activity bars ended on a drop. `days=N` is the last N complete days.
#[tokio::test]
async fn test_daily_activities_exclude_the_in_progress_tip_day() {
    let store = test_store();
    for (date, transfers) in [("20240114", 30), ("20240115", 40), ("20240116", 5)] {
        store
            .put_daily_activity_stats(
                date,
                &ckbadger_store::types::DailyActivityStats {
                    kind_counts: ckbadger_store::ActivityKindCounts {
                        ckb: transfers,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            )
            .unwrap();
        // the route reads the day's activity row alone (F-6: the chain row the P3 follow-up's 2b
        // added here served its userTransactionCount, which is gone)
    }
    seed_tip_block_on_utc8_day(&store, 10, "2024-01-16");
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, "/stats/daily-activities?days=0").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let days: Vec<(&str, u64)> = json
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["date"].as_str().unwrap(),
                d["kindCounts"]["ckb"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(days, vec![("20240114", 30), ("20240115", 40)], "{json}");

    let (status, json) = get_json(&app, "/stats/daily-activities?days=1").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json.as_array().unwrap().len(), 1, "{json}");
    assert_eq!(json[0]["date"], "20240115", "the last complete day: {json}");
}

fn knowledge_size_day(knowledge_size: i128) -> DailyStats {
    DailyStats {
        blocks_count: 1,
        knowledge_size: Some(knowledge_size),
        ..Default::default()
    }
}

#[tokio::test]
async fn knowledge_chart_fills_only_verified_blockless_days() {
    let store = test_store();
    seed_sparse_daily_chart_history(&store);
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, "/charts/knowledge-size").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let expected: Vec<_> = (12..=24)
        .map(|day| {
            let (value, utilization) = if day < 22 {
                ("100.00000001", "11.4025")
            } else {
                ("110.00000002", "12.5000")
            };
            serde_json::json!({
                "date": format!("2020-05-{day:02}"),
                "value": value,
                "value2": utilization,
            })
        })
        .collect();
    assert_eq!(json["data"], serde_json::json!(expected));
}

#[tokio::test]
async fn knowledge_chart_rejects_block_bearing_gaps_including_trailing_days() {
    for (missing_day, blocks, first_block) in [
        (
            "2020-05-15",
            vec![
                (0, 1_589_276_230_000),
                (1, utc_ms("2020-05-15T04:00:00Z")),
                (2, 1_590_137_711_584),
                (3, utc_ms("2020-05-25T04:00:00Z")),
            ],
            1,
        ),
        (
            "2020-05-24",
            vec![
                (0, 1_589_276_230_000),
                (1, 1_590_137_711_584),
                (2, utc_ms("2020-05-24T04:00:00Z")),
                (3, utc_ms("2020-05-25T04:00:00Z")),
            ],
            2,
        ),
    ] {
        let store = test_store();
        seed_sparse_daily_chart_history(&store);
        seed_block_headers_at(&store, &blocks);
        let app = create_router(test_config(store)).await;
        let (status, json) = get_json(&app, "/charts/knowledge-size").await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
        let message = json["message"].as_str().unwrap();
        assert!(message.contains(missing_day), "{json}");
        assert!(
            message.contains(&format!("first_block={first_block}")),
            "{json}"
        );
    }
}

#[tokio::test]
async fn turnover_chart_rejects_complete_day_without_knowledge_size() {
    let store = test_store();
    store
        .put_daily_stats(
            "20240115",
            &DailyStats {
                blocks_count: 1,
                used_capacity_consumed: 5,
                knowledge_size: None,
                ..Default::default()
            },
        )
        .unwrap();
    seed_block_headers_at(&store, &[(0, 1_705_363_200_000), (1, 1_705_449_600_000)]);
    let app = create_router(test_config(store)).await;
    let (status, body) = get_json(&app, "/charts/capacity-turnover-ratio").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("missing knowledge_size in daily_stats for 20240115"),
        "{body}"
    );
}

/// Regression: the knowledge-size chart judged "today" by the wall clock. An
/// indexer that lags the chain — catching up after a restart — still has the
/// tip block's day only partly indexed after midnight has passed, and that day
/// was charted as complete. The reference is the indexed tip, not the clock.
#[tokio::test]
async fn test_knowledge_size_chart_excludes_a_lagging_tip_day() {
    let store = test_store();
    seed_genesis_baseline(&store);
    store
        .put_daily_stats("20240115", &knowledge_size_day(100_000_000_000))
        .unwrap();
    store
        .put_daily_stats("20240116", &knowledge_size_day(100_100_000_000))
        .unwrap();
    // A complete knowledge-size row must have the matching DAO supply row.
    // The incomplete tip day is deliberately left without one.
    let snapshot = DaoDailySnapshot {
        date: "2024-01-15".to_string(),
        total_deposited: 0,
        depositors_count: 0,
        new_deposits: 0,
        withdrawals: 0,
        compensation: 0,
        cumulative_deposit_amount: 0,
        total_issuance: 1_000_000_000_000_000_000,
        secondary_pool: 0,
        occupied_capacity: 0,
        cum_miner_secondary: 0,
        cum_dao_compensation: 0,
        cum_treasury: 0,
        unclaimed_compensation: 0,
        frozen_phase1_compensation: 0,
        cumulative_depositors: 0,
        daily_depositor_addresses: 0,
        protocol_deposited: None,
    };
    let snapshot_key = ckbadger_store::keys::encode_stats_key(
        ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
        b"20240115",
    );
    store
        .put_cf(
            store.cf_stats_dao(),
            &snapshot_key,
            &bincode::serialize(&snapshot).unwrap(),
        )
        .unwrap();
    // The tip block is years before the wall-clock day.
    seed_tip_block_on_utc8_day(&store, 10, "2024-01-16");
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, "/charts/knowledge-size").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let dates: Vec<&str> = json["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["date"].as_str().unwrap())
        .collect();
    assert_eq!(dates, vec!["2024-01-15"], "{json}");
}

/// The composition chart shares the knowledge-size chart's day rule (both used
/// the wall clock); a lagging tip day must be absent from both.
#[tokio::test]
async fn test_knowledge_composition_chart_excludes_a_lagging_tip_day() {
    let store = test_store();
    store
        .put_daily_stats("20240115", &knowledge_size_day(100_000_000_000))
        .unwrap();
    store
        .put_daily_stats("20240116", &knowledge_size_day(100_100_000_000))
        .unwrap();
    seed_tip_block_on_utc8_day(&store, 10, "2024-01-16");
    let state = test_app_state(test_config(store));
    // No typed scripts: the whole knowledge size is plain transfer cells.
    let app = router_from_state(state);

    let (status, json) = get_json(&app, "/charts/common-knowledge-composition").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let dates: Vec<&str> = json["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["date"].as_str().unwrap())
        .collect();
    assert_eq!(dates, vec!["2024-01-15"], "{json}");
}

// ---------------------------------------------------------------------------
// Common Knowledge Size: one definition on every surface
// ---------------------------------------------------------------------------

/// Build a DAO daily snapshot whose only interesting field is the DAO header
/// `U` (`occupied_capacity`), plus a tip header so the network/asset handlers
/// have a chain to read.
fn seed_knowledge_size_fixture(store: &Arc<CkbadgerStore>, occupied_capacity: i128) {
    let total_issuance_c: u64 = 4_790_000_000_000_000_000;
    let unissued_secondary_s: u64 = 30_000_000_000_000_000;
    let mut dao_field = vec![0u8; 32];
    dao_field[0..8].copy_from_slice(&total_issuance_c.to_le_bytes());
    dao_field[16..24].copy_from_slice(&unissued_secondary_s.to_le_bytes());

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        200,
        &CachedBlockHeader {
            hash: vec![0x77; 32],
            timestamp: chrono::Utc::now().timestamp_millis(),
            epoch_number: 42,
            epoch_index: 10,
            epoch_length: 1800,
            dao: dao_field,
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0x190df964,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: chrono::Utc::now().timestamp_millis(),
        },
    );
    batch.commit().unwrap();

    let snapshot = DaoDailySnapshot {
        date: "2026-07-30".to_string(),
        total_deposited: 837_000_000_000_000_000,
        depositors_count: 100,
        new_deposits: 5,
        withdrawals: 2,
        compensation: 0,
        cumulative_deposit_amount: 0,
        total_issuance: total_issuance_c as i128,
        secondary_pool: unissued_secondary_s as i128,
        occupied_capacity,
        cum_miner_secondary: 0,
        cum_dao_compensation: 0,
        cum_treasury: 0,
        unclaimed_compensation: 0,
        frozen_phase1_compensation: 0,
        cumulative_depositors: 0,
        daily_depositor_addresses: 0,
        protocol_deposited: None,
    };
    let snapshot_key = ckbadger_store::keys::encode_stats_key(
        ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
        b"20260730",
    );
    store
        .put_cf(
            store.cf_stats_dao(),
            &snapshot_key,
            &bincode::serialize(&snapshot).unwrap(),
        )
        .unwrap();
    seed_genesis_baseline(store);
}

/// Regression: `/statistics/network` must report Common Knowledge Size the way
/// CLAUDE.md and `docs/DAO_CALCULATIONS.md` §8 define it — DAO header `U` minus
/// the network's genesis-derived `virtual_occupied` — the same quantity
/// `/charts/knowledge-size` plots. Raw `U` was 32.6× larger on mainnet.
#[tokio::test]
async fn test_network_stats_knowledge_size_subtracts_genesis_virtual_occupied() {
    let store = test_store();
    // Real mainnet tip U at the time this bug was found.
    seed_knowledge_size_fixture(&store, 519_967_746_700_000_000);

    let mut config = test_config(store);
    let _rpc = mock_indexed_node_tip(&mut config).await;
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/statistics/network")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    // 519_967_746_700_000_000 (U) − 504_000_000_000_000_000 (virtual occupied)
    assert_eq!(
        json["knowledgeSize"], "15967746700000000",
        "hero Knowledge Size must equal the knowledge-size chart's definition"
    );
}

/// Regression: `/statistics/asset-ecosystem` shares the single Common Knowledge
/// Size path with `/statistics/network` and `/charts/knowledge-size`.
#[tokio::test]
async fn test_asset_ecosystem_knowledge_size_subtracts_genesis_virtual_occupied() {
    let store = test_store();
    seed_knowledge_size_fixture(&store, 519_967_746_700_000_000);

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/statistics/asset-ecosystem")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(
        json["totalKnowledgeSizeCkb"], "159677467",
        "asset-ecosystem knowledge size must be U − virtual_occupied, in CKB"
    );
}

/// Fail fast (never clamp) when `U` is below the network's virtual occupied
/// capacity: that is a broken snapshot or a wrong baseline, not a zero.
#[tokio::test]
async fn test_network_stats_fails_fast_when_knowledge_size_is_negative() {
    let store = test_store();
    // U below the seeded mainnet virtual_occupied (504e15) is impossible on a
    // synced mainnet store.
    seed_knowledge_size_fixture(&store, 1_000_000_000_000_000);

    let mut config = test_config(store);
    let _rpc = mock_indexed_node_tip(&mut config).await;
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/statistics/network")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let message = json["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("2026-07-30")
            && message.contains("1000000000000000")
            && message.contains("504000000000000000"),
        "error must name the date, U and virtual_occupied: {json}"
    );
}

// ---------------------------------------------------------------------------
// Daily hash rate: divide the day's work by the time actually spent mining it
// ---------------------------------------------------------------------------

/// Regression: mainnet's genesis day is partial — the chain started 05:09:50
/// UTC+8, so its 598 blocks were mined in 67_712_964 ms, not 86_400_000 ms.
/// The stored `DailyStats.block_time_sum_ms` is that exact span (it sums every
/// `ts(b) − ts(b−1)` gap for blocks on the day), so the hash rate is
/// `Σdifficulty / (block_time_sum_ms / 1000)` = 73_466_099_633_870 H/s — the
/// official explorer's 73_466_099_633.87, which it serves in H/ms. The
/// full-day divisor understated it by 21.6%, and the millisecond divisor
/// served H/ms under an H/s label (STATS-012).
///
/// `DailyStats` is the only place inter-block time is stored; `DailyBlockStats`
/// supplies the difficulty and block count that form the numerator.
#[tokio::test]
async fn test_hash_rate_chart_divides_by_the_day_s_actual_mined_span() {
    let store = test_store();

    store
        .put_daily_block_stats(
            "20191116",
            &DailyBlockStats {
                difficulty_sum: 4_974_607_359_728_662_734,
                block_count: 598,
                total_uncles: 0,
            },
        )
        .unwrap();
    store
        .put_daily_stats(
            "20191116",
            &DailyStats {
                blocks_count: 598,
                block_time_sum_ms: 67_712_964,
                block_time_count: 597,
                ..Default::default()
            },
        )
        .unwrap();
    // A later day so the genesis day is not the excluded incomplete max date.
    store
        .put_daily_block_stats(
            "20191117",
            &DailyBlockStats {
                difficulty_sum: 5_880_000_000_000_000_000,
                block_count: 700,
                total_uncles: 0,
            },
        )
        .unwrap();
    store
        .put_daily_stats(
            "20191117",
            &DailyStats {
                blocks_count: 700,
                block_time_sum_ms: 86_400_000,
                block_time_count: 700,
                ..Default::default()
            },
        )
        .unwrap();
    seed_tip_block_on_utc8_day(&store, 1_298, "2019-11-17");

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/charts/hash-rate")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();
    assert_eq!(
        data.len(),
        1,
        "the incomplete latest day is excluded: {json}"
    );
    assert_eq!(data[0]["value"], "73466099633870");
}

/// Regression: testnet's genesis day contains only block 0. Block 1 was mined
/// ten days later, and its gap is correctly attributed to block 1's UTC+8 day,
/// so the genesis day has no mined span and therefore no definable hash rate.
/// The chart must omit that one point without inventing a zero/full-day value,
/// while retaining later complete days that do have an exact span.
#[tokio::test]
async fn test_hash_rate_chart_omits_single_block_testnet_genesis_day() {
    let store = test_store();
    let genesis_timestamp_ms = chrono::DateTime::parse_from_rfc3339("2020-05-12T09:37:10Z")
        .unwrap()
        .timestamp_millis();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(0, &recent_block_header(0, genesis_timestamp_ms));
    batch.commit().unwrap();

    for (date, block_count, block_time_sum_ms, block_time_count) in [
        ("20200512", 1, 0, 0),
        ("20200522", 2, 20_000, 2),
        // The indexed tip block's (incomplete) day: present only so 20200522
        // is chart-eligible.
        ("20200523", 1, 10_000, 1),
    ] {
        store
            .put_daily_block_stats(
                date,
                &DailyBlockStats {
                    difficulty_sum: 1_000_000u128 * block_count as u128,
                    block_count,
                    total_uncles: 0,
                },
            )
            .unwrap();
        store
            .put_daily_stats(
                date,
                &DailyStats {
                    blocks_count: block_count,
                    block_time_sum_ms,
                    block_time_count,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    // Blocks 1..=4 on 2020-05-23; the window with genesis has its median there,
    // so 2020-05-22 is complete. (The tip helper would overwrite block 0.)
    let tip_ms = utc_ms("2020-05-23T04:00:00Z");
    seed_block_headers_at(
        &store,
        &(1..=4)
            .map(|n| (n, tip_ms - (4 - n) * 1_000))
            .collect::<Vec<_>>(),
    );

    let config = test_config(store);
    let app = create_router(config).await;
    let request = Request::builder()
        .uri("/api/v1/charts/hash-rate")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        json["data"],
        serde_json::json!([{
            "date": "2020-05-22",
            // 2 blocks of difficulty 1_000_000 over a 20 s span.
            "value": "100000",
            "value2": null
        }]),
        "the undefined genesis day must be absent without hiding later exact points: {json}"
    );
}

/// Fail fast when a day has blocks but no accumulated inter-block time: the
/// divisor is missing, and inventing 86_400_000 ms is exactly the bug above.
#[tokio::test]
async fn test_hash_rate_chart_fails_fast_without_block_time_sum() {
    let store = test_store();

    store
        .put_daily_block_stats(
            "20260101",
            &DailyBlockStats {
                difficulty_sum: 100_000_000,
                block_count: 100,
                total_uncles: 0,
            },
        )
        .unwrap();
    store
        .put_daily_stats(
            "20260101",
            &DailyStats {
                blocks_count: 100,
                block_time_sum_ms: 0,
                block_time_count: 0,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_daily_block_stats(
            "20260102",
            &DailyBlockStats {
                difficulty_sum: 100_000_000,
                block_count: 100,
                total_uncles: 0,
            },
        )
        .unwrap();
    seed_tip_block_on_utc8_day(&store, 200, "2026-01-02");

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/charts/hash-rate")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let message = json["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("20260101") && message.contains("block_time_sum_ms"),
        "error must name the date and the missing divisor: {json}"
    );
}

/// Fail fast when the day's `DailyStats` row is missing entirely: both rows are
/// written in the same batch, so a hole is upstream corruption.
#[tokio::test]
async fn test_hash_rate_chart_fails_fast_when_daily_stats_row_missing() {
    let store = test_store();

    store
        .put_daily_block_stats(
            "20260101",
            &DailyBlockStats {
                difficulty_sum: 100_000_000,
                block_count: 100,
                total_uncles: 0,
            },
        )
        .unwrap();
    store
        .put_daily_block_stats(
            "20260102",
            &DailyBlockStats {
                difficulty_sum: 100_000_000,
                block_count: 100,
                total_uncles: 0,
            },
        )
        .unwrap();
    seed_tip_block_on_utc8_day(&store, 200, "2026-01-02");

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/charts/hash-rate")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let message = json["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("20260101"),
        "error must name the date whose daily stats row is missing: {json}"
    );
}

/// Persist one reorg-event history record exactly as the indexer writer does.
fn seed_reorg_event(
    store: &Arc<CkbadgerStore>,
    detected_at_ms: i64,
    fork_point: i64,
    depth: i32,
    seq: u8,
) {
    seed_reorg_event_of_kind(
        store,
        detected_at_ms,
        fork_point,
        depth,
        seq,
        ckbadger_store::types::ReorgEventKind::Automatic,
    );
}

fn seed_reorg_event_of_kind(
    store: &Arc<CkbadgerStore>,
    detected_at_ms: i64,
    fork_point: i64,
    depth: i32,
    seq: u8,
    kind: ckbadger_store::types::ReorgEventKind,
) {
    let deep = kind == ckbadger_store::types::ReorgEventKind::Deep;
    let event = ReorgEvent {
        detected_at: detected_at_ms / 1000,
        kind,
        fork_point,
        fork_point_hash: vec![seq; 32],
        old_tip: fork_point + if deep { 0 } else { i64::from(depth) },
        old_tip_hash: vec![0x11; 32],
        // A one-block switch's first orphan is its old tip.
        first_orphan_hash: (!deep).then_some(if depth == 1 {
            [0x11; 32]
        } else {
            [seq ^ 0xf0; 32]
        }),
        new_tip: fork_point + i64::from(depth) + if deep { 0 } else { 1 },
        new_tip_hash: vec![0x22; 32],
        depth,
        orphaned_blocks: if deep { 0 } else { i64::from(depth) },
        orphaned_txs: if deep { 0 } else { i64::from(depth) * 2 },
        reverted_by_event: None,
        superseded_by_tip_hash: None,
        reconcile_interrupted: false,
        reverses_events: Vec::new(),
    };
    let key = ckbadger_store::keys::encode_reorg_event_key(detected_at_ms, &[seq; 16]).unwrap();
    store
        .put_cf(
            store.cf_reorg_events(),
            key.as_bytes(),
            &bincode::serialize(&event).unwrap(),
        )
        .unwrap();
}

/// The list now reads the retained old branch for its fate preview. Seed the
/// historical blocks, their adopted competitors, and the exact current header
/// hashes together so the persisted events describe a possible chain state.
fn seed_retained_reorg_list_history(store: &Arc<CkbadgerStore>) -> TestCkbChain {
    use ckb_types::{
        core::{BlockBuilder, EpochNumberWithFraction},
        packed,
        prelude::*,
    };

    let epoch = EpochNumberWithFraction::new(1, 0, 1800);
    let timestamp = 1_700_000_000_000u64;
    let initial_fork_hash = [0xA1; 32];
    let mut canonical = Vec::new();
    let mut parent = packed::Byte32::new(initial_fork_hash);
    for number in 17_101u64..=17_146 {
        let block = BlockBuilder::default()
            .number(number.pack())
            .epoch(epoch.pack())
            .parent_hash(parent)
            .timestamp((timestamp + (number - 17_100) * 1_000).pack())
            .build();
        parent = block.hash();
        canonical.push(block);
    }

    let mut old_blocks = Vec::new();
    for (detected_at_ms, fork_point, depth, seq) in [
        (1_754_000_000_000i64, 17_100i64, 3i32, 0xA1u8),
        (1_754_000_600_000i64, 17_140i64, 5i32, 0xB2u8),
    ] {
        let fork_hash = if fork_point == 17_100 {
            packed::Byte32::new(initial_fork_hash)
        } else {
            canonical[usize::try_from(fork_point - 17_101).unwrap()].hash()
        };
        let mut old_parent = fork_hash.clone();
        let mut first_orphan = None;
        for number in (fork_point + 1)..=(fork_point + i64::from(depth)) {
            let block = BlockBuilder::default()
                .number(u64::try_from(number).unwrap().pack())
                .epoch(epoch.pack())
                .parent_hash(old_parent)
                .timestamp(
                    (timestamp + u64::try_from(number - 17_100).unwrap() * 1_000 + 50).pack(),
                )
                .build();
            old_parent = block.hash();
            first_orphan.get_or_insert_with(|| block.hash());
            old_blocks.push(block);
        }
        let new_tip = fork_point + i64::from(depth) + 1;
        let event = ReorgEvent {
            detected_at: detected_at_ms / 1000,
            kind: ckbadger_store::types::ReorgEventKind::Automatic,
            fork_point,
            fork_point_hash: fork_hash.as_slice().to_vec(),
            old_tip: fork_point + i64::from(depth),
            old_tip_hash: old_parent.as_slice().to_vec(),
            first_orphan_hash: Some(first_orphan.expect("old branch block").unpack()),
            new_tip,
            new_tip_hash: canonical[usize::try_from(new_tip - 17_101).unwrap()]
                .hash()
                .as_slice()
                .to_vec(),
            depth,
            orphaned_blocks: i64::from(depth),
            orphaned_txs: 0,
            reverted_by_event: None,
            superseded_by_tip_hash: None,
            reconcile_interrupted: false,
            reverses_events: Vec::new(),
        };
        let key = ckbadger_store::keys::encode_reorg_event_key(detected_at_ms, &[seq; 16]).unwrap();
        store
            .put_cf(
                store.cf_reorg_events(),
                key.as_bytes(),
                &bincode::serialize(&event).unwrap(),
            )
            .unwrap();
    }

    let mut headers = vec![(0, i64::try_from(timestamp).unwrap())];
    headers.extend((17_100i64..=17_146).map(|number| {
        (
            number,
            i64::try_from(timestamp).unwrap() + (number - 17_100) * 1_000,
        )
    }));
    seed_block_headers_at(store, &headers);
    let mut batch = StoreBatch::new(store.as_ref());
    let mut fork_header = store.get_block_header(17_100).unwrap().unwrap();
    fork_header.hash = initial_fork_hash.to_vec();
    batch.put_block_header(17_100, &fork_header);
    for block in &canonical {
        let number = i64::try_from(block.number()).unwrap();
        let mut header = store.get_block_header(number).unwrap().unwrap();
        header.hash = block.hash().as_slice().to_vec();
        header.transactions_count = 0;
        batch.put_block_header(number, &header);
    }
    batch.commit().unwrap();

    old_blocks.extend(canonical);
    seed_ckb_chain(&old_blocks)
}

/// Every automatic reorg is persisted under a `reorg:<ts_ms>:<uuid>` history
/// key. `/forks` reporting `total: 0` minutes after "Reorg completed" is the
/// endpoint lying about what the store holds.
#[tokio::test]
async fn test_forks_lists_persisted_reorg_events() {
    let store = test_store();
    let chain = seed_retained_reorg_list_history(&store);

    let config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    let app = create_router(config).await;

    let (status, json) = get_json(&app, "/forks").await;
    assert_eq!(status, StatusCode::OK, "{json}");

    assert_eq!(json["total"], 2, "persisted reorg history must be listed");
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 2);
    // Newest first.
    assert_eq!(data[0]["forkPointNumber"], 17_140);
    assert_eq!(data[0]["depth"], 5);
    assert_eq!(data[1]["forkPointNumber"], 17_100);
    assert_eq!(data[0]["previewStatus"], "available");
    assert_eq!(data[0]["preview"]["fate"], "uncle_fate_pending");
    assert_eq!(data[1]["previewStatus"], "available");
    assert_eq!(data[1]["preview"]["fate"], "uncle_fate_pending");
}

/// A shallow reorg is resolved automatically, so `deepFork.detected` stays
/// false — but it did happen and `/forks/recent` must say so.
#[tokio::test]
async fn test_forks_recent_surfaces_persisted_shallow_reorg() {
    let store = test_store();
    let detected_at_ms = chrono::Utc::now().timestamp_millis() - 60_000;
    seed_reorg_event(&store, detected_at_ms, 17_200, 4, 0xC3);

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/forks/recent")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(json["hasRecentReorg"], true);
    assert_eq!(json["reorg"]["forkPointNumber"], 17_200);
    assert_eq!(json["reorg"]["depth"], 4);
    assert_eq!(
        json["deepFork"]["detected"], false,
        "a shallow reorg must not be reported as a deep fork"
    );
}

// ---------------------------------------------------------------------------
// CKBytes allocation: circulation split into exact, non-overlapping parts
// ---------------------------------------------------------------------------

fn dao_field(c: u64, s: u64, u: u64) -> Vec<u8> {
    let mut dao = vec![0u8; 32];
    dao[0..8].copy_from_slice(&c.to_le_bytes());
    dao[16..24].copy_from_slice(&s.to_le_bytes());
    dao[24..32].copy_from_slice(&u.to_le_bytes());
    dao
}

/// DAO header C, S and U of the allocation fixture's blocks 10 and 11.
const BLOCK_10_CSU: (i128, i128, i128) = (
    4_790_000_000_000_000_000,
    30_000_000_000_000_000,
    519_967_746_700_000_000,
);
const BLOCK_11_CSU: (i128, i128, i128) = (
    4_790_000_001_000_000_000,
    30_000_000_100_000_000,
    519_967_746_800_000_000,
);

/// The DAO aggregate as the indexer writes it at `tip_block_number` (10 or
/// 11), carrying that block's C, S and U: every DAO cell a deposit.
fn seed_dao_latest(
    store: &CkbadgerStore,
    tip_block_number: i64,
    dao_capacity: i128,
    dao_free: i128,
) {
    seed_dao_latest_parts(
        store,
        tip_block_number,
        dao_capacity,
        0,
        dao_capacity,
        dao_free,
    );
}

/// [`seed_dao_latest`] with the DAO cells' capacity in its two parts: the
/// deposit cells' and the withdrawal-request cells'.
fn seed_dao_latest_parts(
    store: &CkbadgerStore,
    tip_block_number: i64,
    total_deposited: i128,
    pending_withdrawal_capacity: i128,
    dao_capacity: i128,
    dao_free: i128,
) {
    let (tip_total_issuance, tip_secondary_pool, tip_occupied_capacity) = match tip_block_number {
        10 => BLOCK_10_CSU,
        11 => BLOCK_11_CSU,
        other => panic!("no C/S/U fixture for block {other}"),
    };
    // The indexer computes the row at its sync-tip header: the caller seeds it.
    let tip_block_hash: [u8; 32] = store
        .get_block_header(tip_block_number)
        .unwrap()
        .expect("seed the tip header before the DAO singleton")
        .hash
        .try_into()
        .unwrap();
    let latest = ckbadger_store::DaoLatestStatistics {
        tip_block_number,
        tip_block_hash,
        total_deposited,
        total_depositors: 1,
        active_deposits: 1,
        deposit_cells_count: 1,
        withdrawal_request_cells_count: 0,
        total_compensation_paid: 0,
        unclaimed_compensation: 0,
        average_deposit_days: Some("1 days".to_string()),
        estimated_apc: "2.00".to_string(),
        mining_reward: 0,
        deposit_compensation: 0,
        burnt: 0,
        pending_withdrawal_capacity,
        dao_capacity,
        dao_free_capacity: dao_free,
        depositor_allocation_weight: 0,
        tip_total_issuance,
        tip_secondary_pool,
        tip_occupied_capacity,
        rolling_24h: None,
    };
    store
        .put_stats_key(
            &ckbadger_store::keys::encode_stats_key(
                ckbadger_store::keys::STATS_PREFIX_DAO_LATEST_STATS,
                b"latest",
            ),
            &bincode::serialize(&latest).unwrap(),
        )
        .unwrap();
}

/// Seed blocks 10 and 11 (the sync tip) with different DAO fields; block 10
/// carries mainnet-shaped C, S and U.
fn seed_allocation_headers(store: &Arc<CkbadgerStore>) {
    let mut header = recent_block_header(10, 1_700_000_000_000);
    header.dao = dao_field(
        4_790_000_000_000_000_000,
        30_000_000_000_000_000,
        519_967_746_700_000_000,
    );
    let mut later = recent_block_header(11, 1_700_000_010_000);
    later.dao = dao_field(
        4_790_000_001_000_000_000,
        30_000_000_100_000_000,
        519_967_746_800_000_000,
    );
    // Each block's rows in its journaled scope, as the live writer commits
    // them, so the test can roll block 11 back.
    ckbadger_store::commit_journaled(store.as_ref(), |batch| {
        batch.at(10).put_block_header(10, &header);
        let mut block_11 = batch.at(11);
        block_11.put_block_header(11, &later);
        // Block 11's 10-second gap was persisted by the indexer. Rollback must
        // subtract the actual histogram row instead of inventing missing state.
        block_11.put_stats(
            &ckbadger_store::keys::encode_stats_key(
                ckbadger_store::keys::STATS_PREFIX_BLOCK_TIME_DIST,
                &10i32.to_be_bytes(),
            ),
            &1i32.to_le_bytes(),
        );
    })
    .unwrap();
}

/// BE-4: the homepage CKBytes bar must partition circulation exactly.
/// Knowledge (`U − virtual_occupied`) already holds every live cell's occupied
/// capacity — the DAO cells' included — so the DAO part is the DAO cells'
/// FREE capacity, and Free is the rest. Every term is read at ONE block: the
/// block the indexer computed the DAO aggregate at (10 here, while the tip is
/// already 11), so the three parts always sum to the circulation they split.
#[tokio::test]
async fn test_ckbytes_allocation_partitions_circulation_at_one_block() {
    let store = test_store();
    seed_genesis_baseline(&store);
    seed_allocation_headers(&store);
    // 22,378 live DAO cells of 102 CKB occupied each.
    seed_dao_latest(
        &store,
        10,
        812_889_561_643_799_700,
        812_889_561_643_799_700 - 22_378 * 102_00000000,
    );
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, "/statistics/ckbytes-allocation").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json,
        serde_json::json!({
            "blockNumber": 10,
            // C − genesis burnt − S
            "circulating": "3920000000000000000",
            // U − genesis virtual_occupied
            "knowledge": "15967746700000000",
            "daoFree": "812661306043799700",
            // circulating − knowledge − daoFree
            "free": "3091370947256200300",
            "daoCapacity": "812889561643799700",
            // every DAO cell of this fixture is a deposit
            "daoWithdrawing": "0"
        })
    );
}

/// Polish lane V (V2): the home page's supply legend says how much of the
/// DAO cells is withdrawing ("9.12B in DAO cells, 0.86B of it withdrawing"),
/// beside the DAO cells' free part and their whole capacity. All three come
/// from the one aggregate row the allocation is read from, at its one block:
/// the withdrawing part is the withdrawal-request cells' capacity, and the
/// deposit cells' and the request cells' capacity make the DAO cells'.
#[tokio::test]
async fn test_ckbytes_allocation_says_how_much_of_the_dao_cells_is_withdrawing() {
    let store = test_store();
    seed_genesis_baseline(&store);
    seed_allocation_headers(&store);
    // 8,257,495,111.12 CKB in deposit cells and 863,282,157.20 in
    // withdrawal requests (the shape of mainnet's on 2026-11-28), 22,309 cells
    // of 102 CKB occupied each
    let deposited = 825_749_511_112_258_109;
    let withdrawing = 86_328_215_720_000_000;
    let dao_capacity = deposited + withdrawing;
    seed_dao_latest_parts(
        &store,
        10,
        deposited,
        withdrawing,
        dao_capacity,
        dao_capacity - 22_309 * 102_00000000,
    );
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, "/statistics/ckbytes-allocation").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["blockNumber"], 10, "{json}");
    assert_eq!(json["daoCapacity"], dao_capacity.to_string(), "{json}");
    assert_eq!(json["daoWithdrawing"], withdrawing.to_string(), "{json}");
    assert_eq!(
        json["daoFree"],
        (dao_capacity - 22_309 * 102_00000000).to_string(),
        "{json}"
    );
}

/// The withdrawing part is a part of the DAO cells: a row whose deposit cells
/// and request cells do not make its DAO cells is corruption, and the route
/// says so with the block and every term rather than print "of it".
#[tokio::test]
async fn test_ckbytes_allocation_fails_fast_when_deposits_and_withdrawals_do_not_make_the_dao_cells(
) {
    let store = test_store();
    seed_genesis_baseline(&store);
    seed_allocation_headers(&store);
    seed_dao_latest_parts(
        &store,
        10,
        800_000_000_000_000_000,
        20_000_000_000_000_000,
        812_889_561_643_799_700,
        812_661_306_043_799_700,
    );
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, "/statistics/ckbytes-allocation").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("block 10")
            && message.contains("800000000000000000")
            && message.contains("20000000000000000")
            && message.contains("812889561643799700"),
        "error must name the block and the terms: {json}"
    );
}

/// The parts can never exceed the whole: a DAO free capacity larger than
/// what circulation leaves after Knowledge is corruption, not a zero Free.
#[tokio::test]
async fn test_ckbytes_allocation_fails_fast_when_the_parts_exceed_circulation() {
    let store = test_store();
    seed_genesis_baseline(&store);
    seed_allocation_headers(&store);
    seed_dao_latest(
        &store,
        10,
        4_000_000_000_000_000_000,
        3_910_000_000_000_000_000,
    );
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, "/statistics/ckbytes-allocation").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("block 10")
            && message.contains("3920000000000000000")
            && message.contains("3910000000000000000"),
        "error must name the block and the terms: {json}"
    );
}

/// The DAO aggregate is indexer-written: absent before the first block it is
/// `initializing`; absent at a synced tip it is a 500 (API-006 semantics).
#[tokio::test]
async fn test_ckbytes_allocation_needs_the_dao_aggregate() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let app = create_router(test_config(store.clone())).await;
    let (status, json) = get_json(&app, "/statistics/ckbytes-allocation").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{json}");

    seed_allocation_headers(&store);
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, "/statistics/ckbytes-allocation").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap_or_default()
            .contains("dao_latest_stats"),
        "{json}"
    );
}

/// Regression (STATS-015, review A): rollback deletes the headers above the
/// fork point but deliberately keeps the DAO aggregate row until the indexer
/// refreshes it (API-006). The allocation read C, S and U from the header of
/// the aggregate's block, so after every reorg it answered 500 ("no stored
/// header") until the refresh landed. It must answer from the aggregate alone:
/// the pre-rollback split, labelled with the block it describes.
#[tokio::test]
async fn test_ckbytes_allocation_answers_right_after_a_rollback() {
    let store = test_store();
    seed_genesis_baseline(&store);
    seed_allocation_headers(&store);
    // The aggregate was computed at block 11, the tip before the reorg.
    seed_dao_latest(&store, 11, 812_889_561_643_799_700, 812_661_306_043_799_700);
    store.rollback_to_block(10).unwrap();
    assert!(store.get_block_header(11).unwrap().is_none());
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, "/statistics/ckbytes-allocation").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["blockNumber"], 11, "{json}");
    // Block 11's C − burnt − S and U − virtual_occupied.
    assert_eq!(json["circulating"], "3920000000900000000", "{json}");
    assert_eq!(json["knowledge"], "15967746800000000", "{json}");
}

#[tokio::test]
async fn redesign_fork_detail_fails_when_node_evidence_is_unavailable() {
    let store = test_store();
    let id = 1_754_000_000_000;
    // A one-block switch: its D7 address is recorded (the old tip 0x11…), but
    // the node no longer has the block, so the detail fails naming the store.
    seed_reorg_event(&store, id, 17_100, 1, 0xA1);
    let app = create_router(test_config(store)).await;
    let (status, body) = get_json(&app, "/forks/17100/11111111").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(body["message"].as_str().unwrap().contains("CKB RocksDB"));
}

#[tokio::test]
async fn redesign_fork_detail_reads_retained_orphan_blocks_and_transactions() {
    use ckb_types::{
        core::{BlockBuilder, TransactionBuilder},
        packed,
        prelude::*,
    };
    let store = test_store();
    let parent = [0x33; 32];
    // The block's first transaction stands in for its cellbase, so it carries
    // the CellbaseWitness every node-stored cellbase has (RFC-0022); a witness
    // does not change the transaction hash.
    let miner_witness = packed::CellbaseWitness::new_builder()
        .lock(
            packed::Script::new_builder()
                .code_hash(packed::Byte32::new(
                    hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8")
                        .unwrap()
                        .try_into()
                        .unwrap(),
                ))
                .hash_type(ckb_types::core::ScriptHashType::Type.into())
                .args(ckb_types::bytes::Bytes::from(vec![0xcc; 20]).pack())
                .build(),
        )
        .build();
    let tx = TransactionBuilder::default()
        .output(
            packed::CellOutput::new_builder()
                .capacity(123456u64.pack())
                .build(),
        )
        .output_data(Vec::<u8>::new().pack())
        .witness(miner_witness.as_bytes().pack())
        .build();
    let tx_hash = tx.hash();
    let block = BlockBuilder::default()
        .number(11u64.pack())
        .epoch(ckb_types::core::EpochNumberWithFraction::new(1, 0, 1000).pack())
        .parent_hash(packed::Byte32::new(parent))
        .timestamp(1700000000000u64.pack())
        .transaction(tx)
        .build();
    let block_hash = block.hash();
    let adopted11 = BlockBuilder::default()
        .number(11u64.pack())
        .epoch(ckb_types::core::EpochNumberWithFraction::new(1, 0, 1000).pack())
        .parent_hash(packed::Byte32::new(parent))
        .timestamp(1700000000100u64.pack())
        .build();
    let adopted12 = BlockBuilder::default()
        .number(12u64.pack())
        .epoch(ckb_types::core::EpochNumberWithFraction::new(1, 1, 1000).pack())
        .parent_hash(adopted11.hash())
        .timestamp(1700000000200u64.pack())
        .build();
    let adopted_hash = adopted12.hash();
    let chain = seed_ckb_chain(&[block, adopted11, adopted12]);
    let id = 1754000000000;
    let event = ReorgEvent {
        detected_at: id / 1000,
        kind: ckbadger_store::types::ReorgEventKind::Automatic,
        fork_point: 10,
        fork_point_hash: parent.to_vec(),
        old_tip: 11,
        old_tip_hash: block_hash.as_slice().to_vec(),
        first_orphan_hash: Some(block_hash.as_slice().try_into().unwrap()),
        new_tip: 12,
        new_tip_hash: adopted_hash.as_slice().to_vec(),
        depth: 1,
        orphaned_blocks: 1,
        orphaned_txs: 1,
        reverted_by_event: None,
        superseded_by_tip_hash: None,
        reconcile_interrupted: false,
        reverses_events: vec![],
    };
    let key = ckbadger_store::keys::encode_reorg_event_key(id, &[0x11; 16]).unwrap();
    store
        .put_cf(
            store.cf_reorg_events(),
            key.as_bytes(),
            &bincode::serialize(&event).unwrap(),
        )
        .unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    ))
    .await;
    let (status, json) = get_json(
        &app,
        &format!("/forks/10/{}", &hex::encode(block_hash.as_slice())[..8]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["event"]["id"], id);
    assert_eq!(
        json["orphanedBlocks"][0]["hash"],
        format!("0x{}", hex::encode(block_hash.as_slice()))
    );
    assert_eq!(
        json["orphanedTransactions"][0]["hash"],
        format!("0x{}", hex::encode(tx_hash.as_slice()))
    );
    assert_eq!(json["orphanedTransactions"][0]["totalCapacity"], "123456");
}

/// CH-41: the Hardforks page's VM lanes say, per reference hash_type
/// (type / data1 / data2 / data), how many known script versions the lane
/// holds and how many live cells reference them, both counts of the one set
/// the lane draws (polish lane H3, fix round, READ-H3 H4): on a data lane the
/// versions the registry pins with that hash type and the live cells of
/// those forms; on `type` the versions bound to a Type ID and the live cells
/// naming those Type IDs (it counted the registry's `type` forms, so a lane
/// with no version beside 7 live references read "7 · no known script yet").
#[tokio::test]
async fn hardforks_counts_live_references_and_known_versions_per_hash_type() {
    use ckbadger_store::ScriptReferenceInfo;

    let store = test_store();
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        "lanes",
        &ScriptFamilyInfo {
            family_id: "lanes".into(),
            name: "Lanes".into(),
            versions_count: 2,
            ..Default::default()
        },
    );
    let (ref_a, ref_b, ref_c) = (vec![0xa1; 32], vec![0xb1; 32], vec![0xc1; 32]);
    for (version, references) in [
        (vec![0x01; 32], vec![(ref_a.clone(), 1u8)]),
        (
            vec![0x02; 32],
            vec![(ref_b.clone(), 2u8), (ref_c.clone(), 1u8)],
        ),
    ] {
        batch.put_script_version(
            &version,
            &ScriptVersionInfo {
                version_hash: version.clone(),
                family_id: Some("lanes".into()),
                registered_references: references,
                ..Default::default()
            },
        );
    }
    // a third version, registered under no hash type, bound to a Type ID at 30
    let type_id = type_id_script(&[0x0d; 32]);
    let bound_type_id = ckbadger_common::script_hash(&type_id.0, 1, &type_id.1).to_vec();
    let bound = vec![0x03; 32];
    batch.put_script_version(
        &bound,
        &ScriptVersionInfo {
            version_hash: bound.clone(),
            family_id: Some("lanes".into()),
            type_id_deployments: vec![(bound_type_id.clone(), 30)],
            ..Default::default()
        },
    );
    put_binding_fixture_header(&mut batch, 0, 1_573_852_190_812, 0);
    put_binding_fixture_header(&mut batch, 30, 1_650_000_000_000, 9);
    put_binding_fixture_code_cell(
        &mut batch,
        &bound,
        30,
        &[0x30; 32],
        0,
        0,
        1_650_000_000_000,
        Some(&type_id),
    );
    batch.commit().unwrap();
    for (hash_type, reference, lock_live, type_live) in [
        (1u8, &ref_a, 5, 2),
        (2u8, &ref_b, 3, 0),
        (1u8, &bound_type_id, 8, 3),
    ] {
        store
            .put_script_reference_info_direct(
                hash_type,
                reference,
                &ScriptReferenceInfo {
                    reference_hash: reference.clone(),
                    hash_type,
                    lock_cells_count: lock_live,
                    lock_live_cells_count: lock_live,
                    type_cells_count: type_live,
                    type_live_cells_count: type_live,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let mut config = test_config(store);
    let rpc = MockServer::start().await;
    mount_consensus_rpc(&rpc, mainnet_get_consensus_result()).await;
    config.ckb_rpc_url = rpc.uri();
    let app = create_router(config).await;
    let (status, body) = get_json(&app, "/hardforks").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Re-pinned (polish lane H3, (a)): the `type` lane's versions are the
    // ones bound to a Type ID (the chain's record); the two declared under
    // `type` by the registry were never bound, so the lane counts the third
    // only (it counted 2). Re-pinned (fix round, H4): its live references are
    // the live cells naming the Type ID it was bound to, 11 (they were the
    // registry's `type` forms', 7, beside no version).
    assert_eq!(
        body["hashTypeLanes"],
        serde_json::json!([
            {"hashType": "type", "knownVersions": 1, "liveReferences": "11"},
            {"hashType": "data1", "knownVersions": 1, "liveReferences": "3"},
            {"hashType": "data2", "knownVersions": 0, "liveReferences": "0"},
            {"hashType": "data", "knownVersions": 0, "liveReferences": "0"},
        ]),
        "{body}"
    );
}

/// Polish lane H3 (board 6, ask 1, (c)): today's use is a present-tense
/// sentence beside the lanes, never a dot on them. `liveUse` says, per hash
/// type, how many known versions live cells run with it at the response's tip
/// (every observed reference form with a live cell resolved to what it runs by
/// the one resolver, as lane O's reverted `liveHashTypes` did), and how many
/// such forms run one of several binaries, a known one among them, so no one
/// version (counted apart, never as a version). A version deployed at genesis
/// that live cells run by data1 counts under data1 today (lane O's case); no
/// deployment marker carries today's use, so nothing on the lanes can draw it.
#[tokio::test]
async fn hardforks_states_todays_use_of_the_known_versions_by_hash_type() {
    use ckbadger_store::ScriptReferenceInfo;

    let store = test_store();
    let type_id = type_id_script(&[0x07; 32]);
    let ref_a = ckbadger_common::script_hash(&type_id.0, 1, &type_id.1).to_vec();
    let (v1, v2, v3, v4, unknown, unknown_two) = (
        vec![0x01; 32],
        vec![0x02; 32],
        vec![0x03; 32],
        vec![0x04; 32],
        vec![0x05; 32],
        vec![0x06; 32],
    );
    let (ref_c, ref_g) = (vec![0xc1; 32], vec![0x9a; 32]);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        "today",
        &ScriptFamilyInfo {
            family_id: "today".into(),
            name: "Today".into(),
            versions_count: 4,
            ..Default::default()
        },
    );
    for (version, registered, bindings) in [
        // bound to a Type ID at 5; live cells name the Type ID
        (&v1, vec![(ref_a.clone(), 1u8)], vec![(ref_a.clone(), 5i64)]),
        // registered by data1; live cells use it so
        (&v2, vec![(v2.clone(), 2u8)], vec![]),
        // deployed at genesis, registered under no hash type; live cells use
        // it by data1 and by data
        (&v3, vec![], vec![]),
        // run through a generic type reference whose live code cells hold it
        // and a binary of no family
        (&v4, vec![], vec![]),
    ] {
        batch.put_script_version(
            version,
            &ScriptVersionInfo {
                version_hash: version.clone(),
                family_id: Some("today".into()),
                registered_references: registered,
                type_id_deployments: bindings,
                ..Default::default()
            },
        );
    }
    batch.put_script_version(
        &unknown,
        &ScriptVersionInfo {
            version_hash: unknown.clone(),
            ..Default::default()
        },
    );
    put_binding_fixture_header(&mut batch, 0, 1_573_852_190_812, 0);
    put_binding_fixture_header(&mut batch, 5, 1_700_000_000_000, 9);
    put_binding_fixture_code_cell(
        &mut batch,
        &v3,
        0,
        &[0x30; 32],
        0,
        0,
        1_573_852_190_812,
        None,
    );
    put_binding_fixture_code_cell(
        &mut batch,
        &v1,
        5,
        &[0x10; 32],
        0,
        0,
        1_700_000_000_000,
        Some(&type_id),
    );
    put_binding_fixture_code_cell(
        &mut batch,
        &v2,
        5,
        &[0x20; 32],
        1,
        0,
        1_700_000_000_000,
        None,
    );
    put_binding_fixture_code_cell(
        &mut batch,
        &v4,
        5,
        &[0x40; 32],
        2,
        0,
        1_700_000_000_000,
        None,
    );
    batch.put_live_code_cell(&ref_g, &[0x40; 32], 0, &generic_code_cell_row(&v4));
    batch.put_live_code_cell(&ref_g, &[0x60; 32], 0, &generic_code_cell_row(&unknown_two));
    batch.commit().unwrap();
    store
        .put_script_reference_to_version_direct(1, &ref_a, &v1)
        .unwrap();
    for (hash_type, reference, lock_live, type_live) in [
        (1u8, &ref_a, 5, 2),
        (2u8, &v2, 3, 0),
        (2u8, &v3, 1, 0),
        (0u8, &v3, 4, 0),
        // v1 by data2 once, in a cell spent since: no live use today, a use ever
        (4u8, &v1, 0, 0),
        (1u8, &ref_g, 2, 0),
        // no live cell: runs nothing today
        (1u8, &ref_c, 0, 0),
        // a binary of no family: no known version
        (2u8, &unknown, 9, 0),
    ] {
        store
            .put_script_reference_info_direct(
                hash_type,
                reference,
                &ScriptReferenceInfo {
                    reference_hash: reference.clone(),
                    hash_type,
                    lock_cells_count: lock_live + 1,
                    lock_live_cells_count: lock_live,
                    type_cells_count: type_live,
                    type_live_cells_count: type_live,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let mut config = test_config(store);
    let rpc = MockServer::start().await;
    mount_consensus_rpc(&rpc, mainnet_get_consensus_result()).await;
    config.ckb_rpc_url = rpc.uri();
    let app = create_router(config).await;
    let (status, body) = get_json(&app, "/hardforks").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["tipBlock"], 5,
        "today is the tip it was read at: {body}"
    );
    assert_eq!(
        body["liveUse"],
        serde_json::json!([
            {"hashType": "type", "knownVersions": 1, "severalReferences": 1},
            {"hashType": "data1", "knownVersions": 2, "severalReferences": 0},
            {"hashType": "data2", "knownVersions": 0, "severalReferences": 0},
            {"hashType": "data", "knownVersions": 1, "severalReferences": 0},
        ]),
        "{body}"
    );
    // Polish lane H3, fix round (READ-H3 H2): what cells have ever done, for
    // a card's "yet": per data hash type, the known versions some cell, live
    // or spent, has referenced with it (a data form names its own binary, and
    // its cumulative cell counter never falls but with a rolled-back block):
    // data2's v1 counts here and not today
    assert_eq!(
        body["referencedEver"],
        serde_json::json!([
            {"hashType": "data1", "knownVersions": 2},
            {"hashType": "data2", "knownVersions": 1},
            {"hashType": "data", "knownVersions": 1},
        ]),
        "{body}"
    );
    // nothing on the lanes reads today's use: the genesis version stays off
    // the data1 lane (it is registered under no hash type and never bound)
    for mark in body["scriptDeployments"].as_array().unwrap() {
        assert!(mark.get("liveHashTypes").is_none(), "{mark}");
    }
    let v3_mark = body["scriptDeployments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|mark| mark["versionHash"] == format!("0x{}", hex::encode(&v3)))
        .unwrap();
    assert_eq!(v3_mark["hashTypes"], serde_json::json!([]), "{body}");
    assert_eq!(v3_mark["typeIdBindings"], serde_json::json!([]), "{body}");
    assert_eq!(body["hashTypeLanes"][1]["knownVersions"], 1, "{body}");
}

/// Lane rd/api-lock-names: a day's script counts count each script by its
/// pair (code hash, hash type) and name it by its pair. A day that called the
/// default lock (its code hash by `type`) once and the same code hash by
/// `data` once called two scripts once each; the default lock's name does not
/// reach the script by data, and the two are not summed under one code hash.
#[tokio::test]
async fn by_pair_daily_activity_script_counts_count_and_name_each_pair() {
    let store = test_store();
    run_label_import_bundled(store.as_ref(), "mainnet").unwrap();
    // the genesis default lock's Type ID bound to its binary, as the indexer records it
    observe_default_lock_deployment(store.as_ref());
    let secp = default_lock_code_hash();
    let mut day = ckbadger_store::types::DailyActivityStats::default();
    let mut actions = make_test_tx_actions(&[0x12; 32], &[0xa1; 32], &[0xba; 32], 5, 1, 0, 0);
    actions.lock_calls = [1i16, 0]
        .into_iter()
        .map(|hash_type| ckbadger_store::types::LockCallEntry {
            lock_code_hash: secp.clone(),
            lock_hash_type: hash_type,
            lock_args: vec![0x12; 20],
        })
        .collect();
    day.accumulate_from_tx_actions((&actions).into()).unwrap();
    store.put_daily_activity_stats("20240115", &day).unwrap();
    // the day's chain row, which the route reads its user transactions from
    // (fix/readability's daily route: a day without it is refused)
    store
        .put_daily_stats(
            "20240115",
            &ckbadger_store::types::DailyStats {
                transactions_count: 1,
                ..Default::default()
            },
        )
        .unwrap();
    seed_tip_block_on_utc8_day(&store, 10, "2024-01-16");
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, "/stats/daily-activities?days=0").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let counts = json[0]["scriptCounts"].as_array().unwrap();
    assert_eq!(counts.len(), 2, "two scripts, one call each: {json}");
    let of = |hash_type: &str| {
        counts
            .iter()
            .find(|entry| entry["hashType"] == hash_type)
            .unwrap_or_else(|| panic!("no count for the pair by {hash_type}: {json}"))
    };
    assert_eq!(of("type")["codeHash"], TEST_SECP_LOCK_CODE_HASH, "{json}");
    assert_eq!(of("type")["name"], "Default Lock", "{json}");
    assert_eq!(of("type")["count"], 1, "{json}");
    assert_eq!(of("data")["codeHash"], TEST_SECP_LOCK_CODE_HASH, "{json}");
    assert!(
        of("data")["name"].is_null(),
        "the default lock's name does not reach the script by data: {json}"
    );
    assert_eq!(of("data")["count"], 1, "{json}");
}

/// lane exactness, part A, A1: the miners card's "Others" is the window's blocks found by every miner after the five
/// largest, which the route states (`restBlocks`); the page subtracted the five from the total.
/// Seven miners found 30, 20, 15, 10, 8, 5 and 2 blocks: the five largest 83 of 90, the rest 7.
#[tokio::test]
async fn miner_distribution_states_the_blocks_past_the_five_largest() {
    let store = test_store();
    let utc8 = chrono::FixedOffset::east_opt(ckbadger_common::CKB_UTC8_OFFSET).unwrap();
    let day = chrono::Utc::now().with_timezone(&utc8).date_naive() - chrono::Duration::days(1);
    let key = day.format("%Y%m%d").to_string();
    for (i, blocks) in [30, 20, 15, 10, 8, 5, 2].into_iter().enumerate() {
        let hash = vec![0x10 + i as u8; 32];
        store
            .put_miner_stats(
                &key,
                &hash,
                &MinerStats {
                    miner_lock_hash: hash.clone(),
                    blocks_count: blocks,
                    last_block_number: 99,
                },
            )
            .unwrap();
    }
    seed_tip_block_on_utc8_day(
        &store,
        50,
        &(day + chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string(),
    );
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, "/charts/miner-address-distribution").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["totalBlocks"], 90);
    assert_eq!(json["data"].as_array().unwrap().len(), 7);
    assert_eq!(json["restBlocks"], 7, "{json}");
}
