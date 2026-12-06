//! `POST /api/v1/verify/entity-statistics` — the bounded, read-only export the
//! verifier compares chain-derived expectations against.
//!
//! Everything it returns must come from one read pin, as raw stored values, with
//! the sync state that makes them meaningful. It never computes a new user
//! statistic, never calls the node, and never writes.

use crate::common::*;

const ROUTE: &str = "/api/v1/verify/entity-statistics";

fn token_hash(byte: u8) -> Vec<u8> {
    vec![byte; 32]
}

fn hex0x(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(bytes))
}

/// Seed a synced tip so the export has an anchor to pin itself to.
fn seed_anchor(store: &Arc<CkbadgerStore>, tip: i64, hash: &[u8]) {
    store
        .set_sync_status(&ckbadger_store::types::SyncStatus {
            tip_block_number: tip,
            tip_block_hash: hash.to_vec(),
            total_transactions: 0,
            total_cells_created: 0,
            total_cells_consumed: 0,
            last_synced_at: 0,
            sync_started_at: None,
            sync_started_block: 0,
            sync_ema_rate: None,
            bulk_sync_completed_at: None,
            bulk_sync_completed_block: None,
            deep_fork_detected: false,
            deep_fork_info: None,
        })
        .unwrap();
}

/// Write one family's retention state through the only path the writer uses.
fn seed_retention(store: &Arc<CkbadgerStore>, state: &ckbadger_store::types::HourlyRetentionState) {
    let mut batch = StoreBatch::new(store);
    batch.put_hourly_retention_state(state);
    batch.commit().unwrap();
}

fn seed_token(store: &Arc<CkbadgerStore>, type_hash: &[u8], rows: &[(u32, i128, i128)]) {
    let mut batch = StoreBatch::new(store);
    put_token_in_batch_as_indexed(
        &mut batch,
        type_hash,
        &TokenInfo {
            type_code_hash: vec![0xa1; 32],
            hash_type: 1,
            type_args: vec![0x01],
            standard: "xudt".to_string(),
            name: Some("Fixture".to_string()),
            symbol: Some("FIX".to_string()),
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 0,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        },
    );
    batch.commit().unwrap();
    for (date, capacity, knowledge) in rows {
        store
            .put_token_daily_delta(
                type_hash,
                *date,
                &TokenDailyDelta {
                    owned_capacity_delta: *capacity,
                    owned_knowledge_delta: *knowledge,
                    tx_count: 1,
                    ..Default::default()
                },
            )
            .unwrap();
    }
}

async fn post(app: axum::Router, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(ROUTE)
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&body).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        panic!(
            "response body must be JSON ({e}): {}",
            String::from_utf8_lossy(&bytes)
        )
    });
    (status, json)
}

#[tokio::test]
async fn exports_raw_daily_deltas_as_exact_decimal_strings() {
    let store = test_store();
    let hash = token_hash(0xaa);
    seed_anchor(&store, 1_234, &token_hash(0x01));
    // 2^53 + 1 is the smallest integer f64 cannot represent: a float round-trip
    // turns it back into 2^53, which is exactly what this export must not do.
    // The series is otherwise a valid live-capacity history, so the index's own
    // accumulation of it succeeds.
    seed_token(
        &store,
        &hash,
        &[
            (20260912, 9_007_199_254_740_993, 12_345),
            (20260913, -1, -1),
        ],
    );

    let app = create_router_without_warmup(test_config(store));
    let (status, body) = post(
        app,
        serde_json::json!({ "entities": [{ "kind": "token", "id": hex0x(&hash) }] }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["anchor"]["blockNumber"], 1_234);
    assert_eq!(body["anchor"]["blockHash"], hex0x(&token_hash(0x01)));
    assert_eq!(body["complete"], true);
    assert_eq!(body["calendar"], serde_json::Value::Null);
    assert!(body.as_object().unwrap().contains_key("calendar"));

    let entity = &body["entities"][0];
    assert_eq!(entity["kind"], "token");
    assert_eq!(entity["id"], hex0x(&hash));
    assert_eq!(entity["present"], true);
    assert_eq!(entity["rowCount"], 2);
    assert_eq!(entity["complete"], true);

    // The index's own current totals, so the verifier can compare them against
    // the chain's live set rather than against a restatement of these rows.
    // The type script the selector names, from the same pinned read. The
    // verifier needs it to query chain history and must not have to ask an
    // endpoint that also computes aggregates.
    assert_eq!(entity["typeScript"]["codeHash"], hex0x(&[0xa1; 32]));
    assert_eq!(entity["typeScript"]["hashType"], "type");
    assert_eq!(entity["typeScript"]["args"], "0x01");

    assert_eq!(entity["currentCapacity"], "9007199254740992");
    assert_eq!(entity["currentKnowledge"], "12344");

    let daily = entity["daily"].as_array().unwrap();
    assert_eq!(daily.len(), 2);
    assert_eq!(daily[0]["date"], 20260912);
    assert_eq!(daily[0]["capacityDelta"], "9007199254740993");
    assert_eq!(daily[0]["knowledgeDelta"], "12345");
    assert_eq!(daily[1]["date"], 20260913);
    assert_eq!(daily[1]["capacityDelta"], "-1");
    assert_eq!(daily[1]["knowledgeDelta"], "-1");
}

/// A corrupt row series makes the checked accumulation fail. That is evidence
/// of exactly the bug this endpoint exists to expose, so it is reported — with
/// the daily rows still exported, so the verifier can name the offending day —
/// rather than collapsing the request into a 500.
#[tokio::test]
async fn an_accumulation_that_cannot_be_computed_is_reported_not_a_server_error() {
    let store = test_store();
    let hash = token_hash(0xb7);
    seed_anchor(&store, 10, &token_hash(0x0b));
    // Consuming more than was ever created: live capacity would go negative.
    seed_token(&store, &hash, &[(20260101, 100, 50), (20260102, -300, -50)]);

    let app = create_router_without_warmup(test_config(store));
    let (status, body) = post(
        app,
        serde_json::json!({ "entities": [{ "kind": "token", "id": hex0x(&hash) }] }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    let entity = &body["entities"][0];
    assert!(entity["currentCapacity"].is_null());
    assert!(entity["currentError"]
        .as_str()
        .unwrap_or_default()
        .contains("underflow"));
    assert_eq!(
        entity["typeScript"]["hashType"], "type",
        "identity survives a corrupt row series; only the totals do not"
    );
    assert_eq!(
        entity["daily"].as_array().unwrap().len(),
        2,
        "the rows that prove the corruption must still be exported"
    );
}

#[tokio::test]
async fn an_entity_with_no_index_row_reports_present_false() {
    let store = test_store();
    seed_anchor(&store, 10, &token_hash(0x02));

    let app = create_router_without_warmup(test_config(store));
    let (status, body) = post(
        app,
        serde_json::json!({ "entities": [{ "kind": "token", "id": hex0x(&token_hash(0xbb)) }] }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    let entity = &body["entities"][0];
    assert_eq!(entity["present"], false);
    assert_eq!(entity["rowCount"], 0);
    assert_eq!(entity["currentCapacity"], "0");
    assert_eq!(entity["currentKnowledge"], "0");
    assert!(
        entity["typeScript"].is_null(),
        "an absent entity has no script to publish"
    );
    assert_eq!(
        entity["complete"], true,
        "an absent entity is fully exported: the verifier decides whether absence is a failure"
    );
    assert!(entity["daily"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn a_row_budget_below_the_stored_rows_reports_incomplete_instead_of_truncating_silently() {
    let store = test_store();
    let hash = token_hash(0xcc);
    seed_anchor(&store, 10, &token_hash(0x03));
    seed_token(
        &store,
        &hash,
        &[(20260101, 1, 1), (20260102, 2, 2), (20260103, 3, 3)],
    );

    let app = create_router_without_warmup(test_config(store));
    let (status, body) = post(
        app,
        serde_json::json!({
            "entities": [{ "kind": "token", "id": hex0x(&hash) }],
            "maxDailyRows": 2
        }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    let entity = &body["entities"][0];
    assert_eq!(entity["rowCount"], 3, "rowCount is what the store holds");
    assert_eq!(entity["daily"].as_array().unwrap().len(), 2);
    assert_eq!(entity["complete"], false);
    assert_eq!(
        entity["currentCapacity"], "6",
        "the current total accumulates every stored row, not just the returned page"
    );
    assert_eq!(
        body["complete"], false,
        "a truncated entity makes the whole export incomplete"
    );
}

/// A fresh router over a fresh anchored store, so each limit case is isolated.
fn anchored_router(anchor_byte: u8) -> axum::Router {
    let store = test_store();
    seed_anchor(&store, 10, &token_hash(anchor_byte));
    create_router_without_warmup(test_config(store))
}

#[tokio::test]
async fn a_request_over_the_server_limits_is_rejected() {
    let too_many: Vec<serde_json::Value> = (0..17u8)
        .map(|i| serde_json::json!({ "kind": "token", "id": hex0x(&token_hash(i)) }))
        .collect();
    let (status, body) = post(
        anchored_router(0x04),
        serde_json::json!({ "entities": too_many }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["message"].as_str().unwrap().contains("16"), "{body:?}");

    let (status, body) = post(
        anchored_router(0x04),
        serde_json::json!({
            "entities": [{ "kind": "token", "id": hex0x(&token_hash(1)) }],
            "maxDailyRows": 8193
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body["message"].as_str().unwrap().contains("8192"),
        "{body:?}"
    );

    let (status, _) = post(anchored_router(0x04), serde_json::json!({ "entities": [] })).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an empty selection verifies nothing"
    );

    let (status, body) = post(
        anchored_router(0x04),
        serde_json::json!({ "entities": [{ "kind": "spore", "id": hex0x(&token_hash(1)) }] }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an unsupported family must be refused, never answered with an empty export"
    );
    assert!(
        body["message"].as_str().unwrap().contains("token"),
        "{body:?}"
    );
}

/// A pinned anchor the store has moved past is the chain moving, not a
/// malformed request. Nothing is exported, and the actual anchor comes back
/// structurally so a client can re-pin without parsing prose.
#[tokio::test]
async fn an_expected_anchor_that_no_longer_matches_withholds_the_export() {
    let store = test_store();
    let hash = token_hash(0xa5);
    seed_anchor(&store, 500, &token_hash(0x05));
    seed_token(&store, &hash, &[(20260101, 11, 7)]);

    let app = create_router_without_warmup(test_config(store));
    let (status, body) = post(
        app,
        serde_json::json!({
            "entities": [{ "kind": "token", "id": hex0x(&hash) }],
            "expectedAnchor": { "blockNumber": 499, "blockHash": hex0x(&token_hash(0x99)) }
        }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["complete"], false);
    assert_eq!(body["anchorMismatch"]["expected"]["blockNumber"], 499);
    assert_eq!(
        body["anchorMismatch"]["expected"]["blockHash"],
        hex0x(&token_hash(0x99))
    );
    assert_eq!(body["anchorMismatch"]["actual"]["blockNumber"], 500);
    assert_eq!(
        body["anchorMismatch"]["actual"]["blockHash"],
        hex0x(&token_hash(0x05))
    );
    assert_eq!(body["anchor"]["blockNumber"], 500);

    let entity = &body["entities"][0];
    assert_eq!(entity["complete"], false);
    assert!(
        entity["daily"].as_array().unwrap().is_empty(),
        "rows from this view must not be handed out against another anchor"
    );
    assert!(entity["currentCapacity"].is_null());
}

#[tokio::test]
async fn a_matching_expected_anchor_is_accepted() {
    let store = test_store();
    seed_anchor(&store, 500, &token_hash(0x05));

    let app = create_router_without_warmup(test_config(store));
    let (status, body) = post(
        app,
        serde_json::json!({
            "entities": [{ "kind": "token", "id": hex0x(&token_hash(1)) }],
            "expectedAnchor": { "blockNumber": 500, "blockHash": hex0x(&token_hash(0x05)) }
        }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["anchor"]["blockNumber"], 500);
    assert!(
        body["anchorMismatch"].is_null(),
        "a matching anchor is not a mismatch"
    );
}

#[tokio::test]
async fn an_unfinished_bulk_session_withholds_the_numbers() {
    let store = test_store();
    let hash = token_hash(0xde);
    seed_anchor(&store, 42, &token_hash(0x07));
    seed_token(&store, &hash, &[(20260101, 7, 7)]);
    store
        .set_bulk_build_session_marker(Some(&ckbadger_store::types::BulkBuildSessionMarker {
            run_id: "run".to_string(),
            started_at: 1,
            start_block: 0,
        }))
        .unwrap();

    let app = create_router_without_warmup(test_config(store));
    let (status, body) = post(
        app,
        serde_json::json!({ "entities": [{ "kind": "token", "id": hex0x(&hash) }] }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["state"]["bulkSessionInProgress"], true);
    assert_eq!(body["complete"], false);
    assert!(body["entities"][0]["daily"].as_array().unwrap().is_empty());
}

/// A store that has never written the coverage contract or a retention round
/// must say it has no evidence rather than imply one. Absence is reported per
/// family, because retention runs per family.
#[tokio::test]
async fn absent_contract_and_retention_rows_report_absence_of_evidence() {
    let store = test_store();
    seed_anchor(&store, 42, &token_hash(0x08));

    let app = create_router_without_warmup(test_config(store));
    let (status, body) = post(
        app,
        serde_json::json!({ "entities": [{ "kind": "token", "id": hex0x(&token_hash(1)) }] }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert!(
        body["state"]["entityStatsUndoContract"].is_null(),
        "no contract is written yet; null is the honest answer"
    );
    assert_eq!(
        body["state"]["hourlyRetention"],
        serde_json::json!({ "token": "unknown", "mnft": "unknown" }),
        "a family with no row is unknown, not a zero boundary"
    );
    assert_eq!(body["state"]["liveCellSummaryInitialized"], false);
    assert_eq!(body["state"]["deepForkDetected"], false);
}

/// The stored coverage contract is published field for field, including the
/// tip it was last advanced at: a floor without the block it was written at
/// cannot be told from a stale one.
#[tokio::test]
async fn the_undo_contract_is_published_with_every_stored_field() {
    let store = test_store();
    seed_anchor(&store, 9_001, &token_hash(0x11));
    store
        .put_entity_stats_undo_contract(&ckbadger_store::types::EntityStatsUndoContract {
            version: 1,
            coverage_floor_block: 8_800,
            updated_at_block: 9_000,
        })
        .unwrap();

    let app = create_router_without_warmup(test_config(store));
    let (status, body) = post(
        app,
        serde_json::json!({ "entities": [{ "kind": "token", "id": hex0x(&token_hash(1)) }] }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["state"]["entityStatsUndoContract"],
        serde_json::json!({
            "version": 1,
            "coverageFloorBlock": 8_800,
            "updatedAtBlock": 9_000,
        })
    );
}

/// A round that reached the end of its family is the only state whose
/// `executedCutoffHour` is a boundary a reader may trust.
#[tokio::test]
async fn a_completed_retention_round_is_authoritative() {
    let store = test_store();
    seed_anchor(&store, 500, &token_hash(0x12));
    seed_retention(
        &store,
        &ckbadger_store::types::HourlyRetentionState {
            policy_version: 1,
            family: ckbadger_store::types::HourlyRetentionFamily::Token,
            executed_cutoff_hour: 480_000,
            round_in_progress_cutoff_hour: None,
            cursor: None,
            round_started_at: 1_700_000_000_000,
            round_completed_at: Some(1_700_000_060_000),
        },
    );

    let app = create_router_without_warmup(test_config(store));
    let (status, body) = post(
        app,
        serde_json::json!({ "entities": [{ "kind": "token", "id": hex0x(&token_hash(1)) }] }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["state"]["hourlyRetention"]["token"],
        serde_json::json!({
            "authoritative": true,
            "policyVersion": 1,
            "executedCutoffHour": 480_000,
            "roundInProgressCutoffHour": null,
            "cursor": null,
            "roundStartedAt": 1_700_000_000_000i64,
            "roundCompletedAt": 1_700_000_060_000i64,
        })
    );
}

/// A round that stopped at a cursor has deleted only the keys before it, so the
/// family is reported in full — and reported as not a boundary.
///
/// The two families are read independently: `token` being half-swept says
/// nothing about `mnft`, and a single collapsed verdict would hide exactly the
/// family a verifier has to look at.
#[tokio::test]
async fn an_interrupted_retention_round_is_reported_but_not_authoritative() {
    let store = test_store();
    seed_anchor(&store, 501, &token_hash(0x13));
    seed_retention(
        &store,
        &ckbadger_store::types::HourlyRetentionState {
            policy_version: 1,
            family: ckbadger_store::types::HourlyRetentionFamily::Mnft,
            executed_cutoff_hour: 470_000,
            round_in_progress_cutoff_hour: Some(480_000),
            cursor: Some(vec![0xde, 0xad, 0xbe, 0xef]),
            round_started_at: 1_700_000_000_000,
            round_completed_at: None,
        },
    );

    let app = create_router_without_warmup(test_config(store));
    let (status, body) = post(
        app,
        serde_json::json!({ "entities": [{ "kind": "token", "id": hex0x(&token_hash(1)) }] }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["state"]["hourlyRetention"]["mnft"],
        serde_json::json!({
            "authoritative": false,
            "policyVersion": 1,
            "executedCutoffHour": 470_000,
            "roundInProgressCutoffHour": 480_000,
            "cursor": "0xdeadbeef",
            "roundStartedAt": 1_700_000_000_000i64,
            "roundCompletedAt": null,
        })
    );
    assert_eq!(
        body["state"]["hourlyRetention"]["token"], "unknown",
        "the other family has no row and must stay unknown, not inherit this one"
    );
}

/// Two families with different histories are reported as two answers.
#[tokio::test]
async fn each_family_reports_its_own_retention_state() {
    let store = test_store();
    seed_anchor(&store, 502, &token_hash(0x14));
    seed_retention(
        &store,
        &ckbadger_store::types::HourlyRetentionState {
            policy_version: 1,
            family: ckbadger_store::types::HourlyRetentionFamily::Token,
            executed_cutoff_hour: 480_000,
            round_in_progress_cutoff_hour: None,
            cursor: None,
            round_started_at: 1_700_000_000_000,
            round_completed_at: Some(1_700_000_060_000),
        },
    );
    seed_retention(
        &store,
        &ckbadger_store::types::HourlyRetentionState {
            policy_version: 1,
            family: ckbadger_store::types::HourlyRetentionFamily::Mnft,
            executed_cutoff_hour: 460_000,
            round_in_progress_cutoff_hour: Some(480_000),
            cursor: Some(vec![0x01]),
            round_started_at: 1_700_000_010_000,
            round_completed_at: None,
        },
    );

    let app = create_router_without_warmup(test_config(store));
    let (status, body) = post(
        app,
        serde_json::json!({ "entities": [{ "kind": "token", "id": hex0x(&token_hash(1)) }] }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["state"]["hourlyRetention"]["token"]["authoritative"],
        true
    );
    assert_eq!(
        body["state"]["hourlyRetention"]["token"]["executedCutoffHour"],
        480_000
    );
    assert_eq!(
        body["state"]["hourlyRetention"]["mnft"]["authoritative"],
        false
    );
    assert_eq!(
        body["state"]["hourlyRetention"]["mnft"]["executedCutoffHour"],
        460_000
    );
}

/// The export must read the pinned store, never the background warmup cache.
///
/// The public asset endpoints serve cached aggregates that were computed under
/// a *different* read view. Labelling those with this request's anchor would
/// hand the verifier numbers and an anchor that never coexisted — the exact
/// incoherence the read pin exists to prevent.
#[tokio::test]
async fn the_export_ignores_the_warmup_cache() {
    let store = test_store();
    let hash = token_hash(0xc9);
    seed_anchor(&store, 7_000, &token_hash(0x0c));
    seed_token(&store, &hash, &[(20260101, 100, 50), (20260102, 40, 20)]);

    let state = test_app_state(test_config(store));
    // Warm the caches the way a running API would, then poison the token entry
    // so a handler that consults it cannot accidentally agree with the store.
    dispatch_initial_warmup(state.clone(), false).await;
    assert!(
        state.token_cache.load().is_some(),
        "the cache must be populated, or this test proves nothing"
    );
    state.token_cache.store(std::sync::Arc::new(Some(
        ckbadger_api::warmup::AssetCacheSnapshot {
            anchor: None,
            entries: vec![poisoned_token_entry(&hex0x(&hash))],
        },
    )));

    let app = axum::Router::new()
        .nest("/api/v1", api_routes())
        .layer(axum::middleware::from_fn(ckbadger_api::pin_read_view))
        .with_state(state);

    let (status, body) = post(
        app,
        serde_json::json!({ "entities": [{ "kind": "token", "id": hex0x(&hash) }] }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    let entity = &body["entities"][0];
    assert_eq!(
        entity["currentCapacity"], "140",
        "the current total must come from the pinned store, not the cache"
    );
    assert_eq!(entity["currentKnowledge"], "70");
    assert_eq!(entity["rowCount"], 2);
    let daily = entity["daily"].as_array().unwrap();
    assert_eq!(daily[0]["capacityDelta"], "100");
    assert_eq!(daily[1]["capacityDelta"], "40");
}

/// A cache entry claiming wildly different totals for the same token.
fn poisoned_token_entry(id: &str) -> ckbadger_api::warmup::CachedAssetEntry {
    ckbadger_api::warmup::CachedAssetEntry {
        id: id.to_string(),
        asset_type: "token".to_string(),
        standard: "xudt".to_string(),
        name: Some("Stale".to_string()),
        symbol: Some("STALE".to_string()),
        icon_url: None,
        holders_count: 0,
        transfers_count: 0,
        live_count: None,
        activities_count: None,
        transfers_24h: 0,
        decimals: Some(8),
        total_supply: None,
        maximum_supply: None,
        content_type: None,
        content_size: None,
        cluster_id: None,
        cluster_name: None,
        owned_capacity: Some("999999999".to_string()),
        owned_knowledge: Some("888888888".to_string()),
        composition_tier: None,
        onchain_ratio: None,
        onchain_count: None,
        type_code_hash: Some(hex0x(&[0xa1; 32])),
        type_hash_type: Some("type".to_string()),
        type_args: Some("0x01".to_string()),
        description: None,
    }
}

/// The endpoint reads; it must leave the store byte-identical.
#[tokio::test]
async fn the_export_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
    let hash = token_hash(0xef);
    seed_anchor(&store, 99, &token_hash(0x09));
    seed_token(&store, &hash, &[(20260101, 5, 5), (20260102, -5, -5)]);
    store.flush_all_memtables().unwrap();

    let files_before = store_files(dir.path());
    let rows_before = store.list_token_daily_deltas(&hash).unwrap();

    // The export reads no derived aggregate; the underived config keeps the
    // test harness itself from writing (deriving) between the two snapshots.
    let app = create_router_without_warmup(test_config_underived(store.clone()));
    let (status, _) = post(
        app,
        serde_json::json!({ "entities": [{ "kind": "token", "id": hex0x(&hash) }] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    assert_eq!(
        store_files(dir.path()),
        files_before,
        "the export must not create or grow any store file"
    );
    let rows_after = store.list_token_daily_deltas(&hash).unwrap();
    assert_eq!(rows_before.len(), rows_after.len());
    for (before, after) in rows_before.iter().zip(rows_after.iter()) {
        assert_eq!(before.0, after.0);
        assert_eq!(before.1.owned_capacity_delta, after.1.owned_capacity_delta);
        assert_eq!(
            before.1.owned_knowledge_delta,
            after.1.owned_knowledge_delta
        );
    }
}

/// Every data file under the store root, with its size. RocksDB's textual LOG
/// is excluded: it records reads as well as writes.
fn store_files(root: &std::path::Path) -> Vec<(String, u64)> {
    fn walk(dir: &std::path::Path, prefix: &str, out: &mut Vec<(String, u64)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if path.is_dir() {
                walk(&path, &rel, out);
            } else if !name.starts_with("LOG") {
                out.push((rel, entry.metadata().unwrap().len()));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, "", &mut out);
    out.sort();
    out
}

fn calendar_request() -> serde_json::Value {
    serde_json::json!({
        "entities": [{ "kind": "token", "id": hex0x(&token_hash(0xce)) }],
        "includeCalendar": true
    })
}

fn seed_calendar_headers(store: &Arc<CkbadgerStore>, blocks: &[(i64, i64)]) {
    seed_block_headers_at(store, blocks);
    let tip = blocks.iter().map(|(number, _)| *number).max().unwrap();
    let header = store.get_block_header(tip).unwrap().unwrap();
    seed_anchor(store, tip, &header.hash);
}

#[tokio::test]
async fn indexed_calendar_preserves_quiet_midnight_and_raw_time_regression() {
    let store = test_store();
    seed_calendar_headers(
        &store,
        &[
            (0, utc_ms("2026-01-01T15:59:50Z")),
            // This block has no token activity, but crosses the calendar boundary.
            (1, utc_ms("2026-01-01T16:00:02Z")),
            (2, utc_ms("2026-01-01T15:59:58Z")),
            // January 3 has no blocks; it must not receive a fabricated interval.
            (3, utc_ms("2026-01-03T16:00:00Z")),
            (4, utc_ms("2026-01-03T15:59:58Z")),
        ],
    );
    seed_token(
        &store,
        &token_hash(0xce),
        &[(20260101, 10, 5), (20260104, -10, -5)],
    );
    let app = create_router_without_warmup(test_config(store));
    let (status, body) = post(app, calendar_request()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["calendar"],
        serde_json::json!({
            "source": "indexed_chain_time", "independentlyVerified": false, "complete": true,
            "buckets": [
                { "date": 20260101, "startBlock": 0, "endBlock": 0 },
                { "date": 20260102, "startBlock": 1, "endBlock": 2 },
                { "date": 20260104, "startBlock": 3, "endBlock": 4 }
            ]
        })
    );
    assert_eq!(body["complete"], true);
    assert_eq!(body["entities"][0]["daily"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn indexed_calendar_missing_genesis_or_search_header_is_an_error() {
    for missing in [0, 1] {
        let store = test_store();
        seed_calendar_headers(
            &store,
            &[
                (0, utc_ms("2026-01-01T15:59:50Z")),
                (1, utc_ms("2026-01-01T16:00:02Z")),
                (2, utc_ms("2026-01-02T16:00:02Z")),
            ],
        );
        store
            .delete_cf(
                store.cf_block_headers(),
                &ckbadger_store::keys::encode_block_num(missing),
            )
            .unwrap();
        let (status, body) = post(
            create_router_without_warmup(test_config(store)),
            calendar_request(),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::INTERNAL_SERVER_ERROR,
            "missing={missing}: {body}"
        );
        assert!(
            body["message"]
                .as_str()
                .unwrap()
                .contains(&format!("block={missing}")),
            "{body}"
        );
    }
}

#[tokio::test]
async fn indexed_calendar_requires_header_tip_and_hash_to_match_sync_anchor() {
    for wrong_height in [false, true] {
        let store = test_store();
        seed_calendar_headers(&store, &[(0, utc_ms("2026-01-01T00:00:00Z"))]);
        seed_anchor(&store, if wrong_height { 1 } else { 0 }, &token_hash(0xf0));
        let (status, body) = post(
            create_router_without_warmup(test_config(store)),
            calendar_request(),
        )
        .await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
        assert!(
            body["message"]
                .as_str()
                .unwrap()
                .contains("calendar anchor"),
            "{body}"
        );
    }
}

#[tokio::test]
async fn indexed_calendar_rejects_negative_anchor_and_inconsistent_boundary_dates() {
    let store = test_store();
    seed_anchor(&store, -1, &token_hash(0x01));
    let (status, body) = post(
        create_router_without_warmup(test_config(store)),
        calendar_request(),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(
        body["message"].as_str().unwrap().contains("block=-1"),
        "{body}"
    );

    let store = test_store();
    seed_calendar_headers(
        &store,
        &[
            (0, utc_ms("2026-01-01T00:00:00Z")),
            (1, utc_ms("2026-01-03T00:00:00Z")),
            (2, utc_ms("2026-01-03T00:00:01Z")),
        ],
    );
    let mut corrupt = store.get_block_header(2).unwrap().unwrap();
    corrupt.chain_time_ms = utc_ms("2026-01-02T00:00:00Z");
    let mut batch = StoreBatch::new(&store);
    batch.put_block_header(2, &corrupt);
    batch.commit().unwrap();
    let (status, body) = post(
        create_router_without_warmup(test_config(store)),
        calendar_request(),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(
        body["message"].as_str().unwrap().contains("calendar"),
        "{body}"
    );
}

#[tokio::test]
async fn indexed_calendar_cap_marks_both_calendar_and_export_incomplete() {
    let store = test_store();
    let base = utc_ms("2020-01-01T00:00:00Z");
    let blocks: Vec<_> = (0..=8192)
        .map(|number| (number, base + number * 86_400_000))
        .collect();
    seed_calendar_headers(&store, &blocks);
    let (status, body) = post(
        create_router_without_warmup(test_config(store)),
        calendar_request(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["calendar"]["buckets"].as_array().unwrap().len(), 8192);
    assert_eq!(body["calendar"]["complete"], false);
    assert_eq!(body["complete"], false);
    assert_eq!(body["calendar"]["buckets"][8191]["endBlock"], 8191);
}

#[tokio::test]
async fn indexed_calendar_withheld_state_does_not_read_incomplete_headers() {
    for mismatch in [false, true] {
        let store = test_store();
        // Deliberately no headers: withheld state must not try to build a calendar.
        seed_anchor(&store, 10, &token_hash(0x10));
        let mut request = calendar_request();
        if mismatch {
            request["expectedAnchor"] =
                serde_json::json!({ "blockNumber": 9, "blockHash": hex0x(&token_hash(9)) });
        } else {
            store
                .update_sync_status(|status| status.deep_fork_detected = true)
                .unwrap();
        }
        let (status, body) = post(create_router_without_warmup(test_config(store)), request).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["calendar"], serde_json::Value::Null);
        assert!(body.as_object().unwrap().contains_key("calendar"));
        assert_eq!(body["complete"], false);
    }
}

#[tokio::test]
async fn indexed_calendar_and_entities_share_the_secondary_view_without_writes() {
    let directory = tempfile::tempdir().unwrap();
    let primary_path = directory.path().join("primary");
    let secondary_path = directory.path().join("secondary");
    let primary = Arc::new(CkbadgerStore::open_test_unified(&primary_path).unwrap());
    seed_calendar_headers(&primary, &[(0, utc_ms("2026-01-01T00:00:00Z"))]);
    seed_token(&primary, &token_hash(0xce), &[(20260101, 10, 5)]);
    primary.flush_all_memtables().unwrap();
    let secondary = Arc::new(
        CkbadgerStore::open_test_unified_secondary(&primary_path, &secondary_path).unwrap(),
    );
    // The router catches the secondary up once before it serves (J7); the
    // indexer's next block lands after that, so only the next catch-up shows it.
    let app = create_router_without_warmup(test_config(secondary.clone()));
    seed_calendar_headers(&primary, &[(1, utc_ms("2026-01-02T00:00:00Z"))]);
    primary
        .put_token_daily_delta(
            &token_hash(0xce),
            20260102,
            &TokenDailyDelta {
                owned_capacity_delta: 20,
                owned_knowledge_delta: 10,
                tx_count: 1,
                ..Default::default()
            },
        )
        .unwrap();
    primary.flush_all_memtables().unwrap();
    let before = store_files(&primary_path);
    let (status, body) = post(app.clone(), calendar_request()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["anchor"]["blockNumber"], 0);
    assert_eq!(
        body["calendar"]["buckets"],
        serde_json::json!([{ "date": 20260101, "startBlock": 0, "endBlock": 0 }])
    );
    assert_eq!(body["entities"][0]["currentCapacity"], "10");
    assert_eq!(store_files(&primary_path), before);

    secondary.refresh().unwrap();
    let (status, body) = post(app, calendar_request()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["anchor"]["blockNumber"], 1);
    assert_eq!(body["calendar"]["buckets"].as_array().unwrap().len(), 2);
    assert_eq!(body["entities"][0]["currentCapacity"], "30");
    assert_eq!(store_files(&primary_path), before);
}

#[tokio::test]
async fn indexed_calendar_shares_the_response_byte_budget_with_daily_rows() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(CkbadgerStore::open_test_unified(directory.path()).unwrap());
    let base = utc_ms("2020-01-01T00:00:00Z");
    let blocks: Vec<_> = (0..8192)
        .map(|number| (number, base + number * 86_400_000))
        .collect();
    seed_calendar_headers(&store, &blocks);
    let mut entities = Vec::new();
    for byte in 1..=5 {
        let hash = token_hash(byte);
        seed_token(&store, &hash, &[]);
        for (_, time) in &blocks {
            let date: u32 = chrono::DateTime::from_timestamp_millis(*time)
                .unwrap()
                .format("%Y%m%d")
                .to_string()
                .parse()
                .unwrap();
            store
                .put_token_daily_delta(
                    &hash,
                    date,
                    &TokenDailyDelta {
                        owned_capacity_delta: 10i128.pow(33),
                        owned_knowledge_delta: 5 * 10i128.pow(32),
                        tx_count: 1,
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        entities.push(serde_json::json!({ "kind": "token", "id": hex0x(&hash) }));
    }
    let app = create_router_without_warmup(test_config(store));
    let request = serde_json::json!({ "entities": entities });
    let (status, without_calendar) = post(app.clone(), request.clone()).await;
    assert_eq!(status, StatusCode::OK, "{without_calendar}");
    let mut request_with_calendar = request;
    request_with_calendar["includeCalendar"] = true.into();
    let (status, with_calendar) = post(app, request_with_calendar).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(with_calendar["calendar"]["complete"], true);
    assert_eq!(
        with_calendar["calendar"]["buckets"]
            .as_array()
            .unwrap()
            .len(),
        8192
    );
    assert_eq!(with_calendar["complete"], false);
    let rows = |body: &serde_json::Value| -> usize {
        body["entities"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entity| entity["daily"].as_array().unwrap().len())
            .sum()
    };
    assert!(
        rows(&with_calendar) < rows(&without_calendar),
        "calendar must consume the same budget as daily rows"
    );
    assert!(serde_json::to_vec(&with_calendar).unwrap().len() <= 4 * 1024 * 1024);
}

// ── `GET /api/v1/verify/data-hash-rows` (D-2) ─────────────────────────────

fn data_cell(data_size: i32, data_hash: &[u8]) -> ckbadger_store::LiveCellInfo {
    ckbadger_store::LiveCellInfo {
        capacity: 100_00000000,
        lock_code_hash: [0x22; 32],
        lock_hash_type: 1,
        lock_args: vec![],
        type_code_hash: None,
        type_hash_type: None,
        type_args: None,
        data_size,
        udt_amount: None,
        data_hash: Some(data_hash.to_vec().try_into().unwrap()),
    }
}

/// A live and a consumed cell carrying the same data, indexed as the writers
/// index them (the consumed cell keeps its data-hash row).
fn seed_data_hash_rows(store: &Arc<CkbadgerStore>, data_hash: &[u8]) {
    let mut batch = StoreBatch::new(store);
    batch.put_cell(&[0x01; 32], 0, &data_cell(6, data_hash), 5);
    batch.put_cell_by_data_hash(
        data_hash,
        5,
        &[0x01; 32],
        0,
        ckbadger_store::CodeCellPlace {
            tx_index: 0,
            timestamp_ms: 0,
        },
    );
    batch
        .put_cell_payload_by_outpoint(&[0x02; 32], 1, &data_cell(6, data_hash))
        .unwrap();
    batch.put_consumed_cell(&[0x02; 32], 1, &data_cell(6, data_hash), 7, 9, 1);
    batch.put_cell_by_data_hash(
        data_hash,
        7,
        &[0x02; 32],
        1,
        ckbadger_store::CodeCellPlace {
            tx_index: 0,
            timestamp_ms: 0,
        },
    );
    batch.commit().unwrap();
}

#[tokio::test]
async fn data_hash_rows_lists_live_and_consumed_rows_with_their_data_size() {
    let store = test_store();
    let data_hash = [0xda; 32];
    seed_data_hash_rows(&store, &data_hash);
    let app = create_router_without_warmup(test_config(store));

    let (status, body) = get_json(
        &app,
        &format!("/verify/data-hash-rows?data_hash={}", hex0x(&data_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        serde_json::json!({
            "dataHash": hex0x(&data_hash),
            "rows": [
                {"txHash": hex0x(&[0x01; 32]), "outputIndex": 0, "createdAtBlock": 5, "live": true, "dataSize": 6},
                {"txHash": hex0x(&[0x02; 32]), "outputIndex": 1, "createdAtBlock": 7, "live": false, "dataSize": 6},
            ],
            "complete": true,
        })
    );

    let (status, body) = get_json(
        &app,
        &format!(
            "/verify/data-hash-rows?data_hash={}&limit=1",
            hex0x(&data_hash)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"].as_array().unwrap().len(), 1, "{body}");
    assert_eq!(
        body["complete"], false,
        "a bounded answer says it is partial"
    );
}

#[tokio::test]
async fn data_hash_rows_reports_a_dangling_row_by_name() {
    let store = test_store();
    let data_hash = [0xdb; 32];
    let mut batch = StoreBatch::new(&store);
    batch.put_cell_by_data_hash(
        &data_hash,
        11,
        &[0x03; 32],
        2,
        ckbadger_store::CodeCellPlace {
            tx_index: 0,
            timestamp_ms: 0,
        },
    );
    batch.commit().unwrap();
    let app = create_router_without_warmup(test_config(store));

    let (status, body) = get_json(
        &app,
        &format!("/verify/data-hash-rows?data_hash={}", hex0x(&data_hash)),
    )
    .await;

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    let message = body.to_string();
    assert!(
        message.contains("cell_by_data_hash index row names no live or consumed cell")
            && message.contains(&format!("outpoint=0x{}:2", hex::encode([0x03; 32])))
            && message.contains("block=11"),
        "{body}"
    );
}

#[tokio::test]
async fn data_hash_rows_rejects_a_limit_over_the_cap() {
    let app = create_router_without_warmup(test_config(test_store()));
    let (status, body) = get_json(
        &app,
        &format!(
            "/verify/data-hash-rows?data_hash={}&limit=65",
            hex0x(&[0xdc; 32])
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

// ── `GET /api/v1/verify/live-code-cells` (resync fix round 2, E) ──────────

/// resync fix round 4 (the third read's NOTE-4): the export's bound held at
/// the route: under a type whose 67th row is unreadable, `limit=64` reads at
/// most 65 rows and answers; a route that read every row of the type would
/// meet the bad row and fail.
#[tokio::test]
async fn live_code_cells_export_under_a_type_reads_no_row_past_its_bound() {
    let store = test_store();
    let mut batch = StoreBatch::new(&store);
    for tx in 0..66u8 {
        batch.put_live_code_cell(
            &[0x20; 32],
            &[tx; 32],
            0,
            &generic_code_cell_row(&[0xb1; 32]),
        );
    }
    batch.commit().unwrap();
    // the 67th row of the type, a value of 31 bytes: no binary
    let key = ckbadger_store::keys::encode_live_code_cell_key(&[0x20; 32], &[0xff; 32], 0);
    store
        .put_cf(store.cf_live_code_cells_by_type(), &key, &[0xb1; 31])
        .unwrap();
    let app = create_router_without_warmup(test_config(store));
    let (status, body) = get_json(
        &app,
        &format!(
            "/verify/live-code-cells?type_hash={}&limit=64",
            hex0x(&[0x20; 32])
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"].as_array().unwrap().len(), 64, "{body}");
    assert_eq!(body["complete"], false, "{body}");
}

/// resync fix round 3, item 2 (tests NOTE-5): under a type with more rows
/// than an answer holds, the export answers `limit` rows and `complete:
/// false` (S43 then names the type as not compared, never reports its rows
/// missing); it reads one row past the answer.
#[tokio::test]
async fn live_code_cells_export_under_a_type_says_when_more_rows_follow() {
    let store = test_store();
    let mut batch = StoreBatch::new(&store);
    for tx in 0..65u8 {
        batch.put_live_code_cell(
            &[0x20; 32],
            &[tx; 32],
            0,
            &generic_code_cell_row(&[0xb1; 32]),
        );
    }
    batch.commit().unwrap();
    assert_eq!(
        store
            .list_live_code_cells_by_type_up_to(&[0x20; 32], 3)
            .unwrap()
            .len(),
        3,
        "the read stops at its bound"
    );
    let app = create_router_without_warmup(test_config(store));
    let (status, body) = get_json(
        &app,
        &format!(
            "/verify/live-code-cells?type_hash={}&limit=64",
            hex0x(&[0x20; 32])
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"].as_array().unwrap().len(), 64, "{body}");
    assert_eq!(body["complete"], false, "{body}");
}

/// The export reads `live_code_cells_by_type` raw: every row under a type
/// script hash with `complete`, or the rows from a key on (the verifier's
/// random start), each with its type hash, outpoint and binary; one of the two
/// parameters, a limit within the cap.
#[tokio::test]
async fn live_code_cells_export_reads_the_index_under_a_type_and_from_a_key() {
    let store = test_store();
    let mut batch = StoreBatch::new(&store);
    batch.put_live_code_cell(
        &[0x20; 32],
        &[0x01; 32],
        0,
        &generic_code_cell_row(&[0xb1; 32]),
    );
    batch.put_live_code_cell(
        &[0x20; 32],
        &[0x02; 32],
        3,
        &generic_code_cell_row(&[0xb2; 32]),
    );
    batch.put_live_code_cell(
        &[0x40; 32],
        &[0x03; 32],
        1,
        &code_cell_row(&[0xb3; 32], true, &[0x44; 32], 2, &[0x07; 3]),
    );
    batch.commit().unwrap();
    let app = create_router_without_warmup(test_config(store));

    let (status, body) = get_json(
        &app,
        &format!("/verify/live-code-cells?type_hash={}", hex0x(&[0x20; 32])),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // lane "scripts list": each row with its Type ID flag and its lock
    let secp = hex0x(&default_lock_code_hash());
    assert_eq!(
        body,
        serde_json::json!({
            "rows": [
                {"typeHash": hex0x(&[0x20; 32]), "txHash": hex0x(&[0x01; 32]),
                 "outputIndex": 0, "binary": hex0x(&[0xb1; 32]), "nativeTypeId": false,
                 "lockCodeHash": secp, "lockHashType": "type", "lockArgs": hex0x(&[0x01; 20])},
                {"typeHash": hex0x(&[0x20; 32]), "txHash": hex0x(&[0x02; 32]),
                 "outputIndex": 3, "binary": hex0x(&[0xb2; 32]), "nativeTypeId": false,
                 "lockCodeHash": secp, "lockHashType": "type", "lockArgs": hex0x(&[0x01; 20])},
            ],
            "complete": true,
        })
    );

    let (status, body) = get_json(
        &app,
        &format!(
            "/verify/live-code-cells?from={}&limit=1",
            hex0x(&[0x21; 32])
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["typeHash"], hex0x(&[0x40; 32]), "{body}");
    assert_eq!(body["rows"][0]["nativeTypeId"], true, "{body}");
    assert_eq!(body["rows"][0]["lockHashType"], "data1", "{body}");
    assert_eq!(body["rows"][0]["lockArgs"], hex0x(&[0x07; 3]), "{body}");
    assert_eq!(body["complete"], true, "{body}");

    let (status, body) = get_json(
        &app,
        &format!(
            "/verify/live-code-cells?from={}&limit=2",
            hex0x(&[0x00; 32])
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"].as_array().unwrap().len(), 2, "{body}");
    assert_eq!(body["complete"], false, "a third row follows: {body}");

    for bad in [
        "/verify/live-code-cells".to_string(),
        format!(
            "/verify/live-code-cells?type_hash={}&from={}",
            hex0x(&[0x20; 32]),
            hex0x(&[0x20; 32])
        ),
        format!(
            "/verify/live-code-cells?type_hash={}&limit=65",
            hex0x(&[0x20; 32])
        ),
    ] {
        let (status, body) = get_json(&app, &bad).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
    }
}

// ── `GET /api/v1/verify/code-cells` (lane "scripts list") ─────────────────

/// The export reads the code index (`cell_by_data_hash`) raw in key order:
/// each row's binary, block and out point and its place and time, and which
/// marker its out point holds (round 4: a live one, a consumed one, or
/// neither), from the first row or after a full key, `complete` when no row
/// follows; a limit within the cap, a key of the code index's width (lane
/// "scripts list", round 2: it took a 32-byte `from` and could not page
/// inside a binary).
#[tokio::test]
async fn code_cells_export_reads_the_code_index_after_a_key_with_each_rows_place() {
    let store = test_store();
    let mut batch = StoreBatch::new(&store);
    // the first row's cell is live, the second's consumed, the third's
    // out point holds neither marker
    batch.put_live_cell_marker_by_outpoint(&[0x01; 32], 0, 7);
    batch.put_consumed_cell_meta(&[0x02; 32], 1, 9, 12, 0);
    batch.put_cell_by_data_hash(
        &[0xa1; 32],
        7,
        &[0x01; 32],
        0,
        code_cell_place(2, 1_700_000_007_000),
    );
    batch.put_cell_by_data_hash(
        &[0xa1; 32],
        9,
        &[0x02; 32],
        1,
        code_cell_place(0, 1_700_000_009_000),
    );
    batch.put_cell_by_data_hash(
        &[0xb2; 32],
        3,
        &[0x03; 32],
        4,
        code_cell_place(5, 1_700_000_003_000),
    );
    batch.commit().unwrap();
    let app = create_router_without_warmup(test_config(store));

    let (status, body) = get_json(&app, "/verify/code-cells?limit=2").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        serde_json::json!({
            "rows": [
                {"dataHash": hex0x(&[0xa1; 32]), "blockNumber": 7, "txHash": hex0x(&[0x01; 32]),
                 "outputIndex": 0, "txIndex": 2, "timestampMs": 1_700_000_007_000i64,
                 "liveMarker": true, "consumedMarker": false},
                {"dataHash": hex0x(&[0xa1; 32]), "blockNumber": 9, "txHash": hex0x(&[0x02; 32]),
                 "outputIndex": 1, "txIndex": 0, "timestampMs": 1_700_000_009_000i64,
                 "liveMarker": false, "consumedMarker": true},
            ],
            "complete": false,
        })
    );
    let after = format!(
        "0x{}{:016x}{}{:04x}",
        hex::encode([0xa1; 32]),
        9,
        hex::encode([0x02; 32]),
        1
    );
    let (status, body) = get_json(&app, &format!("/verify/code-cells?limit=1&after={after}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"][0]["dataHash"], hex0x(&[0xb2; 32]), "{body}");
    assert_eq!(body["rows"][0]["txIndex"], 5, "{body}");
    assert_eq!(body["rows"][0]["liveMarker"], false, "{body}");
    assert_eq!(body["rows"][0]["consumedMarker"], false, "{body}");
    assert_eq!(body["complete"], true, "{body}");
    for bad in [
        "/verify/code-cells?limit=65".to_string(),
        "/verify/code-cells?limit=0".to_string(),
        format!("/verify/code-cells?after={}", hex0x(&[0xa1; 32])),
        "/verify/code-cells?after=0xzz".to_string(),
    ] {
        let (status, body) = get_json(&app, &bad).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
    }
}

/// Lane "scripts list", round 2, (c): the export pages through the whole code
/// index by key, inside a binary of more rows than one answer holds: each
/// answer continues after the last row's full key, and the walk returns each
/// row exactly once, in key order.
#[tokio::test]
async fn code_cells_export_pages_inside_a_binary_and_the_walk_returns_each_row_once() {
    let store = test_store();
    let mut batch = StoreBatch::new(&store);
    for n in 0..70u8 {
        batch.put_cell_by_data_hash(
            &[0xa1; 32],
            7 + i64::from(n % 3),
            &[n; 32],
            i16::from(n % 2),
            code_cell_place(u32::from(n), 1_700_000_007_000),
        );
    }
    batch.put_cell_by_data_hash(
        &[0xb2; 32],
        3,
        &[0x03; 32],
        4,
        code_cell_place(5, 1_700_000_003_000),
    );
    batch.commit().unwrap();
    let app = create_router_without_warmup(test_config(store));

    let key = |row: &serde_json::Value| {
        format!(
            "{}{:016x}{}{:04x}",
            row["dataHash"].as_str().unwrap().trim_start_matches("0x"),
            row["blockNumber"].as_i64().unwrap(),
            row["txHash"].as_str().unwrap().trim_start_matches("0x"),
            row["outputIndex"].as_i64().unwrap()
        )
    };
    let mut walked: Vec<serde_json::Value> = Vec::new();
    let mut after: Option<String> = None;
    let mut requests = 0;
    loop {
        let path = match &after {
            None => "/verify/code-cells?limit=64".to_string(),
            Some(after) => format!("/verify/code-cells?limit=64&after=0x{after}"),
        };
        let (status, body) = get_json(&app, &path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        requests += 1;
        let rows = body["rows"].as_array().unwrap();
        walked.extend(rows.iter().cloned());
        if body["complete"] == true {
            break;
        }
        after = Some(key(rows.last().unwrap()));
        assert!(requests < 10, "the walk ends");
    }
    assert_eq!(requests, 2, "71 rows in answers of 64");
    let keys: Vec<String> = walked.iter().map(key).collect();
    let mut sorted = keys.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(keys, sorted, "each row once, in key order");
    assert_eq!(keys.len(), 71);
    assert_eq!(walked[70]["dataHash"], hex0x(&[0xb2; 32]));
}

// ── S40 / S42 against the real transaction routes (lane "scripts list", round 2, item 7) ──

/// The Nervos DAO's type script (code hash, by type, no args): a type the
/// activity builder recognises (C7).
const REAL_ROUTE_DAO_CODE: [u8; 32] = [
    0x82, 0xd7, 0x6d, 0x1b, 0x75, 0xfe, 0x2f, 0xd9, 0xa2, 0x7d, 0xfb, 0xaa, 0x65, 0xa0, 0x39, 0x22,
    0x1a, 0x38, 0x0d, 0x76, 0xc9, 0x26, 0xf3, 0x78, 0xd3, 0xf8, 0x1c, 0xf3, 0xe7, 0xe1, 0x3f, 0x2e,
];

/// Mainnet Spore Cluster v2's code hash, by data1: another type the
/// activity builder recognises (C7).
const REAL_ROUTE_CLUSTER_CODE: [u8; 32] = [
    0x73, 0x66, 0xa6, 0x15, 0x34, 0xfa, 0x7c, 0x7e, 0x62, 0x25, 0xec, 0xc0, 0xd8, 0x28, 0xea, 0x3b,
    0x53, 0x66, 0xad, 0xec, 0x2b, 0x58, 0x20, 0x6f, 0x2e, 0xe8, 0x49, 0x95, 0xfe, 0x03, 0x00, 0x75,
];

/// One transfer at block 7, transaction 1: lock A spends its one cell, a
/// Nervos DAO cell (created by transaction 0 of the same block), and pays
/// lock B a plain cell and a Spore Cluster cell, the change back to A plain.
/// Each recognised type is on one side only (lane "scripts list", round 4,
/// 2): the DAO's on the input, the cluster's on an output, so a check that
/// read one side alone would miss a code the row states. In both stores as
/// they are written: the node's block (the detail route reads the
/// transaction there), the store's header, location, the input as consumed,
/// the outputs live, and the activity row (A sent, B received, both codes
/// recognised) the global feed lists. The config opens the node's store
/// through the API's CKB RocksDB reader.
fn real_route_transfer_config() -> (AppConfig, TestCkbChain, String) {
    let (store, chain, tx) = real_route_transfer();
    let config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    (config, chain, tx)
}

/// [`real_route_transfer_config`]'s store, the node's chain and the
/// transfer's hash.
fn real_route_transfer() -> (
    std::sync::Arc<ckbadger_store::CkbadgerStore>,
    TestCkbChain,
    String,
) {
    use ckb_types::{
        bytes::Bytes,
        core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder},
        packed,
        prelude::*,
    };
    let store = test_store();
    seed_genesis_baseline(&store);
    let lock = |args: u8| {
        packed::Script::new_builder()
            .code_hash(packed::Byte32::new([0x11; 32]))
            .hash_type(2u8.into())
            .args(Bytes::from(vec![args; 20]).pack())
            .build()
    };
    let (sender, receiver) = (lock(0x22), lock(0x33));
    let dao = packed::Script::new_builder()
        .code_hash(packed::Byte32::new(REAL_ROUTE_DAO_CODE))
        .hash_type(1u8.into())
        .build();
    let output = |lock: &packed::Script, capacity: u64| {
        packed::CellOutput::new_builder()
            .capacity(capacity.pack())
            .lock(lock.clone())
            .build()
    };
    let dao_output = |lock: &packed::Script, capacity: u64| {
        packed::CellOutput::new_builder()
            .capacity(capacity.pack())
            .lock(lock.clone())
            .type_(Some(dao.clone()).pack())
            .build()
    };
    let cluster = packed::Script::new_builder()
        .code_hash(packed::Byte32::new(REAL_ROUTE_CLUSTER_CODE))
        .hash_type(2u8.into())
        .args(Bytes::from(vec![0x44; 32]).pack())
        .build();
    let cluster_output = packed::CellOutput::new_builder()
        .capacity(200_00000000u64.pack())
        .lock(receiver.clone())
        .type_(Some(cluster).pack())
        .build();
    // A Nervos DAO history the indexer indexes (lane J6, READ-J6 L2): the sender's deposit
    // `0xd5…:0` made at block 5, asked to withdraw by `prev` at block 6 (its withdrawing cell at
    // the deposit's index, its data the deposit's block), completed by `tx` at block 7, which pays
    // the sender's output 1; the DAO's type on the input side only
    let deposit_block_hash = [0xb5; 32];
    let prev = TransactionBuilder::default()
        .input(
            packed::CellInput::new_builder()
                .previous_output(
                    packed::OutPoint::new_builder()
                        .tx_hash(packed::Byte32::new([0xd5; 32]))
                        .index(0u32.pack())
                        .build(),
                )
                .build(),
        )
        .header_dep(packed::Byte32::new(deposit_block_hash))
        .output(dao_output(&sender, 100_000_000_000))
        .output_data(Bytes::from(5u64.to_le_bytes().to_vec()).pack())
        .build();
    let prev_hash: [u8; 32] = prev.hash().unpack();
    let block6 = BlockBuilder::default()
        .number(6u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 6, 1800).pack())
        .transaction(prev.clone())
        .build();
    let block6_hash: [u8; 32] = block6.hash().unpack();
    let tx = TransactionBuilder::default()
        .header_dep(packed::Byte32::new(deposit_block_hash))
        .header_dep(block6.hash())
        .input(
            packed::CellInput::new_builder()
                .previous_output(
                    packed::OutPoint::new_builder()
                        .tx_hash(prev.hash())
                        .index(0u32.pack())
                        .build(),
                )
                .build(),
        )
        .output(output(&receiver, 600_00000000))
        .output(output(&sender, 199_00000000))
        .output(cluster_output)
        .outputs_data(vec![
            Bytes::new().pack(),
            Bytes::new().pack(),
            Bytes::new().pack(),
        ])
        .witness(Bytes::new().pack())
        .build();
    let tx_hash: [u8; 32] = tx.hash().unpack();
    let block = BlockBuilder::default()
        .number(7u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 7, 1800).pack())
        .transaction(tx)
        .build();
    let block_hash: [u8; 32] = block.hash().unpack();
    let chain = seed_ckb_chain(&[block6, block]);
    let cell = |args: u8, capacity: i64| LiveCellInfo {
        capacity,
        lock_code_hash: [0x11; 32],
        lock_hash_type: 2,
        lock_args: vec![args; 20],
        type_code_hash: None,
        type_hash_type: None,
        type_args: None,
        data_size: 0,
        udt_amount: None,
        data_hash: None,
    };
    let dao_cell = |args: u8, capacity: i64| LiveCellInfo {
        type_code_hash: Some(REAL_ROUTE_DAO_CODE),
        type_hash_type: Some(1),
        type_args: Some(vec![]),
        data_size: 8,
        ..cell(args, capacity)
    };
    let cluster_cell = |args: u8, capacity: i64| LiveCellInfo {
        type_code_hash: Some(REAL_ROUTE_CLUSTER_CODE),
        type_hash_type: Some(2),
        type_args: Some(vec![0x44; 32]),
        ..cell(args, capacity)
    };
    let mut batch = StoreBatch::new(store.as_ref());
    // every block's accumulated rate the genesis rate, where the DAO records read it
    const AR: i64 = 10_000_000_000_000_000;
    for (number, hash, count) in [
        (5, deposit_block_hash, 1),
        (6, block6_hash, 1),
        (7, block_hash, 1),
    ] {
        batch.put_block_header(
            number,
            &CachedBlockHeader {
                hash: hash.to_vec(),
                timestamp: 1_700_000_000_000,
                epoch_number: 1,
                epoch_index: number as i32,
                epoch_length: 1800,
                dao: dao_field_with_ar(AR as u64),
                transactions_count: count,
                uncles_count: 0,
                proposals_count: 0,
                compact_target: 0x1e083126,
                miner_lock_hash: None,
                cycles: None,
                chain_time_ms: 1_700_000_000_000,
            },
        );
    }
    batch.put_tx_hash_map(&tx_hash, 7, 0);
    batch.put_tx_index(
        7,
        0,
        &TxIndexEntry {
            tx_hash,
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: 3,
            fee: 1_00000000,
            tx_size: 300,
            cycles: None,
            semantic_tags: 0,
        },
    );
    // the withdrawing cell `prev` created at block 6, completed by `tx` at (7, 0)
    batch.put_consumed_cell(&prev_hash, 0, &dao_cell(0x22, 100_000_000_000), 6, 7, 0);
    // the records the indexer's writer leaves for that history (`common::DaoHistory`)
    DaoHistory::deposit(
        &[0xd5; 32],
        0,
        100_000_000_000,
        20,
        sender.calc_script_hash().as_slice(),
        5,
        AR,
        1_700_000_000_000,
    )
    .requested(&prev_hash, 0, 6, AR, 20)
    .completed(&tx_hash, 7, Some(1))
    .put(&mut batch);
    batch.put_cell(&tx_hash, 0, &cell(0x33, 600_00000000), 7);
    batch.put_cell(&tx_hash, 1, &cell(0x22, 199_00000000), 7);
    batch.put_cell(&tx_hash, 2, &cluster_cell(0x33, 200_00000000), 7);
    let party = |lock: &packed::Script, ckb_delta: i128, tags: u16| {
        ckbadger_store::types::ParticipantDelta {
            id: ckbadger_store::types::ParticipantId::lock(lock.calc_script_hash().as_slice())
                .unwrap(),
            ckb_delta,
            used_delta: 0,
            item_deltas: vec![],
            tags,
            roles: 0,
        }
    };
    batch.put_tx_actions(&TxActions {
        tx_hash: tx_hash.to_vec(),
        block_hash: block_hash.to_vec(),
        block_number: 7,
        tx_index: 0,
        timestamp: 1_700_000_000,
        is_cellbase: false,
        protocol_actions: vec![],
        type_calls: vec![],
        lock_calls: vec![],
        recognized_type_codes: vec![
            ckbadger_store::types::TypeCode {
                code_hash: REAL_ROUTE_DAO_CODE,
                hash_type: 1,
            },
            ckbadger_store::types::TypeCode {
                code_hash: REAL_ROUTE_CLUSTER_CODE,
                hash_type: 2,
            },
        ],
        participants: vec![
            party(&sender, -801_00000000, ckbadger_store::types::TAG_INPUT),
            party(&receiver, 800_00000000, 0),
        ],
    });
    batch.commit().unwrap();
    store
        .update_sync_status(|status| status.tip_block_number = status.tip_block_number.max(7))
        .unwrap();
    (store, chain, format!("0x{}", hex::encode(tx_hash)))
}

/// Serve the production router `app` and run `check` against it.
pub(crate) async fn run_check_on_real_router(
    app: axum::Router,
    check: Box<dyn ckbadger_indexer::verify::checks::Check>,
) -> anyhow::Result<ckbadger_indexer::verify::checks::CheckResult> {
    run_on_real_router(app, None, move |ctx| {
        check.run(
            ctx,
            &ckbadger_indexer::verify::checks::ProgressReporter::new(None),
        )
    })
    .await
}

/// [`run_check_on_real_router`] with the node RPC at `rpc_url` (a check that
/// reads the node as well as the API: lane "protocol drift", V).
pub(crate) async fn run_check_on_real_router_with_rpc(
    app: axum::Router,
    rpc_url: String,
    check: Box<dyn ckbadger_indexer::verify::checks::Check>,
) -> anyhow::Result<ckbadger_indexer::verify::checks::CheckResult> {
    run_on_real_router(app, Some(rpc_url), move |ctx| {
        check.run(
            ctx,
            &ckbadger_indexer::verify::checks::ProgressReporter::new(None),
        )
    })
    .await
}

/// Serve the production router `app` and run `work`, a check's own code,
/// against it over HTTP as `ckbadger verify` does, with the node RPC at
/// `rpc_url` when one is given.
async fn run_on_real_router<T: Send + 'static>(
    app: axum::Router,
    rpc_url: Option<String>,
    work: impl FnOnce(&ckbadger_indexer::verify::checks::CheckContext) -> T + Send + 'static,
) -> T {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let result = tokio::task::spawn_blocking(move || {
        let ctx = ckbadger_indexer::verify::checks::CheckContext {
            network: ckbadger_common::hardfork::NETWORK_MAINNET,
            api_url: format!("http://{address}/api/v1"),
            rpc_url,
            explorer_url: None,
            http: reqwest::blocking::Client::new(),
            sample_count: 10,
            seed: 42,
            tolerance: 0.001,
            cache_dir: None,
            entities: Vec::new(),
            verify_source_path: None,
            evidence_dir: None,
            entity_budget: Default::default(),
            source_profile: std::sync::Mutex::new(None),
        };
        work(&ctx)
    })
    .await
    .unwrap();
    server.abort();
    let _ = server.await;
    result
}

/// Lane "scripts list", round 2, item 7: S40 and S42 hold an activity to
/// its transaction's cells, and run here against what the REAL routes
/// answer, not a body written under a path: A's input is A's lock (A sent,
/// B did not), the input carries the DAO's type and an output the
/// cluster's, the two codes the row states (round 3, D: with no typed cell a
/// `type` the check did not read decoded as none, and the test passed;
/// round 4, 2: one code per side, so a check reading one side fails). On the bed they erred on
/// their first activity ("missing field `inputs`"): `/transactions/{hash}`
/// answers the summary, the cells are `/transactions/{hash}/detail`'s.
#[tokio::test]
async fn the_sent_and_recognised_type_checks_pass_on_the_real_transaction_routes() {
    use ckbadger_indexer::verify::api_checks::{
        ActivityRecognizedTypesMatchCells, ParticipantSentMatchesInputLocks,
    };
    let (config, _chain, tx) = real_route_transfer_config();
    // the fixture is what the checks read: the feed lists the transfer, the
    // detail route answers its cells
    let app = create_router(config).await;
    let (status, feed) = get_json(&app, "/activities?limit=10").await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    assert_eq!(feed["data"][0]["txHash"], tx, "{feed}");
    let (dao_code, cluster_code) = (hex0x(&REAL_ROUTE_DAO_CODE), hex0x(&REAL_ROUTE_CLUSTER_CODE));
    let stated: Vec<&str> = feed["data"][0]["recognizedTypes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|code| code["typeCodeHash"].as_str().unwrap())
        .collect();
    assert!(
        stated.len() == 2
            && stated.contains(&dao_code.as_str())
            && stated.contains(&cluster_code.as_str()),
        "{feed}"
    );
    let (status, detail) = get_json(&app, &format!("/transactions/{tx}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(
        detail["inputs"][0]["lock"]["args"],
        format!("0x{}", "22".repeat(20))
    );
    // the input as the store holds the consumed cell, the outputs as the
    // node's transaction states them: the DAO's code on the input only, the
    // cluster's on an output only
    assert_eq!(
        detail["inputs"][0]["type"]["codeHash"], dao_code,
        "{detail}"
    );
    assert!(detail["outputs"][0]["type"].is_null(), "{detail}");
    assert!(detail["outputs"][1]["type"].is_null(), "{detail}");
    assert_eq!(
        detail["outputs"][2]["type"]["codeHash"], cluster_code,
        "{detail}"
    );
    for (name, check) in [
        (
            "participant_sent_matches_input_locks",
            Box::new(ParticipantSentMatchesInputLocks)
                as Box<dyn ckbadger_indexer::verify::checks::Check>,
        ),
        (
            "activity_recognized_types_match_cells",
            Box::new(ActivityRecognizedTypesMatchCells),
        ),
    ] {
        let result = run_check_on_real_router(app.clone(), check)
            .await
            .unwrap_or_else(|error| panic!("{name} could not be completed: {error:#}"));
        assert!(result.passed(), "{name}: {:?}", result.findings);
        assert_eq!(result.items_checked, 1, "{name}: one activity held");
    }
}

/// What [`verify_check_api_paths`] read from the checks' source.
struct SweptPaths {
    /// `(file, method, path)`, the query cut and the `{…}` placeholders kept.
    paths: Vec<(&'static str, &'static str, String)>,
    /// The call sites whose path is none of the readings (a helper's own
    /// call on its caller's path), by file.
    unresolved: Vec<String>,
    /// The times a helper's name stands as a whole word in the code.
    seen: usize,
    /// Those read as a call. A name in any other form (a call written in a
    /// way the sweep cannot read, a helper passed as a value) leaves the two
    /// unequal.
    read: usize,
    /// Each call site read, in source order: its file and the paths its
    /// argument resolved to (round 4: a site's own paths, which `paths`
    /// merges with every other site's).
    sites: Vec<(&'static str, Vec<String>)>,
}

/// Lane "scripts list", round 3, D: S43's and S44's walk of the code index
/// ([`walk_code_index`], the checks' own code) against the production
/// router's `GET /verify/code-cells`: three binaries, one of 70 rows over
/// three blocks (more than one answer of 64 holds); each row once, in key
/// order, with the place and time written for it.
#[tokio::test]
async fn the_code_index_walk_reads_the_real_export_each_row_once_in_key_order() {
    use ckbadger_indexer::verify::api_checks::walk_code_index;
    let store = test_store();
    let mut batch = StoreBatch::new(&store);
    batch.put_cell_by_data_hash(
        &[0x05; 32],
        2,
        &[0x09; 32],
        3,
        code_cell_place(1, 1_700_000_002_000),
    );
    for n in 0..70u8 {
        batch.put_cell_by_data_hash(
            &[0xa1; 32],
            7 + i64::from(n % 3),
            &[n; 32],
            i16::from(n % 2),
            code_cell_place(u32::from(n), 1_700_000_007_000 + i64::from(n % 3)),
        );
    }
    batch.put_cell_by_data_hash(
        &[0xb2; 32],
        3,
        &[0x03; 32],
        4,
        code_cell_place(5, 1_700_000_003_000),
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;

    let rows = run_on_real_router(app, None, walk_code_index)
        .await
        .unwrap();
    assert_eq!(rows.len(), 72, "{rows:#?}");
    let keys: Vec<String> = rows.iter().map(|row| row.key_hex().unwrap()).collect();
    let mut sorted = keys.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(keys, sorted, "each row once, in key order");
    assert_eq!(rows[0].data_hash, hex0x(&[0x05; 32]));
    assert_eq!((rows[0].tx_index, rows[0].output_index), (1, 3));
    assert_eq!(rows[71].data_hash, hex0x(&[0xb2; 32]));
    // the export states each row's markers raw: these rows name no cell
    assert!(rows.iter().all(|row| row.names_no_cell()), "{rows:#?}");
    for row in &rows[1..71] {
        assert_eq!(row.data_hash, hex0x(&[0xa1; 32]));
        let n = u8::from_str_radix(&row.tx_hash[2..4], 16).unwrap();
        assert_eq!(row.tx_hash, hex0x(&[n; 32]));
        assert_eq!(
            (
                row.block_number,
                row.output_index,
                row.tx_index,
                row.timestamp_ms
            ),
            (
                7 + i64::from(n % 3),
                i64::from(n % 2),
                i64::from(n),
                1_700_000_007_000 + i64::from(n % 3)
            ),
            "{row:?}"
        );
    }
}

/// Lane "scripts list", round 3, E: S40 and S42 read the transaction (its
/// inputs' out points, its outputs) from the node's own store through the
/// API's CKB RocksDB reader. With the reader not open each check's error
/// names it, the route's own words: not a decode error, not a finding.
#[tokio::test]
async fn the_sent_and_recognised_type_checks_name_a_closed_ckb_reader() {
    use ckbadger_indexer::verify::api_checks::{
        ActivityRecognizedTypesMatchCells, ParticipantSentMatchesInputLocks,
    };
    let (store, chain, tx) = real_route_transfer();
    // no CKB RocksDB at the configured path: the API's reader does not open
    // (a store that opens but lacks the transaction is another error)
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        format!("{}/no-ckb-db-here", chain.path),
        None,
    ))
    .await;
    for (name, check) in [
        (
            "participant_sent_matches_input_locks",
            Box::new(ParticipantSentMatchesInputLocks)
                as Box<dyn ckbadger_indexer::verify::checks::Check>,
        ),
        (
            "activity_recognized_types_match_cells",
            Box::new(ActivityRecognizedTypesMatchCells),
        ),
    ] {
        let error = match run_check_on_real_router(app.clone(), check).await {
            Ok(result) => panic!(
                "{name} completed without the node's store: {:?}",
                result.findings
            ),
            Err(error) => format!("{error:#}"),
        };
        assert!(
            error.contains(&format!("GET transactions/{tx}/detail returned 500"))
                && error.contains("CKB RocksDB reader is not open"),
            "{name}: {error}"
        );
    }
}

/// The API paths the verify checks ask, read from the checks' own source
/// (lane "scripts list", round 3, A). A call site is a helper's name
/// (`api_get`, `api_get_or_not_found`, `api_post`, `all_cursor_pages`, and the
/// explorer checks' chart helpers that take our path) standing as a whole word
/// followed by `(` or by a turbofish `::<…>(`, plain or under a module path
/// (`super::checks::api_post(`), in the checks' code: not a definition, a
/// comment, a `use` or a file's test module. Its path argument is read as a
/// literal or a `format!` literal; as a call of a path function of the
/// checks' (every path literal its body formats); or as a local bound in the
/// enclosing function (its last `let`, a tuple binding included: every path
/// literal of that statement, so every arm of a `match`).
fn verify_check_api_paths() -> SweptPaths {
    const SOURCES: [(&str, &str); 6] = [
        (
            "api_checks.rs",
            include_str!("../../indexer/src/verify/api_checks.rs"),
        ),
        (
            "checks.rs",
            include_str!("../../indexer/src/verify/checks.rs"),
        ),
        (
            "dao_cells.rs",
            include_str!("../../indexer/src/verify/dao_cells.rs"),
        ),
        (
            "dao_consumed.rs",
            include_str!("../../indexer/src/verify/dao_consumed.rs"),
        ),
        (
            "entity_history.rs",
            include_str!("../../indexer/src/verify/entity_history.rs"),
        ),
        (
            "explorer.rs",
            include_str!("../../indexer/src/verify/explorer.rs"),
        ),
    ];
    // the API helpers, and the explorer checks' chart helpers that take our
    // path as their parameter (their own `api_get` is then a parameter's)
    const HELPERS: [(&str, &str); 8] = [
        ("api_get", "GET"),
        ("api_get_or_not_found", "GET"),
        ("api_get_answer", "GET"),
        ("api_post", "POST"),
        ("all_cursor_pages", "GET"),
        ("fetch_our_chart", "GET"),
        ("fetch_our_stacked_chart", "GET"),
        ("fetch_our_stacked_chart_sum_shannons", "GET"),
    ];
    fn identifier_char(c: char) -> bool {
        c.is_alphanumeric() || c == '_'
    }
    /// The offset in `text`, from `start`, of the first character at which
    /// `stop(character, depth)` holds, reading outside string and char
    /// literals; `depth` counts the brackets opened from `depth`.
    fn scan(
        text: &str,
        start: usize,
        mut depth: i32,
        stop: impl Fn(char, i32) -> bool,
    ) -> Option<usize> {
        let chars: Vec<(usize, char)> = text[start..].char_indices().collect();
        let (mut quoted, mut escaped, mut i) = (false, false, 0);
        while let Some(&(offset, c)) = chars.get(i) {
            i += 1;
            if quoted {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    quoted = false;
                }
                continue;
            }
            match c {
                '"' => quoted = true,
                '\'' if chars.get(i + 1).is_some_and(|&(_, close)| close == '\'') => {
                    i += 2;
                    continue;
                }
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                _ => {}
            }
            if stop(c, depth) {
                return Some(start + offset);
            }
        }
        None
    }
    /// The text between the bracket that opens before `open` and its match.
    fn inner(text: &str, open: usize) -> &str {
        let close = scan(text, open, 1, |_, depth| depth == 0)
            .unwrap_or_else(|| panic!("unbalanced call at {open}"));
        &text[open..close]
    }
    fn args(inner: &str) -> Vec<&str> {
        let mut out = Vec::new();
        let mut from = 0;
        while let Some(comma) = scan(inner, from, 0, |c, depth| c == ',' && depth == 0) {
            out.push(&inner[from..comma]);
            from = comma + 1;
        }
        out.push(&inner[from..]);
        out
    }
    fn literals(text: &str) -> Vec<String> {
        text.split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_string)
            .collect()
    }
    fn path_like(literal: &str) -> bool {
        let path = literal.split('?').next().unwrap_or_default();
        !path.contains(char::is_whitespace)
            && (literal.contains('/') || literal.contains('?'))
            && !literal.starts_with('{')
    }
    /// Where the argument list of the call whose name ends at `after` opens:
    /// right after a `(` or after a turbofish's `>(`.
    fn call_open(code: &str, after: usize) -> Option<usize> {
        let rest = &code[after..];
        if rest.starts_with('(') {
            return Some(after + 1);
        }
        let generics = rest.strip_prefix("::<")?;
        let mut depth = 1;
        let close = generics.char_indices().find_map(|(offset, c)| {
            match c {
                '<' => depth += 1,
                '>' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(offset)
        })?;
        let open = after + 3 + close + 1;
        code[open..].starts_with('(').then_some(open + 1)
    }
    let mut paths = Vec::new();
    let mut unresolved = Vec::new();
    let mut call_sites = Vec::new();
    let (mut seen, mut read) = (0, 0);
    for (file, source) in SOURCES {
        // the checks' code only: each file's test module is its last item;
        // comments and `use` statements blanked, a name in them is no call
        let mut in_use = false;
        let code = source
            .split("\n#[cfg(test)]\nmod ")
            .next()
            .unwrap()
            .lines()
            .map(|line| {
                let trimmed = line.trim_start();
                if trimmed.starts_with("//") {
                    return "";
                }
                if ["use ", "pub use ", "pub(crate) use ", "pub(super) use "]
                    .iter()
                    .any(|prefix| trimmed.starts_with(prefix))
                {
                    in_use = true;
                }
                if in_use {
                    in_use = !line.contains(';');
                    return "";
                }
                line
            })
            .collect::<Vec<_>>()
            .join("\n");
        for (name, method) in HELPERS {
            let sites: Vec<usize> = code
                .match_indices(name)
                .map(|(at, _)| at)
                .filter(|&at| {
                    !code[..at].chars().next_back().is_some_and(identifier_char)
                        && !code[at + name.len()..]
                            .chars()
                            .next()
                            .is_some_and(identifier_char)
                        && !code[..at].ends_with("fn ")
                })
                .collect();
            seen += sites.len();
            for at in sites {
                let Some(open) = call_open(&code, at + name.len()) else {
                    continue;
                };
                read += 1;
                let call_args = args(inner(&code, open));
                let arg = call_args.get(1).map(|arg| arg.trim()).unwrap_or_default();
                let target = arg.trim_start_matches(['&', '*']);
                let (bound, after_name) = target.split_at(
                    target
                        .find(|c: char| !identifier_char(c))
                        .unwrap_or(target.len()),
                );
                let templates: Vec<String> = if arg.contains('"') {
                    literals(arg).into_iter().take(1).collect()
                } else if after_name.starts_with('(') {
                    // a path function of the checks' (`transaction_cells_path`):
                    // every path literal its body formats
                    code.find(&format!("fn {bound}("))
                        .map(|defined| {
                            let body = &code[defined..];
                            literals(&body[..body.find("\n}\n").unwrap_or(body.len())])
                                .into_iter()
                                .filter(|literal| path_like(literal))
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    // a local of the enclosing function: its last `let`, a
                    // tuple binding included; every path literal of it
                    let scope = &code[code[..at].rfind("fn ").unwrap_or(0)..at];
                    scope
                        .match_indices("let ")
                        .map(|(start, _)| start)
                        .filter(|&start| {
                            !scope[..start]
                                .chars()
                                .next_back()
                                .is_some_and(identifier_char)
                        })
                        .filter_map(|start| {
                            let statement = &scope[start + 4..];
                            let equals = statement.find(" = ")?;
                            let pattern = statement[..equals]
                                .split(':')
                                .next()
                                .unwrap_or_default()
                                .trim();
                            let pattern = pattern.strip_prefix("mut ").unwrap_or(pattern);
                            let binds = pattern == bound
                                || (pattern.starts_with('(')
                                    && pattern.trim_matches(['(', ')']).split(',').any(|part| {
                                        let part = part.trim();
                                        part.strip_prefix("mut ").unwrap_or(part) == bound
                                    }));
                            binds.then_some(start + 4 + equals + 3)
                        })
                        .last()
                        .map(|value| {
                            let statement = &scope[value..];
                            let end = scan(statement, 0, 0, |c, depth| c == ';' && depth == 0)
                                .unwrap_or(statement.len());
                            literals(&statement[..end])
                                .into_iter()
                                .filter(|literal| path_like(literal))
                                .collect()
                        })
                        .unwrap_or_default()
                };
                let templates: Vec<String> = templates
                    .into_iter()
                    .filter(|template| !template.starts_with('{'))
                    .collect();
                if templates.is_empty() {
                    unresolved.push(format!("{file}: {name}(ctx, {arg}"));
                }
                let site: Vec<String> = templates
                    .iter()
                    .map(|template| {
                        template
                            .trim_start_matches('/')
                            .split('?')
                            .next()
                            .unwrap()
                            .to_string()
                    })
                    .collect();
                for path in &site {
                    paths.push((file, method, path.clone()));
                }
                call_sites.push((file, site));
            }
        }
    }
    paths.sort();
    paths.dedup();
    unresolved.sort();
    SweptPaths {
        paths,
        unresolved,
        seen,
        read,
        sites: call_sites,
    }
}

/// Lane "scripts list", round 2, item 7 (round 3, A): every path a verify
/// check asks of the API is a mounted route, by the method the check uses.
/// Each path the checks' source builds is asked of the production router,
/// every `{…}` placeholder filled with a 32-byte hex value: a route answers
/// (an entity it does not hold is a JSON error, a bad parameter a 400), an
/// unmounted path is the router's own empty 404, a mounted path asked by the
/// wrong method a 405. Every call site is read (the count of sites read must
/// make up the separate count of sites seen), so a call form the sweep cannot
/// read fails it rather than vanishing, and the list of calls whose path it
/// cannot resolve is the complete rest.
///
/// What it still cannot see (round 4, the exact limits; none occurs today):
/// - a mounted route that does not answer what the check reads (round 2's
///   S40 and S42 read `/transactions/{hash}`, mounted, whose summary holds no
///   cells: the real-route tests above hold that);
/// - a mistyped path a parameter route still matches (`cells/x/y` against
///   `/cells/{tx_hash}/{output_index}` answers a JSON 400, which reads as
///   mounted);
/// - a path a helper builds from its caller's (the four pinned below; their
///   callers' paths are swept);
/// - for a literal argument, any literal but the first: an inline
///   `if a { "x/y" } else { "z/w" }` would sweep `x/y` alone;
/// - a local resolves to the textually last `let <name> =` after the
///   enclosing `fn`, whatever its block scope: a binding in a sibling block,
///   or a closure parameter shadowing the name, would resolve wrongly;
/// - code after a file's first `#[cfg(test)] mod`, and any file outside the
///   six sources, is invisible to both counts.
#[tokio::test]
async fn every_path_a_verify_check_asks_of_the_api_is_a_mounted_route() {
    let SweptPaths {
        paths,
        unresolved,
        seen,
        read,
        sites,
    } = verify_check_api_paths();
    assert_eq!(
        read, seen,
        "every whole-word use of a helper's name in the checks' code is a call the sweep reads"
    );
    assert!(
        paths.len() > 60,
        "the sweep reads the checks' paths: {paths:?}"
    );
    // the call forms round 2's sweep did not read (round 3, A): a turbofish,
    // a module path, a tuple binding and the later arms of a `match`
    for (file, template) in [
        ("api_checks.rs", "assets/summary"),
        (
            "api_checks.rs",
            "assets/identities/dotbit/items/{account_id}",
        ),
        ("entity_history.rs", "tokens"),
        ("entity_history.rs", "verify/entity-statistics"),
        ("api_checks.rs", "addresses/prefix/{}/transactions"),
    ] {
        assert!(
            paths
                .iter()
                .any(|(swept, _, path)| *swept == file && path == template),
            "{file}: {template} is swept: {paths:#?}"
        );
    }
    // the tuple-bound `match` (`let (path, entity) = match …`): its one call
    // site resolves to both arms' paths. `addresses/{}/transactions` alone
    // proves nothing (another call asks it too, round 4); this pair is that
    // site's only
    let tuple_arms = [
        "addresses/{}/transactions".to_string(),
        "addresses/prefix/{}/transactions".to_string(),
    ];
    assert_eq!(
        sites
            .iter()
            .filter(|(file, site)| *file == "api_checks.rs" && *site == tuple_arms)
            .count(),
        1,
        "{sites:#?}"
    );
    let app = create_router(test_config(test_store())).await;
    let filled = |template: &str| {
        let mut path = String::new();
        let mut rest = template;
        while let Some(open) = rest.find('{') {
            let close = open + rest[open..].find('}').unwrap();
            path.push_str(&rest[..open]);
            path.push_str(&format!("0x{}", "00".repeat(32)));
            rest = &rest[close + 1..];
        }
        path.push_str(rest);
        path
    };
    let mut unmounted = Vec::new();
    for (file, method, template) in &paths {
        let uri = format!("/api/v1/{}", filled(template));
        let request = Request::builder()
            .method(*method)
            .uri(&uri)
            .header("content-type", "application/json")
            .body(if *method == "POST" {
                Body::from("{}")
            } else {
                Body::empty()
            })
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        if status == StatusCode::METHOD_NOT_ALLOWED
            || (status == StatusCode::NOT_FOUND && body.is_empty())
        {
            unmounted.push(format!("{file}: {method} {template} ({status})"));
        }
    }
    assert!(
        unmounted.is_empty(),
        "paths no route answers: {unmounted:#?}"
    );
    // the helpers' own calls on the path their callers pass (each caller's
    // path is swept above): `all_cursor_pages`'s pages, the chart helpers'
    assert_eq!(
        unresolved,
        [
            "api_checks.rs: api_get(ctx, &path",
            "explorer.rs: api_get(ctx, chart_path",
            "explorer.rs: api_get(ctx, chart_path",
            "explorer.rs: api_get(ctx, chart_path",
        ],
        "calls whose path the sweep cannot read"
    );
}
