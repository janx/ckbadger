use crate::common::*;
use ckbadger_common::TokenBalance;

#[tokio::test]
async fn test_tokens_list_empty_db() {
    let store = test_store();
    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/tokens")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_tokens_list_includes_maximum_supply_status() {
    let store = test_store();

    let mut xudt_plain_args = vec![0x11; 32];
    xudt_plain_args.extend_from_slice(&0u32.to_le_bytes());
    let mut xudt_ext_args = vec![0x22; 32];
    xudt_ext_args.extend_from_slice(&1u32.to_le_bytes());

    let fixtures = vec![
        (
            vec![0x01; 32],
            TokenInfo {
                type_code_hash: vec![0xA1; 32],
                hash_type: 1,
                type_args: xudt_plain_args.clone(),
                standard: "xudt".to_string(),
                name: Some("Limited XUDT".to_string()),
                symbol: Some("CAP".to_string()),
                decimals: Some(8),
                max_supply: Some(1000),
                first_seen_block: 0,
                icon_url: None,
                description: None,
                transfers_count: 0,
                metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
                chain_metadata: None,
            },
        ),
        (
            vec![0x02; 32],
            TokenInfo {
                type_code_hash: vec![0xA2; 32],
                hash_type: 1,
                type_args: xudt_plain_args,
                standard: "xudt".to_string(),
                name: Some("Plain XUDT".to_string()),
                symbol: Some("PX".to_string()),
                decimals: Some(8),
                max_supply: None,
                first_seen_block: 0,
                icon_url: None,
                description: None,
                transfers_count: 0,
                metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
                chain_metadata: None,
            },
        ),
        (
            vec![0x03; 32],
            TokenInfo {
                type_code_hash: vec![0xA3; 32],
                hash_type: 1,
                type_args: xudt_ext_args,
                standard: "xudt".to_string(),
                name: Some("Extended XUDT".to_string()),
                symbol: Some("EX".to_string()),
                decimals: Some(8),
                max_supply: None,
                first_seen_block: 0,
                icon_url: None,
                description: None,
                transfers_count: 0,
                metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
                chain_metadata: None,
            },
        ),
        (
            vec![0x04; 32],
            TokenInfo {
                type_code_hash: vec![0xA4; 32],
                hash_type: 1,
                type_args: vec![0x44; 20],
                standard: "sudt".to_string(),
                name: Some("Plain SUDT".to_string()),
                symbol: Some("SD".to_string()),
                decimals: Some(8),
                max_supply: None,
                first_seen_block: 0,
                icon_url: None,
                description: None,
                transfers_count: 0,
                metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
                chain_metadata: None,
            },
        ),
    ];

    for (type_hash, info) in fixtures {
        put_token_as_indexed(&store, &type_hash, &info).unwrap();
    }

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/tokens?limit=20")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let rows = json["data"].as_array().unwrap();

    let cap = rows
        .iter()
        .find(|row| row["symbol"] == "CAP")
        .expect("CAP token should exist");
    assert_eq!(cap["maximumSupply"], "1000");
    assert_eq!(cap["maximumSupplyStatus"], "limited");

    let px = rows
        .iter()
        .find(|row| row["symbol"] == "PX")
        .expect("PX token should exist");
    assert_eq!(px["maximumSupply"], serde_json::Value::Null);
    assert_eq!(px["maximumSupplyStatus"], "unlimited");

    let ex = rows
        .iter()
        .find(|row| row["symbol"] == "EX")
        .expect("EX token should exist");
    assert_eq!(ex["maximumSupply"], serde_json::Value::Null);
    assert_eq!(ex["maximumSupplyStatus"], "unknown");

    let sd = rows
        .iter()
        .find(|row| row["symbol"] == "SD")
        .expect("SD token should exist");
    assert_eq!(sd["maximumSupply"], serde_json::Value::Null);
    assert_eq!(sd["maximumSupplyStatus"], "unlimited");
}

#[tokio::test]
async fn test_get_token_includes_maximum_supply() {
    let store = test_store();
    let type_hash = vec![0x77; 32];
    let type_hash_hex = format!("0x{}", hex::encode(&type_hash));
    let holder_lock = [0x11; 32];

    put_token_as_indexed(
        &store,
        &type_hash,
        &TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 1,
            type_args: vec![0x66; 20],
            standard: "xudt".to_string(),
            name: Some("Cap Token".to_string()),
            symbol: Some("CAP".to_string()),
            decimals: Some(8),
            max_supply: Some(100_000_000_000),
            first_seen_block: 0,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        },
    )
    .unwrap();

    let mut batch = StoreBatch::new(&store);
    batch.put_token_holder(&type_hash, &holder_lock, 500_00000000);
    batch.put_token_holder_by_balance(&type_hash, &holder_lock, 500_00000000);
    batch.put_addr_token_by_balance(&holder_lock, &type_hash, 500_00000000);
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!("/api/v1/tokens/{}", type_hash_hex))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["totalSupply"], "50000000000");
    assert_eq!(json["totalCommonKnowledgeSize"], serde_json::Value::Null);
    assert_eq!(json["maximumSupply"], "100000000000");
    assert_eq!(json["maximumSupplyStatus"], "limited");
}

#[tokio::test]
async fn test_get_token_supply_exceeding_u128_serializes_as_decimal_string() {
    // Per-cell UDT amounts are u128, while the exact sum across live holders can exceed
    // u128 and must still serialize through the API's decimal-string contract.
    let store = test_store();
    let type_hash = vec![0x7c; 32];
    let type_hash_hex = format!("0x{}", hex::encode(&type_hash));
    let holder_a = [0x13; 32];
    let holder_b = [0x14; 32];

    let amount = 200u128 << 120;
    // u128::MAX == 340282366920938463463374607431768211455.
    let huge_max_supply: u128 = u128::MAX;

    put_token_as_indexed(
        &store,
        &type_hash,
        &TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 1,
            type_args: vec![0x66; 20],
            standard: "xudt".to_string(),
            name: Some("Huge Supply".to_string()),
            symbol: Some("HUGE".to_string()),
            decimals: Some(8),
            max_supply: Some(huge_max_supply),
            first_seen_block: 0,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        },
    )
    .unwrap();

    let mut batch = StoreBatch::new(&store);
    batch.put_token_holder(&type_hash, &holder_a, amount);
    batch.put_token_holder(&type_hash, &holder_b, amount);
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!("/api/v1/tokens/{}", type_hash_hex))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        json["totalSupply"],
        "531691198313966349161522824112137830400"
    );
    assert_eq!(
        json["maximumSupply"],
        "340282366920938463463374607431768211455"
    );
    assert_eq!(json["maximumSupply"], huge_max_supply.to_string());
    assert_eq!(json["maximumSupplyStatus"], "limited");
}

#[tokio::test]
async fn test_get_token_returns_store_backed_detail_when_filtered_from_warmup_cache() {
    let store = test_store();
    let type_hash = vec![0x78; 32];
    let type_hash_hex = format!("0x{}", hex::encode(&type_hash));
    let holder_lock = [0x12; 32];

    put_token_as_indexed(
        &store,
        &type_hash,
        &TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 1,
            type_args: vec![0x66; 20],
            standard: "xudt".to_string(),
            name: None,
            symbol: None,
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 0,
            icon_url: None,
            description: Some("Store-backed token detail".to_string()),
            transfers_count: 0,
            // re-pinned on purpose (resync fix round 3, item 3): decimals alone are no label's (a
            // label states a name, a symbol and decimals); the chain's, partly named
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Chain),
            chain_metadata: None,
        },
    )
    .unwrap();

    let mut batch = StoreBatch::new(&store);
    batch.put_token_holder(&type_hash, &holder_lock, 500_00000000);
    batch.put_token_holder_by_balance(&type_hash, &holder_lock, 500_00000000);
    batch.put_addr_token_by_balance(&holder_lock, &type_hash, 500_00000000);
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!("/api/v1/tokens/{}", type_hash_hex))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["typeScriptHash"], type_hash_hex);
    assert!(json["name"].is_null());
    assert!(json["symbol"].is_null());
    assert_eq!(json["description"], "Store-backed token detail");
    assert_eq!(json["totalSupply"], "50000000000");
}

#[tokio::test]
async fn test_get_token_derives_stats_from_holder_and_stats_cfs_when_token_row_is_placeholder() {
    let store = test_store();
    let type_hash = vec![0x7b; 32];
    let type_hash_hex = format!("0x{}", hex::encode(&type_hash));

    // Re-pinned in resync fix round 2, B (tests NOTE-8): the row is the
    // chain's (no name: no Unique Cell bound) and the label lives in
    // `token_labels`, joined when the token is read. It was a hand-made row
    // label import wrote with the label's fields, which layout 8 never stores.
    put_token_as_indexed(
        &store,
        &type_hash,
        &TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 2,
            type_args: vec![0x66; 32],
            standard: "xudt".to_string(),
            name: None,
            symbol: None,
            decimals: None,
            max_supply: None,
            first_seen_block: 10,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: None,
            chain_metadata: None,
        },
    )
    .unwrap();
    store
        .put_token_label_direct(
            &type_hash,
            &ckbadger_store::types::TokenLabel {
                name: "Placeholder Label".to_string(),
                symbol: "PLH".to_string(),
                decimals: 8,
                icon_url: Some("logo.png".to_string()),
                description: Some("label metadata only".to_string()),
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(&store);
    batch.put_token_holder(&type_hash, &[0x01; 32], 200);
    batch.put_token_holder(&type_hash, &[0x02; 32], 100);
    batch.put_token_holder_by_balance(&type_hash, &[0x01; 32], 200);
    batch.put_token_holder_by_balance(&type_hash, &[0x02; 32], 100);
    batch.put_addr_token_by_balance(&[0x01; 32], &type_hash, 200);
    batch.put_addr_token_by_balance(&[0x02; 32], &type_hash, 100);
    batch.put_token_transfers_count(&type_hash, 7);
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let detail_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/tokens/{type_hash_hex}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(detail_response.status(), StatusCode::OK);
    let detail_body = detail_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let detail_json: serde_json::Value = serde_json::from_slice(&detail_body).unwrap();
    assert_eq!(detail_json["name"], "Placeholder Label");
    assert_eq!(detail_json["totalSupply"], "300");
    assert_eq!(detail_json["holdersCount"], 2);
    assert_eq!(detail_json["transfersCount"], 7);

    let holders_response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/tokens/{type_hash_hex}/holders?limit=10"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(holders_response.status(), StatusCode::OK);
    let holders_body = holders_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let holders_json: serde_json::Value = serde_json::from_slice(&holders_body).unwrap();
    assert_eq!(holders_json["total"], 2);
    assert_eq!(holders_json["data"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn test_get_token_holders_preserves_equal_balance_pagination() {
    let store = test_store();
    let type_hash = vec![0x79; 32];
    put_token_as_indexed(
        &store,
        &type_hash,
        &TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 1,
            type_args: vec![0x66; 20],
            standard: "xudt".to_string(),
            name: Some("Paged Holders".to_string()),
            symbol: Some("PH".to_string()),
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

    let mut batch = StoreBatch::new(&store);
    batch.put_token_holder(&type_hash, &[0x01; 32], 100);
    batch.put_token_holder(&type_hash, &[0x02; 32], 100);
    batch.put_token_holder(&type_hash, &[0x03; 32], 50);
    batch.put_token_holder_by_balance(&type_hash, &[0x01; 32], 100);
    batch.put_token_holder_by_balance(&type_hash, &[0x02; 32], 100);
    batch.put_token_holder_by_balance(&type_hash, &[0x03; 32], 50);
    batch.put_addr_token_by_balance(&[0x01; 32], &type_hash, 100);
    batch.put_addr_token_by_balance(&[0x02; 32], &type_hash, 100);
    batch.put_addr_token_by_balance(&[0x03; 32], &type_hash, 50);
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;
    let type_hash_hex = format!("0x{}", hex::encode(&type_hash));

    let first_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/tokens/{type_hash_hex}/holders?limit=1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first_response.status(), StatusCode::OK);
    let first_body = first_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let first_json: serde_json::Value = serde_json::from_slice(&first_body).unwrap();
    let next_cursor = first_json["nextCursor"]
        .as_str()
        .expect("first page should have next cursor")
        .to_string();
    assert_eq!(
        first_json["data"][0]["lockScriptHash"],
        format!("0x{}", "01".repeat(32))
    );

    let second_response = app
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/tokens/{type_hash_hex}/holders?limit=1&cursor={next_cursor}"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second_response.status(), StatusCode::OK);
    let second_body = second_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let second_json: serde_json::Value = serde_json::from_slice(&second_body).unwrap();
    assert_eq!(
        second_json["data"][0]["lockScriptHash"],
        format!("0x{}", "02".repeat(32))
    );
}

#[tokio::test]
async fn test_get_token_holders_paginates_balance_above_u128() {
    let store = test_store();
    let type_hash = vec![0x7d; 32];
    put_token_as_indexed(
        &store,
        &type_hash,
        &TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 1,
            type_args: vec![0x66; 20],
            standard: "sudt".to_string(),
            name: Some("Wide Holder".to_string()),
            symbol: Some("WIDE".to_string()),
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

    let amount = TokenBalance::from(200u128 << 120);
    let above_u128 = amount.checked_add(&amount).unwrap();
    let at_u128_max = TokenBalance::from(u128::MAX);
    let lock_high = [0x01; 32];
    let lock_next = [0x02; 32];
    let mut batch = StoreBatch::new(&store);
    batch.put_token_holder(&type_hash, &lock_high, &above_u128);
    batch.put_token_holder(&type_hash, &lock_next, &at_u128_max);
    batch.put_token_holder_by_balance(&type_hash, &lock_high, &above_u128);
    batch.put_token_holder_by_balance(&type_hash, &lock_next, &at_u128_max);
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;
    let type_hash_hex = format!("0x{}", hex::encode(&type_hash));
    let first_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/tokens/{type_hash_hex}/holders?limit=1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first_response.status(), StatusCode::OK);
    let first_body = first_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let first_json: serde_json::Value = serde_json::from_slice(&first_body).unwrap();
    assert_eq!(
        first_json["data"][0]["balance"],
        "531691198313966349161522824112137830400"
    );
    let next_cursor = first_json["nextCursor"].as_str().unwrap();
    assert!(next_cursor.starts_with("531691198313966349161522824112137830400:"));

    let second_response = app
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/tokens/{type_hash_hex}/holders?limit=1&cursor={next_cursor}"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second_response.status(), StatusCode::OK);
    let second_body = second_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let second_json: serde_json::Value = serde_json::from_slice(&second_body).unwrap();
    assert_eq!(second_json["data"][0]["balance"], u128::MAX.to_string());
}

#[tokio::test]
async fn test_get_address_tokens_uses_store_backed_pagination_without_warmup_cache() {
    let store = test_store();
    let lock_hash = vec![0x88; 32];
    let token_a = vec![0x81; 32];
    let token_b = vec![0x82; 32];

    put_token_as_indexed(
        &store,
        &token_a,
        &TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 1,
            type_args: vec![0x66; 20],
            standard: "xudt".to_string(),
            name: Some("Alpha".to_string()),
            symbol: Some("ALP".to_string()),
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
        &token_b,
        &TokenInfo {
            type_code_hash: vec![0x56; 32],
            hash_type: 1,
            type_args: vec![0x67; 20],
            standard: "sudt".to_string(),
            name: Some("Beta".to_string()),
            symbol: Some("BET".to_string()),
            decimals: Some(4),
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

    let mut batch = StoreBatch::new(&store);
    batch.put_token_holder(&token_a, &lock_hash, 200);
    batch.put_token_holder(&token_b, &lock_hash, 100);
    batch.put_token_holder_by_balance(&token_a, &lock_hash, 200);
    batch.put_token_holder_by_balance(&token_b, &lock_hash, 100);
    batch.put_addr_token_by_balance(&lock_hash, &token_a, 200);
    batch.put_addr_token_by_balance(&lock_hash, &token_b, 100);
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;
    let lock_hash_hex = format!("0x{}", hex::encode(&lock_hash));

    let first_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/addresses/{lock_hash_hex}/tokens?limit=1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first_response.status(), StatusCode::OK);
    let first_body = first_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let first_json: serde_json::Value = serde_json::from_slice(&first_body).unwrap();
    assert_eq!(
        first_json["data"][0]["typeScriptHash"],
        format!("0x{}", hex::encode(&token_a))
    );
    let next_cursor = first_json["nextCursor"]
        .as_str()
        .expect("first page should have next cursor")
        .to_string();

    let second_response = app
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/addresses/{lock_hash_hex}/tokens?limit=1&cursor={next_cursor}"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second_response.status(), StatusCode::OK);
    let second_body = second_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let second_json: serde_json::Value = serde_json::from_slice(&second_body).unwrap();
    assert_eq!(
        second_json["data"][0]["typeScriptHash"],
        format!("0x{}", hex::encode(&token_b))
    );
}

#[tokio::test]
async fn test_get_token_maximum_supply_status_without_cap() {
    let store = test_store();

    let sudt_hash = vec![0x71; 32];
    put_token_as_indexed(
        &store,
        &sudt_hash,
        &TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 1,
            type_args: vec![0x66; 20],
            standard: "sudt".to_string(),
            name: Some("Plain sUDT".to_string()),
            symbol: Some("SUDT".to_string()),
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

    let xudt_hash = vec![0x72; 32];
    let mut xudt_type_args_with_extension = vec![0xAA; 32];
    xudt_type_args_with_extension.extend_from_slice(&1u32.to_le_bytes());
    put_token_as_indexed(
        &store,
        &xudt_hash,
        &TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 1,
            type_args: xudt_type_args_with_extension,
            standard: "xudt".to_string(),
            name: Some("Extensible Token".to_string()),
            symbol: Some("XUDT".to_string()),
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

    let xudt_plain_hash = vec![0x73; 32];
    let mut xudt_plain_type_args = vec![0xBB; 32];
    xudt_plain_type_args.extend_from_slice(&0u32.to_le_bytes());
    put_token_as_indexed(
        &store,
        &xudt_plain_hash,
        &TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 1,
            type_args: xudt_plain_type_args,
            standard: "xudt".to_string(),
            name: Some("Plain XUDT".to_string()),
            symbol: Some("PXUDT".to_string()),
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

    let config = test_config(store);
    let app = create_router(config).await;

    let sudt_request = Request::builder()
        .uri(format!("/api/v1/tokens/0x{}", hex::encode(&sudt_hash)))
        .body(Body::empty())
        .unwrap();
    let sudt_response = app.clone().oneshot(sudt_request).await.unwrap();
    assert_eq!(sudt_response.status(), StatusCode::OK);
    let sudt_body = sudt_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let sudt_json: serde_json::Value = serde_json::from_slice(&sudt_body).unwrap();
    assert_eq!(sudt_json["maximumSupply"], serde_json::Value::Null);
    assert_eq!(sudt_json["maximumSupplyStatus"], "unlimited");

    let xudt_request = Request::builder()
        .uri(format!("/api/v1/tokens/0x{}", hex::encode(&xudt_hash)))
        .body(Body::empty())
        .unwrap();
    let xudt_response = app.clone().oneshot(xudt_request).await.unwrap();
    assert_eq!(xudt_response.status(), StatusCode::OK);
    let xudt_body = xudt_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let xudt_json: serde_json::Value = serde_json::from_slice(&xudt_body).unwrap();
    assert_eq!(xudt_json["maximumSupply"], serde_json::Value::Null);
    assert_eq!(xudt_json["maximumSupplyStatus"], "unknown");

    let xudt_plain_request = Request::builder()
        .uri(format!(
            "/api/v1/tokens/0x{}",
            hex::encode(&xudt_plain_hash)
        ))
        .body(Body::empty())
        .unwrap();
    let xudt_plain_response = app.oneshot(xudt_plain_request).await.unwrap();
    assert_eq!(xudt_plain_response.status(), StatusCode::OK);
    let xudt_plain_body = xudt_plain_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let xudt_plain_json: serde_json::Value = serde_json::from_slice(&xudt_plain_body).unwrap();
    assert_eq!(xudt_plain_json["maximumSupply"], serde_json::Value::Null);
    assert_eq!(xudt_plain_json["maximumSupplyStatus"], "unlimited");
}

#[tokio::test]
async fn test_token_capacity_chart_returns_cumulative_series() {
    let store = test_store();
    let type_hash = vec![0x44; 32];
    let type_hash_hex = format!("0x{}", hex::encode(&type_hash));

    put_token_as_indexed(
        &store,
        &type_hash,
        &TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 1,
            type_args: vec![0x66; 20],
            standard: "xudt".to_string(),
            name: Some("Test Token".to_string()),
            symbol: Some("TEST".to_string()),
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
    store
        .put_token_daily_delta(
            &type_hash,
            20240115,
            &TokenDailyDelta {
                owned_capacity_delta: 100,
                owned_knowledge_delta: 60,
                tx_count: 1,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_token_daily_delta(
            &type_hash,
            20240117,
            &TokenDailyDelta {
                owned_capacity_delta: -20,
                owned_knowledge_delta: -10,
                tx_count: 1,
                ..Default::default()
            },
        )
        .unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!(
            "/api/v1/tokens/{}/charts/capacity-history",
            type_hash_hex
        ))
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();
    assert_eq!(json["title"], "TEST Capacity History");
    assert_eq!(data.len(), 3);
    assert_eq!(data[0]["date"], "2024-01-15");
    // lane exactness, part B (the third read's S4): one name for a held point's parts on every
    // route, the cell versions' and the token history's: occupiedCapacity and freeCapacity (the
    // capacity histories sent used and unused), drawn as "Occupied" and "Free"
    let series: Vec<(&str, &str)> = json["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["key"].as_str().unwrap(), s["label"].as_str().unwrap()))
        .collect();
    assert_eq!(
        series,
        [("occupiedCapacity", "Occupied"), ("freeCapacity", "Free")],
        "{json}"
    );
    assert_eq!(data[0]["values"]["occupiedCapacity"], "60");
    assert_eq!(data[0]["values"]["freeCapacity"], "40");
    assert_eq!(data[1]["date"], "2024-01-16");
    assert_eq!(data[1]["values"]["occupiedCapacity"], "60");
    assert_eq!(data[1]["values"]["freeCapacity"], "40");
    assert_eq!(data[2]["date"], "2024-01-17");
    assert_eq!(data[2]["values"]["occupiedCapacity"], "50");
    assert_eq!(data[2]["values"]["freeCapacity"], "30");
    // lane exactness, part A2 (the routes review's N6): the token's history states the whole its cells hold, as
    // the other four histories do: 100 − 20 CKB
    assert_eq!(data[2]["values"]["capacity"], "80", "{json}");

    let request = Request::builder()
        .uri(format!(
            "/api/v1/tokens/{}/charts/capacity-history?from=2024-01-16&to=2024-01-16",
            type_hash_hex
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
}

#[tokio::test]
async fn test_token_capacity_chart_reads_daily_deltas_from_derived_store() {
    let core_store = test_store();
    let append_only_store = test_append_only_store();
    let type_hash = vec![0x64; 32];
    let type_hash_hex = format!("0x{}", hex::encode(&type_hash));

    put_token_as_indexed(
        &core_store,
        &type_hash,
        &TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 1,
            type_args: vec![0x66; 20],
            standard: "xudt".to_string(),
            name: Some("Derived Delta Token".to_string()),
            symbol: Some("DDT".to_string()),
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

    core_store
        .put_token_daily_delta(
            &type_hash,
            20240115,
            &TokenDailyDelta {
                owned_capacity_delta: 100,
                owned_knowledge_delta: 60,
                tx_count: 1,
                ..Default::default()
            },
        )
        .unwrap();

    let config = test_config_with_append_only(core_store, append_only_store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!(
            "/api/v1/tokens/{}/charts/capacity-history",
            type_hash_hex
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["date"], "2024-01-15");
    assert_eq!(data[0]["values"]["occupiedCapacity"], "60");
    assert_eq!(data[0]["values"]["freeCapacity"], "40");
}

#[tokio::test]
async fn test_token_capacity_chart_rejects_invalid_date_range() {
    let store = test_store();
    let type_hash = vec![0x45; 32];
    let type_hash_hex = format!("0x{}", hex::encode(&type_hash));

    put_token_as_indexed(
        &store,
        &type_hash,
        &TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 1,
            type_args: vec![0x66; 20],
            standard: "xudt".to_string(),
            name: Some("Test Token".to_string()),
            symbol: Some("TEST".to_string()),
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

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!(
            "/api/v1/tokens/{}/charts/capacity-history?from=2024-01-31&to=2024-01-01",
            type_hash_hex
        ))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

// ---------------------------------------------------------------------------
// B5: unknown decimals must surface as null — never a fabricated 0.
// A token with no TOML label and no on-chain info cell (e.g. USDI) has
// `decimals: None` in the store; flattening it to 0 makes amounts
// indistinguishable from a genuine 0-decimals token.
// ---------------------------------------------------------------------------

fn placeholder_token_without_metadata() -> TokenInfo {
    TokenInfo {
        type_code_hash: vec![0x55; 32],
        hash_type: 1,
        type_args: vec![0x66; 32],
        standard: "xudt".to_string(),
        name: None,
        symbol: None,
        decimals: None,
        max_supply: None,
        first_seen_block: 0,
        icon_url: None,
        description: None,
        transfers_count: 0,
        metadata_source: None,
        chain_metadata: None,
    }
}

#[tokio::test]
async fn test_get_token_unknown_decimals_serialize_as_null() {
    let store = test_store();
    let type_hash = vec![0x5D; 32];
    put_token_as_indexed(&store, &type_hash, &placeholder_token_without_metadata()).unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!("/api/v1/tokens/0x{}", hex::encode(&type_hash)))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        json["decimals"],
        serde_json::Value::Null,
        "unknown decimals must be null, got {}",
        json["decimals"]
    );
}

#[tokio::test]
async fn test_get_address_tokens_unknown_decimals_serialize_as_null() {
    let store = test_store();
    let lock_hash = vec![0x89; 32];
    let type_hash = vec![0x8A; 32];
    put_token_as_indexed(&store, &type_hash, &placeholder_token_without_metadata()).unwrap();

    let mut batch = StoreBatch::new(&store);
    batch.put_token_holder(&type_hash, &lock_hash, 500);
    batch.put_token_holder_by_balance(&type_hash, &lock_hash, 500);
    batch.put_addr_token_by_balance(&lock_hash, &type_hash, 500);
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!(
            "/api/v1/addresses/0x{}/tokens",
            hex::encode(&lock_hash)
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        json["data"][0]["typeScriptHash"],
        format!("0x{}", hex::encode(&type_hash))
    );
    assert_eq!(
        json["data"][0]["decimals"],
        serde_json::Value::Null,
        "unknown decimals must be null, got {}",
        json["data"][0]["decimals"]
    );
}

// ---------------------------------------------------------------------------
// B10: /tokens/{h}/transfers (and the activity detail rows) must resolve
// from/to lock hashes to addresses via CF_LOCK_SCRIPTS when the script is
// known, and keep null (never guess) when it is not.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_token_transfers_and_activities_resolve_addresses_from_lock_scripts() {
    let store = test_store();
    let type_hash = vec![0x7A; 32];
    let mut token = placeholder_token_without_metadata();
    token.transfers_count = 1;
    put_token_as_indexed(&store, &type_hash, &token).unwrap();

    let secp_code_hash =
        hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8").unwrap();
    let to_lock_args = vec![0x11; 20];
    let to_lock_hash = vec![0xB1; 32];
    // The sender's lock script is NOT in CF_LOCK_SCRIPTS: address must stay null.
    let from_lock_hash = vec![0xA1; 32];

    let mut batch = StoreBatch::new(&store);
    batch.put_lock_script(
        &to_lock_hash,
        &ckbadger_store::types::LockScriptEntry {
            code_hash: secp_code_hash.clone(),
            hash_type: 1,
            args: to_lock_args.clone(),
        },
    );
    batch.put_tx_hash_map(&[0xCC; 32], 100, 3);
    batch.put_token_transfer(
        &type_hash,
        100,
        0,
        &ckbadger_store::types::TokenTransferRecord {
            tx_hash: vec![0xCC; 32],
            block_number: 100,
            from_lock_hash: Some(from_lock_hash.clone()),
            to_lock_hash: to_lock_hash.clone(),
            amount: 5.into(),
            is_mint: false,
            is_burn: false,
            timestamp: 1_700_000_000_000,
        },
    );
    batch.commit().unwrap();

    let expected_to_address =
        ckbadger_common::script_to_address(&secp_code_hash, 1, &to_lock_args, "mainnet").unwrap();

    let config = test_config(store);
    let app = create_router(config).await;
    let type_hash_hex = format!("0x{}", hex::encode(&type_hash));

    // /transfers
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/tokens/{type_hash_hex}/transfers"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let row = &json["data"][0];
    assert_eq!(
        row["toAddress"],
        serde_json::Value::String(expected_to_address.clone()),
        "resolvable lock hash must produce an address, got {}",
        row["toAddress"]
    );
    assert_eq!(
        row["fromAddress"],
        serde_json::Value::Null,
        "unresolvable lock hash must stay null, got {}",
        row["fromAddress"]
    );

    // /activities embeds the same transfer rows
    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/tokens/{type_hash_hex}/activities"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let transfer = &json["data"][0]["transfers"][0];
    assert_eq!(
        transfer["toAddress"],
        serde_json::Value::String(expected_to_address),
        "activity transfer toAddress must resolve, got {}",
        transfer["toAddress"]
    );
    assert_eq!(transfer["fromAddress"], serde_json::Value::Null);
}

// ---------------------------------------------------------------------------
// R4-E bug 1: /tokens/{h}/holders must resolve each holder's lock hash to its
// CKB address through the same CF_LOCK_SCRIPTS path the transfer/activity
// handlers already use — the handler used to hardcode `address: None`.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_get_token_holders_resolve_addresses_from_lock_scripts() {
    let store = test_store();
    let type_hash = vec![0x7C; 32];
    put_token_as_indexed(&store, &type_hash, &placeholder_token_without_metadata()).unwrap();

    // Externally verified vector (see crates/api/src/utils/address.rs tests):
    // secp256k1_blake160_sighash_all + hash_type "type" + these args.
    let secp_code_hash =
        hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8").unwrap();
    let known_args = hex::decode("b39bbc0b3673c7d36450bc14cfcdad2d559c6c64").unwrap();
    let known_address = "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqdnnw7qkdnnclfkg59uzn8umtfd2kwxceqxwquc4";
    let known_lock_hash = compute_script_hash(&secp_code_hash, 1, &known_args);
    // Second holder has no CF_LOCK_SCRIPTS row: its address must stay null, never guessed.
    let unknown_lock_hash = vec![0xE7; 32];

    let mut batch = StoreBatch::new(&store);
    batch.put_lock_script(
        &known_lock_hash,
        &ckbadger_store::types::LockScriptEntry {
            code_hash: secp_code_hash.clone(),
            hash_type: 1,
            args: known_args.clone(),
        },
    );
    batch.put_token_holder(&type_hash, &known_lock_hash, 900);
    batch.put_token_holder(&type_hash, &unknown_lock_hash, 100);
    batch.put_token_holder_by_balance(&type_hash, &known_lock_hash, 900);
    batch.put_token_holder_by_balance(&type_hash, &unknown_lock_hash, 100);
    batch.put_addr_token_by_balance(&known_lock_hash, &type_hash, 900);
    batch.put_addr_token_by_balance(&unknown_lock_hash, &type_hash, 100);
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;
    let type_hash_hex = format!("0x{}", hex::encode(&type_hash));

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/tokens/{type_hash_hex}/holders?limit=10"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(json["total"], 2);
    assert_eq!(
        json["data"][0]["lockScriptHash"],
        format!("0x{}", hex::encode(&known_lock_hash))
    );
    assert_eq!(
        json["data"][0]["address"],
        serde_json::Value::String(known_address.to_string()),
        "holder address must resolve from CF_LOCK_SCRIPTS, got {}",
        json["data"][0]["address"]
    );
    assert_eq!(json["data"][0]["balance"], "900");
    assert_eq!(
        json["data"][1]["lockScriptHash"],
        format!("0x{}", hex::encode(&unknown_lock_hash))
    );
    assert_eq!(
        json["data"][1]["address"],
        serde_json::Value::Null,
        "unknown lock script must stay null, never guessed"
    );
}

#[tokio::test]
async fn test_get_token_holders_resolve_addresses_per_page_only() {
    // Address resolution must not change cursor/total semantics: page 1 and page 2
    // each carry exactly their own holder's resolved address.
    let store = test_store();
    let type_hash = vec![0x7E; 32];
    put_token_as_indexed(&store, &type_hash, &placeholder_token_without_metadata()).unwrap();

    let secp_code_hash =
        hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8").unwrap();
    let first_args = vec![0x11; 20];
    let second_args = vec![0x22; 20];
    let first_lock_hash = compute_script_hash(&secp_code_hash, 1, &first_args);
    let second_lock_hash = compute_script_hash(&secp_code_hash, 1, &second_args);
    let first_address =
        ckbadger_common::script_to_address(&secp_code_hash, 1, &first_args, "mainnet").unwrap();
    let second_address =
        ckbadger_common::script_to_address(&secp_code_hash, 1, &second_args, "mainnet").unwrap();

    let mut batch = StoreBatch::new(&store);
    for (lock_hash, args, balance) in [
        (&first_lock_hash, &first_args, 200u128),
        (&second_lock_hash, &second_args, 100u128),
    ] {
        batch.put_lock_script(
            lock_hash,
            &ckbadger_store::types::LockScriptEntry {
                code_hash: secp_code_hash.clone(),
                hash_type: 1,
                args: args.clone(),
            },
        );
        batch.put_token_holder(&type_hash, lock_hash, balance);
        batch.put_token_holder_by_balance(&type_hash, lock_hash, balance);
        batch.put_addr_token_by_balance(lock_hash, &type_hash, balance);
    }
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;
    let type_hash_hex = format!("0x{}", hex::encode(&type_hash));

    let (status, first_json) =
        get_json(&app, &format!("/tokens/{type_hash_hex}/holders?limit=1")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first_json["total"], 2);
    assert_eq!(first_json["hasMore"], true);
    assert_eq!(first_json["data"].as_array().unwrap().len(), 1);
    assert_eq!(
        first_json["data"][0]["address"],
        serde_json::Value::String(first_address)
    );
    let next_cursor = first_json["nextCursor"]
        .as_str()
        .expect("first page should have next cursor")
        .to_string();

    let (status, second_json) = get_json(
        &app,
        &format!("/tokens/{type_hash_hex}/holders?limit=1&cursor={next_cursor}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        second_json["data"][0]["address"],
        serde_json::Value::String(second_address)
    );
    assert_eq!(second_json["hasMore"], false);
}

/// Task 5.1 — `/tokens/{hash}` after a REAL shallow fork.
///
/// Every token daily row here is produced by the production
/// `BatchWriter::update_token_daily_deltas_batch` + `EntityStatsOverlay` write
/// path (per-block undo pre-images, one final write per key), and the fork is
/// undone by the production two-phase rollback. Seeding rows with
/// `put_token_daily_delta` cannot pin this: without undo pre-images a rollback
/// that deletes the whole day bucket is indistinguishable from a correct one.
///
/// RED before Task 2.4: `should_delete_stats_for_replay` deleted every
/// `TOKEN_DAILY` row whose `date >= cutoff`, so the endpoint reported
/// `totalCapacity: null` for a token whose pre-fork history was intact.
#[tokio::test]
async fn test_get_token_reports_pre_fork_capacity_after_real_writer_rollback() {
    let store = test_store();
    let type_hash = [0x5au8; 32];
    let type_hash_hex = format!("0x{}", hex::encode(type_hash));

    put_token_as_indexed(
        &store,
        &type_hash,
        &TokenInfo {
            type_code_hash: vec![0xAA; 32],
            hash_type: 1,
            type_args: vec![0x01; 20],
            standard: "xudt".to_string(),
            name: Some("Rollback Token".to_string()),
            symbol: Some("RBK".to_string()),
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 1,
            icon_url: None,
            description: None,
            transfers_count: 3,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        },
    )
    .unwrap();

    let writer = BatchWriter::new(store.clone(), store.clone());

    // Blocks 1..=3 each mint one 100 CKB cell with 61 CKB occupied.
    for block in 1..=3i64 {
        commit_token_daily_blocks(
            &writer,
            &store,
            &[(block, type_hash, 10_000_000_000, 6_100_000_000)],
        );
    }
    let pre_fork = store
        .get_token_daily_delta(&type_hash, WRITER_FIXTURE_DATE)
        .unwrap()
        .expect("three blocks of real writer output");
    assert_eq!(pre_fork.owned_capacity_delta, 30_000_000_000);
    assert_eq!(pre_fork.owned_knowledge_delta, 18_300_000_000);

    // Block 4 is the orphan: same token, same UTC+8 day, different value.
    commit_token_daily_blocks(
        &writer,
        &store,
        &[(4, type_hash, 25_000_000_000, 13_000_000_000)],
    );
    assert_eq!(
        store
            .get_token_daily_delta(&type_hash, WRITER_FIXTURE_DATE)
            .unwrap()
            .unwrap()
            .owned_capacity_delta,
        55_000_000_000
    );

    rollback_entity_stats(&store, 3);

    let config = test_config(store);
    let app = create_router(config).await;

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/tokens/{type_hash_hex}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        json["totalCapacity"], "30000000000",
        "the three surviving blocks' capacity, not the orphan's 55000000000 \
         and not the deleted-bucket null"
    );
    assert_eq!(json["totalCommonKnowledgeSize"], "18300000000");
}

#[tokio::test]
async fn redesign_transfer_sequence_is_distinct_from_transaction_index() {
    let store = test_store();
    let token_hash = [0x7a; 32];
    let tx_hash = [0x77; 32];
    put_token_as_indexed(&store, &token_hash, &placeholder_token_without_metadata()).unwrap();
    let mut batch = StoreBatch::new(&store);
    batch.put_tx_hash_map(&tx_hash, 100, 3);
    batch.put_token_transfer(
        &token_hash,
        100,
        0,
        &ckbadger_store::types::TokenTransferRecord {
            tx_hash: tx_hash.to_vec(),
            block_number: 100,
            from_lock_hash: None,
            to_lock_hash: vec![0x31; 32],
            amount: 5.into(),
            is_mint: true,
            is_burn: false,
            timestamp: 1_700_000_000_000,
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, body) = get_json(
        &app,
        &format!("/tokens/0x{}/activities", hex::encode(token_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"][0]["txIndex"], 3);
    assert_eq!(body["data"][0]["transferSequence"], 0);
}

// ── IV-26: token metadata provenance ────────────────────────────────────

fn provenance_token(
    args_byte: u8,
    name: &str,
    symbol: &str,
    source: ckbadger_store::types::TokenMetadataSource,
    chain: Option<ckbadger_store::types::ChainTokenMetadata>,
) -> TokenInfo {
    TokenInfo {
        type_code_hash: vec![0x50; 32],
        hash_type: 2,
        type_args: vec![args_byte; 32],
        standard: "xudt".to_string(),
        name: Some(name.to_string()),
        symbol: Some(symbol.to_string()),
        decimals: Some(18),
        max_supply: None,
        first_seen_block: 0,
        icon_url: None,
        description: None,
        transfers_count: 0,
        metadata_source: Some(source),
        chain_metadata: chain,
    }
}

fn label_of(name: &str, symbol: &str, decimals: i32) -> ckbadger_store::types::TokenLabel {
    ckbadger_store::types::TokenLabel {
        name: name.to_string(),
        symbol: symbol.to_string(),
        decimals,
        icon_url: None,
        description: None,
    }
}

/// resync fix round 2, B: a token's label is joined when the token is read,
/// never stored in its row. The chain names the token; a label added later
/// names it on the token page and the token list (its source `label`, the
/// chain's values beside it and the conflict), with the stored row untouched;
/// the label removed, the answers are the chain's again.
#[tokio::test]
async fn a_label_names_a_token_when_it_is_read_and_its_removal_gives_the_chains_name_back() {
    use ckbadger_store::types::TokenMetadataSource;
    let store = test_store();
    let token = vec![0xee; 32];
    let row = provenance_token(
        0x30,
        "RGB++ Protocol",
        "RGB++",
        TokenMetadataSource::Chain,
        Some(rgbpp_chain_metadata()),
    );
    put_token_as_indexed(&store, &token, &row).unwrap();
    let answers = |json: &serde_json::Value| {
        (
            json["name"].clone(),
            json["symbol"].clone(),
            json["metadata"]["source"].clone(),
            json["metadata"]["conflict"].clone(),
        )
    };

    let (status, json) = token_detail(store.clone(), &token).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        answers(&json),
        (
            "RGB++ Protocol".into(),
            "RGB++".into(),
            "chain".into(),
            false.into()
        )
    );

    store
        .put_token_label_direct(&token, &label_of("Renamed", "RNM", 18))
        .unwrap();
    let (status, json) = token_detail(store.clone(), &token).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        answers(&json),
        ("Renamed".into(), "RNM".into(), "label".into(), true.into()),
        "{json}"
    );
    assert_eq!(json["metadata"]["chain"]["symbol"], "RGB++", "{json}");
    assert_eq!(
        store.get_token(&token).unwrap().unwrap(),
        row,
        "the stored row is untouched"
    );

    store.delete_token_label_direct(&token).unwrap();
    let (status, json) = token_detail(store, &token).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        answers(&json),
        (
            "RGB++ Protocol".into(),
            "RGB++".into(),
            "chain".into(),
            false.into()
        )
    );
}

/// resync fix round 3, item 4 (the lead's ruling, logic N-1): a label never
/// states a token's standard. The standard is a chain fact, what the pair of
/// the token's type script runs (the chain row's); a label beside a chain row
/// of another standard names the token, and its standard is the chain's, on
/// the token page and in the token list's standard filter.
#[tokio::test]
async fn a_label_never_states_a_tokens_standard() {
    use ckbadger_store::types::TokenMetadataSource;
    let store = test_store();
    let token = vec![0xe1; 32];
    let mut row = provenance_token(0x31, "Chain Name", "CHN", TokenMetadataSource::Chain, None);
    row.standard = "sudt".to_string();
    put_token_as_indexed(&store, &token, &row).unwrap();
    store
        .put_token_label_direct(&token, &label_of("Labelled", "LBL", 8))
        .unwrap();

    let (status, json) = token_detail(store.clone(), &token).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        (json["symbol"].clone(), json["standard"].clone()),
        ("LBL".into(), "sudt".into()),
        "the label names it, the chain says its standard: {json}"
    );

    let app = create_router(test_config(store)).await;
    for (standard, listed) in [("sudt", true), ("xudt", false)] {
        let (status, json) =
            get_json(&app, &format!("/assets?type=token&standard={standard}")).await;
        assert_eq!(status, StatusCode::OK, "{json}");
        let symbols: Vec<&str> = json["data"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|asset| asset["symbol"].as_str())
            .collect();
        assert_eq!(symbols.contains(&"LBL"), listed, "{standard}: {json}");
    }
}

/// resync fix round 4, item 1: a token under a deployment of the registry's
/// compatible list is answered as the chain row says, `xudt_compatible`, on the
/// token page and in the list's filter, and without the canonical xUDT's
/// issuance semantics (its max supply status is unknown, not unlimited).
#[tokio::test]
async fn a_compatible_deployments_token_is_answered_as_its_row_says() {
    use ckbadger_store::types::TokenMetadataSource;
    let store = test_store();
    let token = vec![0xe6; 32];
    let mut row = provenance_token(0x32, "Compat", "CMP", TokenMetadataSource::Chain, None);
    row.standard = "xudt_compatible".to_string();
    store.put_token_direct(&token, &row).unwrap();

    let (status, json) = token_detail(store.clone(), &token).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["standard"], "xudt_compatible", "{json}");
    assert_eq!(json["maximumSupplyStatus"], "unknown", "{json}");

    let app = create_router(test_config(store)).await;
    for (standard, listed) in [("xudt_compatible", true), ("xudt", false)] {
        let (status, json) =
            get_json(&app, &format!("/assets?type=token&standard={standard}")).await;
        assert_eq!(status, StatusCode::OK, "{json}");
        let symbols: Vec<&str> = json["data"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|asset| asset["symbol"].as_str())
            .collect();
        assert_eq!(symbols.contains(&"CMP"), listed, "{standard}: {json}");
    }
}

/// resync fix round 3, item 4: the answer's `conflict` is true exactly when
/// the token's own binding (its Unique Cell) states another name, symbol or
/// decimals than the answer, the label's where it states them: a label that
/// agrees with the binding is no conflict; one that differs in its decimals
/// alone, or its symbol, is; a token with no binding has none to conflict with.
#[tokio::test]
async fn the_conflict_says_exactly_when_a_label_and_the_chains_binding_disagree() {
    use ckbadger_store::types::TokenMetadataSource;
    let store = test_store();
    let cases = [
        (
            0xe2u8,
            Some(rgbpp_chain_metadata()),
            ("RGB++ Protocol", "RGB++", 18),
            false,
        ),
        (
            0xe3,
            Some(rgbpp_chain_metadata()),
            ("RGB++ Protocol", "RGB++", 8),
            true,
        ),
        (
            0xe4,
            Some(rgbpp_chain_metadata()),
            ("RGB++ Protocol", "RGBX", 18),
            true,
        ),
        (0xe5, None, ("Anything", "ANY", 8), false),
    ];
    for (byte, chain, (name, symbol, decimals), _) in &cases {
        let row = provenance_token(
            *byte,
            "RGB++ Protocol",
            "RGB++",
            TokenMetadataSource::Chain,
            chain.clone(),
        );
        put_token_as_indexed(&store, &[*byte; 32], &row).unwrap();
        store
            .put_token_label_direct(&[*byte; 32], &label_of(name, symbol, *decimals))
            .unwrap();
    }
    for (byte, _, _, conflict) in cases {
        let (status, json) = token_detail(store.clone(), &[byte; 32]).await;
        assert_eq!(status, StatusCode::OK, "{json}");
        assert_eq!(
            json["metadata"]["conflict"], conflict,
            "0x{byte:02x}: {json}"
        );
    }
}

/// resync fix round 2, B: a label for a token the chain does not hold names
/// nothing: no token page (the API reads the chain's rows and joins their
/// labels; it never lists a label alone).
#[tokio::test]
async fn a_label_for_a_token_the_chain_does_not_hold_names_nothing() {
    let store = test_store();
    let unheld = vec![0xef; 32];
    store
        .put_token_label_direct(&unheld, &label_of("Unheld", "UNH", 8))
        .unwrap();
    let (status, json) = token_detail(store, &unheld).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
}

fn rgbpp_chain_metadata() -> ckbadger_store::types::ChainTokenMetadata {
    ckbadger_store::types::ChainTokenMetadata {
        name: Some("RGB++ Protocol".to_string()),
        symbol: Some("RGB++".to_string()),
        decimals: 18,
        binding: ckbadger_store::types::OnchainInfoBinding::IssuanceCooccurrence,
    }
}

async fn token_detail(
    store: Arc<CkbadgerStore>,
    type_hash: &[u8],
) -> (StatusCode, serde_json::Value) {
    let app = create_router(test_config(store)).await;
    let request = Request::builder()
        .uri(format!("/api/v1/tokens/0x{}", hex::encode(type_hash)))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap())
}

/// IV-26 (RGB++_Jump): the page shows a curated label's name while the
/// token's own Unique Cell calls itself "RGB++". The detail says where the
/// stored name/symbol/decimals came from, what the chain says, and that the
/// two disagree; the same-symbol warning matches the chain symbol too, so the
/// real RGB++ token and the renamed one warn about each other.
///
/// Re-pinned in resync fix round 2, B: each row is the chain's (the Unique
/// Cell's own name, `Chain`) and each label is in `token_labels`, joined when
/// the token is read; the answers are the ones label import's stored rows
/// gave.
#[tokio::test]
async fn token_detail_reports_label_provenance_and_the_chain_conflict() {
    use ckbadger_store::types::TokenMetadataSource;
    let store = test_store();
    let jump = vec![0xec; 32];
    let rgbpp = vec![0xed; 32];
    put_token_as_indexed(
        &store,
        &jump,
        &provenance_token(
            0x24,
            "RGB++ Protocol",
            "RGB++",
            TokenMetadataSource::Chain,
            Some(rgbpp_chain_metadata()),
        ),
    )
    .unwrap();
    store
        .put_token_label_direct(&jump, &label_of("RGB++_Jump", "RGB++_Jump", 18))
        .unwrap();
    put_token_as_indexed(
        &store,
        &rgbpp,
        &provenance_token(
            0x08,
            "RGB++ Protocol",
            "RGB++",
            TokenMetadataSource::Chain,
            Some(ckbadger_store::types::ChainTokenMetadata {
                decimals: 18,
                ..rgbpp_chain_metadata()
            }),
        ),
    )
    .unwrap();
    store
        .put_token_label_direct(&rgbpp, &label_of("RGB++ Protocol", "RGB++", 18))
        .unwrap();

    let (status, json) = token_detail(store.clone(), &jump).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["metadata"],
        serde_json::json!({
            "name": "RGB++_Jump",
            "symbol": "RGB++_Jump",
            "decimals": 18,
            "source": "label",
            "chain": {"name": "RGB++ Protocol", "symbol": "RGB++", "decimals": 18},
            "conflict": true,
        }),
        "{json}"
    );
    assert_eq!(
        json["sameSymbolTokens"],
        serde_json::json!([{"typeScriptHash": format!("0x{}", hex::encode(&rgbpp)), "holdersCount": 0}]),
        "the renamed token answers to its chain symbol"
    );

    let (status, json) = token_detail(store, &rgbpp).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["metadata"]["source"], "label", "{json}");
    assert_eq!(json["metadata"]["conflict"], false, "{json}");
    assert_eq!(
        json["sameSymbolTokens"],
        serde_json::json!([{"typeScriptHash": format!("0x{}", hex::encode(&jump)), "holdersCount": 0}]),
        "RGB++ warns that another token's Unique Cell also calls itself RGB++"
    );
}

/// A token no label and no Unique Cell named has no provenance: `metadata`
/// is null. A token whose stored fields came from its Unique Cell is
/// chain-sourced and agrees with itself.
#[tokio::test]
async fn token_detail_metadata_is_null_without_a_source_and_chain_when_unlabelled() {
    use ckbadger_store::types::TokenMetadataSource;
    let store = test_store();
    let unnamed = vec![0x5e; 32];
    put_token_as_indexed(&store, &unnamed, &placeholder_token_without_metadata()).unwrap();
    let chained = vec![0x5f; 32];
    put_token_as_indexed(
        &store,
        &chained,
        &provenance_token(
            0x31,
            "RGB++ Protocol",
            "RGB++",
            TokenMetadataSource::Chain,
            Some(rgbpp_chain_metadata()),
        ),
    )
    .unwrap();

    let (status, json) = token_detail(store.clone(), &unnamed).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(json.as_object().unwrap().contains_key("metadata"), "{json}");
    assert_eq!(json["metadata"], serde_json::Value::Null, "{json}");

    let (status, json) = token_detail(store, &chained).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["metadata"]["source"], "chain", "{json}");
    assert_eq!(json["metadata"]["conflict"], false, "{json}");
    assert_eq!(json["metadata"]["chain"]["symbol"], "RGB++", "{json}");
}

/// A stored row with name/symbol/decimals but no source is corrupt: a 500
/// naming the token, never a guessed source.
#[tokio::test]
async fn token_detail_with_fields_but_no_source_is_a_500() {
    let store = test_store();
    let type_hash = vec![0x60; 32];
    let mut row = placeholder_token_without_metadata();
    row.symbol = Some("ORPHAN".to_string());
    put_token_as_indexed(&store, &type_hash, &row).unwrap();

    let (status, json) = token_detail(store, &type_hash).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .contains("no metadata source"),
        "{json}"
    );
}

// ── U-15 / A4b (UI review 2026-11-14): a token party's lock code hash ──────
//
// The token page wrote "Lock kind unavailable" for an issuer, holder or
// supply-event party whose lock the scripts registry does not name: those
// answers carried `lockKind` but not the lock's code hash, so the page had
// nothing to name the lock by. Each now carries `lockCodeHash`, as the
// collection holders do; null only when the lock script is not indexed (and
// then so is the address).

#[tokio::test]
async fn token_issuer_carries_its_lock_code_hash() {
    let store = test_store();
    let named = [0x44u8; 32];
    let unnamed = [0x55u8; 32];
    let not_indexed = [0x66u8; 32];
    seed_named_and_unnamed_locks(&store, &named, &unnamed);
    // Plain xUDT: the 32-byte args are the owner lock hash the script proves.
    for owner in [named, unnamed, not_indexed] {
        let mut token = placeholder_token_without_metadata();
        token.type_args = owner.to_vec();
        put_token_as_indexed(&store, &[owner[0] + 1; 32], &token).unwrap();
    }

    let (status, json) = token_detail(store.clone(), &[0x45; 32]).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["issuer"]["lockHash"],
        format!("0x{}", hex::encode(named))
    );
    assert_eq!(
        json["issuer"]["lockCodeHash"], TEST_SECP_LOCK_CODE_HASH,
        "{json}"
    );
    assert_eq!(json["issuer"]["lockKind"], "SECP256K1/blake160", "{json}");

    let (status, json) = token_detail(store.clone(), &[0x56; 32]).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["issuer"]["lockCodeHash"],
        unregistered_lock_code_hash_hex(),
        "an unregistered lock is named by its code hash: {json}"
    );
    assert!(json["issuer"]["lockKind"].is_null(), "{json}");

    let (status, json) = token_detail(store, &[0x67; 32]).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let issuer = json["issuer"].as_object().unwrap();
    assert!(issuer.contains_key("lockCodeHash"), "{json}");
    assert!(issuer["lockCodeHash"].is_null(), "{json}");
    assert!(issuer["address"].is_null(), "{json}");
    assert!(issuer["lockKind"].is_null(), "{json}");
}

#[tokio::test]
async fn token_holders_carry_each_lock_code_hash() {
    let store = test_store();
    let type_hash = vec![0x7F; 32];
    put_token_as_indexed(&store, &type_hash, &placeholder_token_without_metadata()).unwrap();
    let named = [0x44u8; 32];
    let unnamed = [0x55u8; 32];
    let not_indexed = [0x66u8; 32];
    seed_named_and_unnamed_locks(&store, &named, &unnamed);
    let mut batch = StoreBatch::new(&store);
    for (lock_hash, balance) in [(named, 900u128), (unnamed, 500), (not_indexed, 100)] {
        batch.put_token_holder(&type_hash, &lock_hash, balance);
        batch.put_token_holder_by_balance(&type_hash, &lock_hash, balance);
        batch.put_addr_token_by_balance(&lock_hash, &type_hash, balance);
    }
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(
        &app,
        &format!("/tokens/0x{}/holders?limit=10", hex::encode(&type_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let rows = json["data"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "{json}");
    assert_eq!(
        rows[0]["lockScriptHash"],
        format!("0x{}", hex::encode(named))
    );
    assert_eq!(rows[0]["lockCodeHash"], TEST_SECP_LOCK_CODE_HASH, "{json}");
    assert_eq!(rows[0]["lockKind"], "SECP256K1/blake160", "{json}");
    assert_eq!(
        rows[1]["lockScriptHash"],
        format!("0x{}", hex::encode(unnamed))
    );
    assert_eq!(
        rows[1]["lockCodeHash"],
        unregistered_lock_code_hash_hex(),
        "an unregistered lock is named by its code hash: {json}"
    );
    assert!(rows[1]["lockKind"].is_null(), "{json}");
    assert_eq!(
        rows[2]["lockScriptHash"],
        format!("0x{}", hex::encode(not_indexed))
    );
    let not_indexed_row = rows[2].as_object().unwrap();
    assert!(not_indexed_row.contains_key("lockCodeHash"), "{json}");
    assert!(not_indexed_row["lockCodeHash"].is_null(), "{json}");
    assert!(not_indexed_row["address"].is_null(), "{json}");
}

// ── A party whose lock has 600 bytes of args ────────────────────────────────
//
// Lock args are unbounded on chain, and so is an RFC-0021 full address ("we
// simply remove the length limit"). Such a lock is a valid owner the API names
// by its lock hash, code hash and kind AND by its address, 1,025 characters —
// never a 500 that leaves a token's holder list unreadable past it.
//
// RE-PINNED (A1): these three tests were "... whose lock has no address form"
// and expected a null address, on the sentence "an address stops at bech32m's
// 1023 characters". 1,023 is the `bech32` crate's limit, not the RFC's.

#[tokio::test]
async fn token_holders_page_through_a_holder_whose_lock_has_600_bytes_of_args() {
    let store = test_store();
    let type_hash = vec![0x7D; 32];
    put_token_as_indexed(&store, &type_hash, &placeholder_token_without_metadata()).unwrap();
    let named = [0x44u8; 32];
    let long_args = [0x88u8; 32];
    let unnamed = [0x55u8; 32];
    seed_named_and_unnamed_locks(&store, &named, &unnamed);
    seed_long_args_lock(&store, &long_args);
    let mut batch = StoreBatch::new(&store);
    for (lock_hash, balance) in [(named, 900u128), (long_args, 500), (unnamed, 100)] {
        batch.put_token_holder(&type_hash, &lock_hash, balance);
        batch.put_token_holder_by_balance(&type_hash, &lock_hash, balance);
        batch.put_addr_token_by_balance(&lock_hash, &type_hash, balance);
    }
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let path = format!("/tokens/0x{}/holders?limit=1", hex::encode(&type_hash));

    let (status, first) = get_json(&app, &path).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let cursor = first["nextCursor"].as_str().unwrap().to_string();
    let (status, second) = get_json(&app, &format!("{path}&cursor={cursor}")).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    let holder = &second["data"][0];
    assert_eq!(
        holder["lockScriptHash"],
        format!("0x{}", hex::encode(long_args))
    );
    assert_eq!(holder["address"], LONG_ARGS_LOCK_ADDRESS, "{second}");
    assert_eq!(holder["lockCodeHash"], TEST_SECP_LOCK_CODE_HASH, "{second}");
    assert_eq!(holder["lockKind"], "SECP256K1/blake160", "{second}");
    // The holder after it is reachable.
    let cursor = second["nextCursor"].as_str().unwrap().to_string();
    let (status, third) = get_json(&app, &format!("{path}&cursor={cursor}")).await;
    assert_eq!(status, StatusCode::OK, "{third}");
    assert_eq!(
        third["data"][0]["lockScriptHash"],
        format!("0x{}", hex::encode(unnamed))
    );
}

#[tokio::test]
async fn token_issuer_whose_lock_has_600_bytes_of_args_is_named_by_its_lock_and_address() {
    let store = test_store();
    let owner = [0x88u8; 32];
    seed_long_args_lock(&store, &owner);
    let mut token = placeholder_token_without_metadata();
    token.type_args = owner.to_vec();
    put_token_as_indexed(&store, &[0x89; 32], &token).unwrap();

    let (status, json) = token_detail(store, &[0x89; 32]).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let issuer = &json["issuer"];
    assert_eq!(issuer["lockHash"], format!("0x{}", hex::encode(owner)));
    assert_eq!(issuer["address"], LONG_ARGS_LOCK_ADDRESS, "{json}");
    assert_eq!(issuer["lockCodeHash"], TEST_SECP_LOCK_CODE_HASH, "{json}");
    assert_eq!(issuer["lockKind"], "SECP256K1/blake160", "{json}");
}

/// The token transfers and activities resolve their parties through the same
/// resolver: a lock with 600 bytes of args has its address like any other
/// lock, and a stored script that is not a CKB script (hash_type 9) is not
/// dropped as if it had no address — it is an error naming the lock.
#[tokio::test]
async fn token_transfers_tell_a_lock_with_600_bytes_of_args_from_a_corrupt_one() {
    let transfer_from = |from: [u8; 32]| {
        let store = test_store();
        let type_hash = [0x7B; 32];
        let mut token = placeholder_token_without_metadata();
        token.transfers_count = 1;
        put_token_as_indexed(&store, &type_hash, &token).unwrap();
        seed_long_args_lock(&store, &[0x88; 32]);
        let mut batch = StoreBatch::new(&store);
        batch.put_lock_script(
            &[0x99; 32],
            &ckbadger_store::types::LockScriptEntry {
                code_hash: vec![0x9b; 32],
                hash_type: 9,
                args: vec![0x11; 20],
            },
        );
        batch.put_tx_hash_map(&[0xCC; 32], 100, 3);
        batch.put_token_transfer(
            &type_hash,
            100,
            0,
            &ckbadger_store::types::TokenTransferRecord {
                tx_hash: vec![0xCC; 32],
                block_number: 100,
                from_lock_hash: Some(from.to_vec()),
                to_lock_hash: vec![0xB1; 32],
                amount: 5.into(),
                is_mint: false,
                is_burn: false,
                timestamp: 1_700_000_000_000,
            },
        );
        batch.commit().unwrap();
        (store, format!("0x{}", hex::encode(type_hash)))
    };

    let (store, token) = transfer_from([0x88; 32]);
    let app = create_router(test_config(store)).await;
    for path in ["transfers", "activities"] {
        let (status, json) = get_json(&app, &format!("/tokens/{token}/{path}")).await;
        assert_eq!(status, StatusCode::OK, "{path}: {json}");
        let row = if path == "transfers" {
            &json["data"][0]
        } else {
            &json["data"][0]["transfers"][0]
        };
        assert_eq!(
            row["fromLockHash"],
            format!("0x{}", "88".repeat(32)),
            "{path}: {json}"
        );
        assert_eq!(row["fromAddress"], LONG_ARGS_LOCK_ADDRESS, "{path}: {json}");
    }

    let (store, token) = transfer_from([0x99; 32]);
    let app = create_router(test_config(store)).await;
    for path in ["transfers", "activities"] {
        let (status, json) = get_json(&app, &format!("/tokens/{token}/{path}")).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{path}: {json}");
        let message = json["message"].as_str().unwrap();
        assert!(
            message.contains(&"99".repeat(32)) && message.contains("Unknown hash_type: 9"),
            "{path}: {json}"
        );
    }
}

// ── Lane rd/api-lock-names: a lock is named by its pair ───────────────────
//
// CKB names a script by (code hash, hash type). The default lock is its code
// hash by `type`; the same code hash by `data` is another script. A holder row
// named a lock by the registry's name for its code hash alone, so a lock by
// `data` on the default lock's code hash was called "Default Lock", and the
// row carried no hash type for the page to tell the two apart.

#[tokio::test]
async fn by_pair_token_holders_name_a_lock_by_its_pair() {
    let store = test_store();
    let type_hash = vec![0x7E; 32];
    put_token_as_indexed(&store, &type_hash, &placeholder_token_without_metadata()).unwrap();
    let by_type = [0x44u8; 32];
    let by_data = [0x45u8; 32];
    seed_default_lock_by_type_and_by_data(&store, &by_type, &by_data);
    let mut batch = StoreBatch::new(&store);
    for (lock_hash, balance) in [(by_type, 900u128), (by_data, 500)] {
        batch.put_token_holder(&type_hash, &lock_hash, balance);
        batch.put_token_holder_by_balance(&type_hash, &lock_hash, balance);
        batch.put_addr_token_by_balance(&lock_hash, &type_hash, balance);
    }
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(
        &app,
        &format!("/tokens/0x{}/holders?limit=10", hex::encode(&type_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let rows = json["data"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{json}");
    assert_eq!(
        rows[0]["lockScriptHash"],
        format!("0x{}", hex::encode(by_type))
    );
    assert_eq!(rows[0]["lockKind"], "Default Lock", "{json}");
    assert_eq!(
        rows[1]["lockScriptHash"],
        format!("0x{}", hex::encode(by_data))
    );
    assert_eq!(rows[1]["lockCodeHash"], TEST_SECP_LOCK_CODE_HASH, "{json}");
    assert!(
        rows[1]["lockKind"].is_null(),
        "the default lock's name does not reach the lock by data: {json}"
    );
    assert_eq!(rows[0]["lockHashType"], "type", "{json}");
    assert_eq!(rows[1]["lockHashType"], "data", "{json}");
}

/// Lane rd/api-lock-names (T SHOULD-3): a token's issuer is named by the code
/// its lock pair runs: the default lock by its name; its code hash by `data`
/// (runs no code) by none; the default lock's binary by `data1` by the
/// default lock's name with "data1" beside it, the pair not being the
/// registry's reference.
#[tokio::test]
async fn by_pair_token_issuer_names_its_lock_by_its_pair() {
    let store = test_store();
    let (by_type, by_data, by_binary) = ([0x44u8; 32], [0x45u8; 32], [0x46u8; 32]);
    seed_default_lock_three_pairs(&store, &by_type, &by_data, &by_binary);
    // Plain xUDT: the 32-byte args are the owner lock hash the script proves.
    for owner in [by_type, by_data, by_binary] {
        let mut token = placeholder_token_without_metadata();
        token.type_args = owner.to_vec();
        put_token_as_indexed(&store, &[owner[0] + 0x20; 32], &token).unwrap();
    }
    for (owner, kind, by, hash_type) in [
        (
            by_type,
            serde_json::json!("Default Lock"),
            serde_json::Value::Null,
            "type",
        ),
        (
            by_data,
            serde_json::Value::Null,
            serde_json::Value::Null,
            "data",
        ),
        (
            by_binary,
            serde_json::json!("Default Lock"),
            serde_json::json!("data1"),
            "data1",
        ),
    ] {
        let (status, json) = token_detail(store.clone(), &[owner[0] + 0x20; 32]).await;
        assert_eq!(status, StatusCode::OK, "{json}");
        let issuer = &json["issuer"];
        assert_eq!(
            issuer["lockHash"],
            format!("0x{}", hex::encode(owner)),
            "{json}"
        );
        assert_eq!(issuer["lockHashType"], hash_type, "{json}");
        assert_eq!(issuer["lockKind"], kind, "{json}");
        assert_eq!(issuer["lockKindBy"], by, "{json}");
    }
}

/// lane exactness, part A, A3: a holders page states the rank of its first row (`firstRank`), counted in the
/// request's view; the page computed it from the rows it had read, which is wrong once the list
/// moves between two reads. Holders of 100 (0x01), 100 (0x02) and 50 (0x03): page one is 0x01 at
/// rank 1; a new holder of 500 (0x04) arrives; the next page, after 0x01, starts at 0x02, which is
/// now rank 3 (0x04, 0x01, 0x02), not 2.
#[tokio::test]
async fn token_holders_state_the_rank_of_their_first_row_in_the_view_they_read() {
    let store = test_store();
    let type_hash = vec![0x7a; 32];
    put_token_as_indexed(
        &store,
        &type_hash,
        &TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 1,
            type_args: vec![0x66; 20],
            standard: "xudt".to_string(),
            name: Some("Ranked Holders".to_string()),
            symbol: Some("RH".to_string()),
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
    let hold = |lock: u8, balance: u128| {
        let mut batch = StoreBatch::new(&store);
        batch.put_token_holder(&type_hash, &[lock; 32], balance);
        batch.put_token_holder_by_balance(&type_hash, &[lock; 32], balance);
        batch.put_addr_token_by_balance(&[lock; 32], &type_hash, balance);
        batch.commit().unwrap();
    };
    hold(0x01, 100);
    hold(0x02, 100);
    hold(0x03, 50);
    let app = create_router(test_config(store.clone())).await;
    let path = format!("/tokens/0x{}/holders", hex::encode(&type_hash));
    let (status, first) = get_json(&app, &format!("{path}?limit=1")).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["firstRank"], 1, "{first}");
    let cursor = first["nextCursor"].as_str().unwrap().to_string();
    hold(0x04, 500);
    let (status, second) = get_json(&app, &format!("{path}?limit=1&cursor={cursor}")).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(
        second["data"][0]["lockScriptHash"],
        format!("0x{}", "02".repeat(32))
    );
    assert_eq!(second["firstRank"], 3, "{second}");
}

/// lane exactness, part A, A3: the rank of a deep page is a count of the keys before its cursor, in the request's
/// view: a page after the 10,000th of 12,000 holders (the most holders of a token on the live
/// store, 2026-11-19, was 11,866) starts at rank 10,001. The time the request took is printed for
/// the hand-back's cost (`cargo test … -- --nocapture`); the test pins the figure, not the time.
#[tokio::test]
async fn token_holders_rank_a_deep_page_by_counting_the_keys_before_its_cursor() {
    let store = test_store();
    let type_hash = vec![0x7b; 32];
    put_token_as_indexed(
        &store,
        &type_hash,
        &TokenInfo {
            type_code_hash: vec![0x55; 32],
            hash_type: 1,
            type_args: vec![0x66; 20],
            standard: "xudt".to_string(),
            name: Some("Many Holders".to_string()),
            symbol: Some("MH".to_string()),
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
    let lock = |i: u32| {
        let mut lock = [0u8; 32];
        lock[..4].copy_from_slice(&i.to_be_bytes());
        lock
    };
    let mut batch = StoreBatch::new(&store);
    for i in 0..12_000u32 {
        // balances 12,000 down to 1: holder i is rank i + 1
        let balance = u128::from(12_000 - i);
        batch.put_token_holder(&type_hash, &lock(i), balance);
        batch.put_token_holder_by_balance(&type_hash, &lock(i), balance);
    }
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    // the 10,000th holder (i = 9,999) holds 2,001
    let cursor = format!("2001:{}", hex::encode(lock(9_999)));
    let path = format!(
        "/tokens/0x{}/holders?limit=20&cursor={cursor}",
        hex::encode(&type_hash)
    );
    let started = std::time::Instant::now();
    let (status, page) = get_json(&app, &path).await;
    let elapsed = started.elapsed();
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["firstRank"], 10_001, "{page}");
    assert_eq!(page["data"][0]["balance"], "2000");
    eprintln!("token holders page at rank 10,001 of 12,000: {elapsed:?}");
}

/// resync fix round 3, item 3 (tests SHOULD-2): the API reads a token only through
/// `token_identity`, the one function that joins its label: no source file of the API calls the
/// store's `get_token`, `get_tokens_batch` or `list_tokens` but that module.
#[test]
fn the_api_reads_a_token_only_through_the_one_label_join() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![src];
    let mut bypasses = Vec::new();
    while let Some(path) = files.pop() {
        if path.is_dir() {
            files.extend(
                std::fs::read_dir(&path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
            continue;
        }
        if !matches!(path.extension(), Some(ext) if ext == "rs")
            || path.ends_with("token_identity.rs")
        {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        for (line, text) in source.lines().enumerate() {
            if [".get_token(", ".get_tokens_batch(", ".list_tokens("]
                .iter()
                .any(|call| text.contains(call))
            {
                bypasses.push(format!("{}:{}: {}", path.display(), line + 1, text.trim()));
            }
        }
    }
    assert!(
        bypasses.is_empty(),
        "a token read past the label join: {bypasses:#?}"
    );
}

/// Lane "compatible amount" (4): what the API answers for a token under a
/// deployment of the registry's xUDT-compatible list, RUSD's own pair (the
/// Stable++ asset by type, RUSD's args), on a store the bulk sync writes (the
/// blocks as the node's molecule blocks, through the production facts
/// builder) and the live path then takes over (the startup steps: label
/// import, a new indexer). Genesis funds A; block 1 mints 1000 RUSD units to
/// A; block 2 consumes A's cell into 600 for B and 400 back to A. Real
/// transaction and header hashes; the node database holds the same blocks.
mod compatible_token_chain {
    use crate::common::*;
    use ckbadger_indexer::rpc::{
        BlockResponseWithCycles, BlockView as RpcBlock, CellInput, CellOutput, HeaderView,
        OutPoint, Script, TransactionView,
    };
    use ckbadger_indexer::sync::live_test_support::restart;

    const GENESIS_C: u64 = 3_360_000_000_000_000_000;
    const SECONDARY_EPOCH_REWARD: u64 = 61_369_863_013_698;
    const AR_BASE: u64 = 10_000_000_000_000_000;
    const SECP_CODE_HASH: &str =
        "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";
    /// `CellbaseWitness { lock: secp256k1 / args 0x8211…, message }`.
    const CELLBASE_WITNESS: &str = "0x7a0000000c00000055000000490000001000000030000000310000009bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce801140000008211f1b938a107cd53b6302cc752a6fc3965638d210000000000000020302e3131332e3020283832383731613320323032342d30312d303929";
    const T0: u64 = 1_790_038_800_000;
    const FUND: u64 = 100_000;
    /// RUSD's args on mainnet (`docs/metadata/tokens/rusd.toml`).
    const RUSD_ARGS: &str = "0x360c9d87b2824c357958c23e8878f686001e88e9527a08ea229e7d9ba7fe39a7";
    /// RUSD's type script hash on mainnet, the one the owner's store lacked.
    pub(super) const RUSD_TYPE_HASH: &str =
        "0x71ff665b40ba044b1981ea9a8965189559c8e01e8cdfa34a3cc565e1f870a95c";

    fn hex32(bytes: [u8; 32]) -> String {
        format!("0x{}", hex::encode(bytes))
    }

    fn secp(owner: u8) -> Script {
        Script {
            code_hash: SECP_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: format!("0x{}", hex::encode([owner; 20])),
        }
    }

    pub(super) fn lock_hash(owner: u8) -> String {
        format!(
            "0x{}",
            hex::encode(compute_script_hash(
                &hex::decode(&SECP_CODE_HASH[2..]).unwrap(),
                1,
                &[owner; 20]
            ))
        )
    }

    fn rusd() -> Script {
        Script {
            code_hash: ckbadger_indexer::parser::stablepp::ASSET_CODE_HASH_MAINNET.to_string(),
            hash_type: "type".to_string(),
            args: RUSD_ARGS.to_string(),
        }
    }

    fn plain(capacity_ckb: u64, owner: u8) -> (CellOutput, String) {
        (
            CellOutput {
                capacity: format!("0x{:x}", capacity_ckb * 100_000_000),
                lock: secp(owner),
                type_: None,
            },
            "0x".to_string(),
        )
    }

    fn rusd_cell(capacity_ckb: u64, owner: u8, units: u128) -> (CellOutput, String) {
        (
            CellOutput {
                capacity: format!("0x{:x}", capacity_ckb * 100_000_000),
                lock: secp(owner),
                type_: Some(rusd()),
            },
            format!("0x{}", hex::encode(units.to_le_bytes())),
        )
    }

    fn jsonrpc_header(h: &HeaderView) -> ckb_jsonrpc_types::HeaderView {
        serde_json::from_value(serde_json::json!({
            "version": h.version, "compact_target": h.compact_target,
            "timestamp": h.timestamp, "number": h.number, "epoch": h.epoch,
            "parent_hash": h.parent_hash, "transactions_root": h.transactions_root,
            "proposals_hash": h.proposals_hash, "extra_hash": h.extra_hash,
            "dao": h.dao, "nonce": h.nonce, "hash": h.hash,
        }))
        .unwrap()
    }

    fn tx(
        inputs: Vec<CellInput>,
        outputs: Vec<(CellOutput, String)>,
        witness: &str,
    ) -> TransactionView {
        use ckb_types::{packed, prelude::*};
        let (outputs, outputs_data): (Vec<_>, Vec<_>) = outputs.into_iter().unzip();
        let mut tx = TransactionView {
            hash: hex32([0; 32]),
            version: "0x0".to_string(),
            cell_deps: vec![],
            header_deps: vec![],
            witnesses: vec![witness.to_string(); inputs.len().max(1)],
            inputs,
            outputs,
            outputs_data,
        };
        let json: ckb_jsonrpc_types::TransactionView =
            serde_json::from_value(serde_json::to_value(&tx).unwrap()).unwrap();
        let hash: [u8; 32] = packed::Transaction::from(json.inner)
            .calc_tx_hash()
            .unpack();
        tx.hash = hex32(hash);
        tx
    }

    fn input(tx: &TransactionView, index: u32) -> CellInput {
        CellInput {
            since: "0x0".to_string(),
            previous_output: OutPoint {
                tx_hash: tx.hash.clone(),
                index: format!("0x{index:x}"),
            },
        }
    }

    fn block(
        number: u64,
        parent: [u8; 32],
        cellbase_outputs: Vec<(CellOutput, String)>,
        txs: Vec<TransactionView>,
    ) -> (BlockResponseWithCycles, [u8; 32]) {
        use ckb_types::{packed, prelude::*};
        let cellbase = tx(
            vec![CellInput {
                since: format!("0x{number:x}"),
                previous_output: OutPoint {
                    tx_hash: hex32([0; 32]),
                    index: "0xffffffff".to_string(),
                },
            }],
            cellbase_outputs,
            CELLBASE_WITNESS,
        );
        let mut transactions = vec![cellbase];
        transactions.extend(txs);
        let mut dao = [0u8; 32];
        dao[0..8].copy_from_slice(&GENESIS_C.to_le_bytes());
        dao[8..16].copy_from_slice(&(AR_BASE + number * 1_000_000_000).to_le_bytes());
        dao[16..24].copy_from_slice(&10_000_000_000u64.to_le_bytes());
        dao[24..32].copy_from_slice(&100_000_000_000_000u64.to_le_bytes());
        let mut header = HeaderView {
            version: "0x0".to_string(),
            compact_target: "0x1a08a97e".to_string(),
            timestamp: format!("0x{:x}", T0 + number * 600_000),
            number: format!("0x{number:x}"),
            epoch: format!("0x{:x}", (1800u64 << 40) | (number << 24)),
            parent_hash: hex32(parent),
            transactions_root: hex32([0x22; 32]),
            proposals_hash: hex32([0x33; 32]),
            extra_hash: hex32([0x44; 32]),
            dao: format!("0x{}", hex::encode(dao)),
            nonce: "0x1".to_string(),
            hash: hex32([0; 32]),
        };
        let hash: [u8; 32] = packed::Header::from(jsonrpc_header(&header).inner)
            .calc_header_hash()
            .unpack();
        header.hash = hex32(hash);
        (
            BlockResponseWithCycles {
                block: RpcBlock {
                    header,
                    uncles: vec![],
                    transactions,
                    proposals: vec![],
                },
                cycles: None,
            },
            hash,
        )
    }

    fn node_block(block: &BlockResponseWithCycles) -> ckb_types::core::BlockView {
        use ckb_types::{core, packed, prelude::*};
        let header = jsonrpc_header(&block.block.header);
        let header_view = packed::Header::from(header.inner).into_view();
        let transactions = block
            .block
            .transactions
            .iter()
            .map(|tx| {
                let json: ckb_jsonrpc_types::TransactionView =
                    serde_json::from_value(serde_json::to_value(tx).unwrap()).unwrap();
                packed::Transaction::from(json.inner).into_view()
            })
            .collect();
        core::BlockView::new_unchecked(
            header_view,
            packed::UncleBlockVecView::default().unpack(),
            transactions,
            packed::ProposalShortIdVec::default(),
        )
    }

    pub(super) struct Chain {
        pub app: axum::Router,
        pub mint: String,
        pub transfer: String,
        _dirs: (tempfile::TempDir, tempfile::TempDir),
        _chain: TestCkbChain,
    }

    pub(super) async fn bulk_synced() -> Chain {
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

        let (genesis, genesis_hash) = block(0, [0; 32], vec![plain(FUND, 0x21)], vec![]);
        let mint = tx(
            vec![input(&genesis.block.transactions[0], 0)],
            vec![rusd_cell(400, 0x21, 1000), plain(FUND - 401, 0x21)],
            "0x",
        );
        let (b1, b1_hash) = block(
            1,
            genesis_hash,
            vec![plain(1_000, 0x21)],
            vec![mint.clone()],
        );
        let transfer = tx(
            vec![input(&mint, 0)],
            vec![rusd_cell(200, 0x22, 600), rusd_cell(199, 0x21, 400)],
            "0x",
        );
        let (b2, _) = block(2, b1_hash, vec![plain(1_000, 0x21)], vec![transfer.clone()]);
        let blocks = vec![genesis, b1, b2];

        ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(
            &domain, &append, &blocks,
        )
        .unwrap();
        // The live path takes the store over: the startup steps (label import,
        // a new indexer) on the store the bulk sync left.
        drop(restart(domain.clone(), append.clone(), "mainnet").unwrap());
        let chain = seed_ckb_chain(&blocks.iter().map(node_block).collect::<Vec<_>>());
        let app = create_router(test_config_with_ckb_db_path(
            domain,
            append,
            chain.path.clone(),
            Some(chain.cleanup.clone()),
        ))
        .await;
        Chain {
            app,
            mint: mint.hash,
            transfer: transfer.hash,
            _dirs: (domain_dir, append_dir),
            _chain: chain,
        }
    }
}

/// What each page of the compatible token answers on the store the bulk sync
/// wrote (before lane "compatible amount" the bulk sync recorded no amount
/// for a compatible cell: `/tokens` listed nothing, the token page was a 404,
/// the cell page and the transaction detail a 500, "recognized token cell …
/// lacks indexed TokenInfo" / "missing indexed token metadata", and search
/// found no token).
#[tokio::test]
async fn a_bulk_synced_compatible_tokens_pages_answer_from_its_rows() {
    use compatible_token_chain::{bulk_synced, lock_hash, RUSD_TYPE_HASH};
    let chain = bulk_synced().await;
    let app = &chain.app;
    let (a, b) = (lock_hash(0x21), lock_hash(0x22));
    let ok = |path: &str, (status, json): (StatusCode, serde_json::Value)| {
        assert_eq!(status, StatusCode::OK, "{path}: {json}");
        json
    };

    let path = "/tokens".to_string();
    let list = ok(&path, get_json(app, &path).await);
    let rows = list["data"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{list}");
    for (field, value) in [
        ("typeScriptHash", serde_json::json!(RUSD_TYPE_HASH)),
        ("standard", serde_json::json!("xudt_compatible")),
        ("name", serde_json::json!("RUSD")),
        ("holdersCount", serde_json::json!(2)),
        ("transfersCount", serde_json::json!(2)),
        ("totalSupply", serde_json::json!("1000")),
        ("maximumSupplyStatus", serde_json::json!("unknown")),
    ] {
        assert_eq!(rows[0][field], value, "{path} {field}: {list}");
    }

    let path = format!("/tokens/{RUSD_TYPE_HASH}");
    let token = ok(&path, get_json(app, &path).await);
    for (field, value) in [
        ("standard", serde_json::json!("xudt_compatible")),
        ("symbol", serde_json::json!("RUSD")),
        ("decimals", serde_json::json!(8)),
        ("holdersCount", serde_json::json!(2)),
        ("cellsCount", serde_json::json!(2)),
        ("totalSupply", serde_json::json!("1000")),
        ("totalCapacity", serde_json::json!("39900000000")),
    ] {
        assert_eq!(token[field], value, "{path} {field}: {token}");
    }
    assert_eq!(token["metadata"]["source"], "label", "{token}");

    let path = format!("/tokens/{RUSD_TYPE_HASH}/holders");
    let holders = ok(&path, get_json(app, &path).await);
    let holders: Vec<_> = holders["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["lockScriptHash"].as_str().unwrap().to_string(),
                row["balance"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        holders,
        vec![
            (b.clone(), "600".to_string()),
            (a.clone(), "400".to_string())
        ],
        "{path}"
    );

    let path = format!("/tokens/{RUSD_TYPE_HASH}/transfers");
    let transfers = ok(&path, get_json(app, &path).await);
    let transfers: Vec<_> = transfers["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["txHash"].as_str().unwrap().to_string(),
                row["fromLockHash"].as_str().map(str::to_string),
                row["toLockHash"].as_str().unwrap().to_string(),
                row["amount"].as_str().unwrap().to_string(),
                row["isMint"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        transfers,
        vec![
            (
                chain.transfer.clone(),
                Some(a.clone()),
                b.clone(),
                "600".into(),
                false
            ),
            (chain.mint.clone(), None, a.clone(), "1000".into(), true),
        ],
        "{path}"
    );

    // A live cell and the cell the transfer consumed: each its token display.
    for (tx, status, amount) in [
        (&chain.transfer, "live", "600"),
        (&chain.mint, "dead", "1000"),
    ] {
        let path = format!("/cells/{tx}/0");
        let cell = ok(&path, get_json(app, &path).await);
        assert_eq!(cell["status"], status, "{path}: {cell}");
        assert_eq!(cell["typeCellType"], "xudt_compatible", "{path}: {cell}");
        assert_eq!(cell["display"]["kind"], "token", "{path}: {cell}");
        assert_eq!(
            cell["display"]["standard"], "xudt_compatible",
            "{path}: {cell}"
        );
        assert_eq!(cell["display"]["amount"], amount, "{path}: {cell}");
        assert_eq!(
            cell["dataAnalysis"]["token"]["rawAmount"], amount,
            "{path}: {cell}"
        );
        assert_eq!(
            cell["dataAnalysis"]["token"]["symbol"], "RUSD",
            "{path}: {cell}"
        );
        // The registry's slug of the deployment. The cell page names the
        // token from the cell's `display` above, under any slug or none (a
        // ccBTC or wCKB cell has none): lane "compatible token pages".
        assert_eq!(
            cell["protocolScript"]["type"], "stable-asset",
            "{path}: {cell}"
        );
    }
    let path = format!("/cells/{}/0", chain.mint);
    let consumed = ok(&path, get_json(app, &path).await);
    assert_eq!(
        consumed["consumedByTx"],
        chain.transfer.as_str(),
        "{consumed}"
    );

    // The transaction that consumes the minted cell.
    let path = format!("/transactions/{}/detail", chain.transfer);
    let detail = ok(&path, get_json(app, &path).await);
    let amounts = |side: &str| -> Vec<String> {
        detail[side]
            .as_array()
            .unwrap()
            .iter()
            .filter(|cell| cell["display"]["kind"] == "token")
            .map(|cell| {
                assert_eq!(cell["display"]["standard"], "xudt_compatible", "{cell}");
                cell["display"]["amount"].as_str().unwrap().to_string()
            })
            .collect()
    };
    assert_eq!(amounts("inputs"), vec!["1000"], "{path}");
    assert_eq!(amounts("outputs"), vec!["600", "400"], "{path}");

    // Its activity: A sends 600, the consumed amount read; B receives it.
    let path = format!("/addresses/{a}/activities");
    let activities = ok(&path, get_json(app, &path).await);
    let deltas: Vec<_> = activities["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["txHash"].as_str().unwrap().to_string(),
                row["itemDeltas"][0]["delta"].as_str().unwrap().to_string(),
                row["itemDeltas"][0]["movement"]
                    .as_str()
                    .unwrap()
                    .to_string(),
            )
        })
        .collect();
    assert_eq!(
        deltas,
        vec![
            (chain.transfer.clone(), "-600".into(), "transfer".into()),
            (chain.mint.clone(), "1000".into(), "mint".into()),
        ],
        "{path}"
    );

    for query in ["RUSD", RUSD_TYPE_HASH] {
        let path = format!("/search?q={query}");
        let search = ok(&path, get_json(app, &path).await);
        let tokens: Vec<_> = search["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|result| result["resultType"] == "token")
            .map(|result| result["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(tokens, vec![RUSD_TYPE_HASH.to_string()], "{path}: {search}");
    }
}
