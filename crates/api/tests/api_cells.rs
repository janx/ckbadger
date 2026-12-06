use crate::common::*;

fn fixture_data_hash(data: &[u8]) -> Vec<u8> {
    let mut hasher = ckb_hash::new_blake2b();
    hasher.update(data);
    let mut hash = vec![0; 32];
    hasher.finalize(&mut hash);
    hash
}

fn seed_cell_transaction(store: &Arc<CkbadgerStore>, hash: &[u8], block: i64, outputs: i16) {
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_tx_hash_map(hash, block, 0);
    batch.put_tx_index(
        block,
        0,
        &TxIndexEntry {
            tx_hash: hash.try_into().expect("fixture hash width"),
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: outputs,
            fee: 0,
            tx_size: 1,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.commit().unwrap();
}

fn write_redesign_fixture(name: &str, value: &serde_json::Value) {
    if let Ok(dir) = std::env::var("D5_FIXTURE_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            format!("{dir}/{name}.json"),
            serde_json::to_vec_pretty(value).unwrap(),
        )
        .unwrap();
    }
}

fn cell_bytes_config(
    store: Arc<CkbadgerStore>,
    hash: &[u8],
    index: usize,
    data: Vec<u8>,
) -> AppConfig {
    cell_bytes_config_with_capacity(store, hash, index, data, None)
}

fn cell_bytes_config_with_capacity(
    store: Arc<CkbadgerStore>,
    hash: &[u8],
    index: usize,
    data: Vec<u8>,
    node_capacity: Option<u64>,
) -> AppConfig {
    cell_bytes_config_with_node_output(store, hash, index, data, node_capacity, None)
}

/// The node's original output is the indexed payload unless `node_capacity`
/// / `node_lock_args` say otherwise.
fn cell_bytes_config_with_node_output(
    store: Arc<CkbadgerStore>,
    hash: &[u8],
    index: usize,
    data: Vec<u8>,
    node_capacity: Option<u64>,
    node_lock_args: Option<&[u8]>,
) -> AppConfig {
    let indexed = store.get_cell(hash, index as i16, &store).unwrap().unwrap();
    cell_bytes_config_for(
        store,
        hash,
        index,
        data,
        &indexed,
        node_capacity,
        node_lock_args,
    )
}

/// The node's original output is `indexed` (with the given overrides), in
/// block 123.
fn cell_bytes_config_for(
    store: Arc<CkbadgerStore>,
    hash: &[u8],
    index: usize,
    data: Vec<u8>,
    indexed: &LiveCellInfo,
    node_capacity: Option<u64>,
    node_lock_args: Option<&[u8]>,
) -> AppConfig {
    cell_bytes_config_in_block(
        store,
        hash,
        index,
        (123, 1_700_000_000_000),
        data,
        node_output(indexed, node_capacity, node_lock_args),
    )
}

/// `indexed` as the node's CellOutput, with the given overrides.
fn node_output(
    indexed: &LiveCellInfo,
    node_capacity: Option<u64>,
    node_lock_args: Option<&[u8]>,
) -> ckb_types::packed::CellOutput {
    use ckb_types::{bytes::Bytes, packed, prelude::*};
    let script = |code_hash: &[u8], hash_type: i16, args: &[u8]| {
        packed::Script::new_builder()
            .code_hash(packed::Byte32::from_slice(code_hash).unwrap_or_default())
            .hash_type((hash_type as u8).into())
            .args(Bytes::from(args.to_vec()).pack())
            .build()
    };
    packed::CellOutput::new_builder()
        .capacity(node_capacity.unwrap_or(indexed.capacity as u64).pack())
        .lock(script(
            &indexed.lock_code_hash,
            indexed.lock_hash_type,
            node_lock_args.unwrap_or(&indexed.lock_args),
        ))
        .type_(
            indexed
                .type_code_hash
                .as_ref()
                .map(|code_hash| {
                    script(
                        code_hash,
                        indexed.type_hash_type.unwrap_or(1),
                        indexed.type_args.as_deref().unwrap_or(&[]),
                    )
                })
                .pack(),
        )
        .build()
}

/// The node holds `output_cell` with `data` at output `index` of transaction
/// `hash` in block `block` (number, timestamp in ms); the store indexes the
/// transaction and the block's header there.
fn cell_bytes_config_in_block(
    store: Arc<CkbadgerStore>,
    hash: &[u8],
    index: usize,
    (block, timestamp): (i64, i64),
    data: Vec<u8>,
    output_cell: ckb_types::packed::CellOutput,
) -> AppConfig {
    use ckb_types::{
        core::{BlockBuilder, TransactionBuilder},
        packed,
        prelude::*,
    };
    seed_cell_transaction(&store, hash, block, i16::try_from(index + 1).unwrap());
    seed_block_headers_at(&store, &[(block, timestamp)]);
    let mut builder = TransactionBuilder::default();
    for output in 0..=index {
        builder = builder
            .output(if output == index {
                output_cell.clone()
            } else {
                packed::CellOutput::default()
            })
            .output_data(
                if output == index {
                    data.clone()
                } else {
                    vec![]
                }
                .pack(),
            );
    }
    let tx = builder
        .build()
        .fake_hash(packed::Byte32::from_slice(hash).unwrap());
    let chain = seed_ckb_chain(&[BlockBuilder::default()
        .number(u64::try_from(block).unwrap().pack())
        .epoch(ckb_types::core::EpochNumberWithFraction::new(1, 0, 1000).pack())
        .transaction(tx)
        .build()]);
    test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    )
}

#[tokio::test]
async fn test_live_cell_summary_returns_exact_constant_size_projection() {
    let store = test_store();
    let summary = ckbadger_store::LiveCellSummary {
        tip_block_number: 12_345_678,
        tip_block_hash: [0xAB; 32],
        dao: 182_341,
        typed_non_dao: 2_639_044,
        plain: 5_600_552,
        data_bearing: 2_810_388,
    };
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_live_cell_summary_snapshots(&[summary]).unwrap();
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/cells/live-summary")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "tip": {
                "block": 12_345_678,
                "hash": format!("0x{}", "ab".repeat(32)),
            },
            "liveCells": 8_421_937,
            "classes": {
                "dao": 182_341,
                "typedNonDao": 2_639_044,
                "plain": 5_600_552,
            },
            "dataBearing": 2_810_388,
        })
    );
}

#[tokio::test]
async fn test_live_cell_summary_is_503_until_indexer_publishes_snapshot() {
    let store = test_store();
    let app = create_router(test_config(store)).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/cells/live-summary")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["error"], "initializing");
}

#[tokio::test]
async fn test_live_cell_summary_corruption_fails_instead_of_returning_defaults() {
    let store = test_store();
    store
        .put_cf(
            store.cf_sync_meta(),
            ckbadger_store::keys::sync_meta_keys::LIVE_CELL_SUMMARY_CURRENT,
            b"corrupt",
        )
        .unwrap();
    let app = create_router(test_config(store)).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/cells/live-summary")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["error"], "internal_error");
    assert!(json["message"].as_str().unwrap().contains("value length"));
}

#[tokio::test]
async fn test_live_cell_summary_missing_after_initialization_is_not_masked_as_warmup() {
    let store = test_store();
    let summary = ckbadger_store::LiveCellSummary {
        tip_block_number: 7,
        tip_block_hash: [0x07; 32],
        dao: 1,
        typed_non_dao: 1,
        plain: 1,
        data_bearing: 1,
    };
    let mut seed = StoreBatch::new(store.as_ref());
    seed.put_live_cell_summary_snapshots(&[summary]).unwrap();
    seed.commit().unwrap();
    store
        .set_sync_status(&ckbadger_store::SyncStatus {
            tip_block_number: 7,
            tip_block_hash: summary.tip_block_hash.to_vec(),
            total_cells_created: 3,
            ..Default::default()
        })
        .unwrap();
    let mut corrupt = StoreBatch::new(store.as_ref());
    corrupt.delete_live_cell_summary_current().unwrap();
    corrupt.commit().unwrap();
    let app = create_router(test_config(store)).await;

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/cells/live-summary")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["error"], "internal_error");
    assert!(json["message"]
        .as_str()
        .unwrap()
        .contains("missing outside reconciliation"));
}

#[tokio::test]
async fn test_get_cell_returns_occupied_capacity_breakdown() {
    let store = test_store();
    let tx_hash = vec![0xab; 32];
    let output_index = 1i16;

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(
        &tx_hash,
        output_index,
        &LiveCellInfo {
            capacity: 200_00000000,
            lock_code_hash: [0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![0x33; 20],
            type_code_hash: Some([0x55; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![0xaa, 0xbb]),
            data_size: 42,
            udt_amount: None,
            data_hash: Some((fixture_data_hash(&[0; 42])).try_into().unwrap()),
        },
        123,
    );
    batch.commit().unwrap();

    let config = cell_bytes_config(store, &tx_hash, 1, vec![0; 42]);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!(
            "/api/v1/cells/0x{}/{}",
            hex::encode(&tx_hash),
            output_index
        ))
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    write_redesign_fixture("cell-live", &json);
    assert_eq!(
        json["commonKnowledgeSize"],
        serde_json::Value::from("13800000000")
    );
    assert_eq!(json["type"]["args"], serde_json::Value::from("0xaabb"));
    assert_eq!(
        json["commonKnowledgeSizeBreakdown"]["capacityFieldBytes"],
        serde_json::Value::from(8)
    );
    assert_eq!(
        json["commonKnowledgeSizeBreakdown"]["lockScriptBytes"],
        serde_json::Value::from(53)
    );
    assert_eq!(
        json["commonKnowledgeSizeBreakdown"]["typeScriptBytes"],
        serde_json::Value::from(35)
    );
    assert_eq!(
        json["commonKnowledgeSizeBreakdown"]["dataBytes"],
        serde_json::Value::from(42)
    );
    assert_eq!(
        json["commonKnowledgeSizeBreakdown"]["totalBytes"],
        serde_json::Value::from(138)
    );
    let molecule = &json["cellOutputMolecule"];
    let bytes = hex::decode(molecule["bytes"].as_str().unwrap().trim_start_matches("0x")).unwrap();
    let fields = molecule["fields"].as_array().unwrap();
    let mut end = 0;
    let mut occupied = 0;
    for field in fields {
        assert_eq!(
            field["start"], end,
            "field map must not overlap or leave gaps"
        );
        end = field["end"].as_u64().unwrap();
        if field["occupied"] == true {
            occupied += end - field["start"].as_u64().unwrap();
        }
    }
    assert_eq!(end as usize, bytes.len());
    assert_eq!(
        u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize,
        bytes.len()
    );
    assert_eq!(occupied, 8 + 53 + 35);
    let lock_start = fields
        .iter()
        .find(|field| field["label"] == "lock.total_size")
        .unwrap()["start"]
        .as_u64()
        .unwrap() as usize;
    let lock_end = fields
        .iter()
        .find(|field| field["label"] == "lock.args")
        .unwrap()["end"]
        .as_u64()
        .unwrap() as usize;
    let mut hash = [0u8; 32];
    let mut hasher = ckb_hash::new_blake2b();
    hasher.update(&bytes[lock_start..lock_end]);
    hasher.finalize(&mut hash);
    assert_eq!(
        molecule["lockScriptHash"],
        format!("0x{}", hex::encode(hash))
    );
}

#[tokio::test]
async fn cell_rejects_same_length_node_data_mutation() {
    let store = test_store();
    let tx = [0xa1; 32];
    let mut cell = cell_with(1, Some(1));
    cell.data_hash = Some((fixture_data_hash(&[0x11; 42])).try_into().unwrap());
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(&tx, 1, &cell, 123);
    batch.commit().unwrap();
    let app = create_router(cell_bytes_config(store, &tx, 1, vec![0x22; 42])).await;
    let (status, json) = get_json(&app, &format!("/cells/0x{}/1", hex::encode(tx))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(json["message"]
        .as_str()
        .unwrap()
        .contains("data hash mismatch"));
}

#[tokio::test]
async fn cell_rejects_original_output_capacity_mismatch() {
    let store = test_store();
    let tx = [0xa2; 32];
    let cell = cell_with(1, Some(1));
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(&tx, 1, &cell, 123);
    batch.commit().unwrap();
    let config = cell_bytes_config_with_capacity(store, &tx, 1, vec![0; 42], Some(101_00000000));
    let app = create_router(config).await;
    let (status, json) = get_json(&app, &format!("/cells/0x{}/1", hex::encode(tx))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(json["message"]
        .as_str()
        .unwrap()
        .contains("indexed output differs"));
}

#[tokio::test]
/// The payload stores no script hash any more (v2: it is derived from the
/// script fields), so mutated stored args cannot disagree with a stored hash;
/// they are caught against the chain's original CellOutput instead.
async fn cell_rejects_mutated_stored_args_that_differ_from_the_chain_output() {
    let store = test_store();
    let tx = [0xa3; 32];
    let original = cell_with(1, Some(1));
    let mut cell = original.clone();
    cell.lock_args[0] ^= 0xff;
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(&tx, 1, &cell, 123);
    batch.commit().unwrap();
    let config = cell_bytes_config_with_node_output(
        store,
        &tx,
        1,
        vec![0; 42],
        None,
        Some(&original.lock_args),
    );
    let app = create_router(config).await;
    let (status, json) = get_json(&app, &format!("/cells/0x{}/1", hex::encode(tx))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(json["message"]
        .as_str()
        .unwrap()
        .contains("indexed output differs"));
}

#[tokio::test]
async fn test_dao_cell_missing_deposit_header_is_error() {
    let store = test_store();
    let tx_hash = vec![0xD1; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(
        &tx_hash,
        0,
        &LiveCellInfo {
            capacity: 20_000_000_000,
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
    batch.put_dao_deposit(
        &ckbadger_store::keys::encode_outpoint(&tx_hash, 0),
        &DaoDepositCacheEntry {
            capacity: 20_000_000_000,
            occupied_capacity: 6_100_000_000,
            deposit_block_number: 123,
            deposit_timestamp: 0,
            deposit_chain_time_ms: 0,
            lock_script_hash: vec![0x11; 32],
            deposit_ar: 1,
            status: 0,
            withdraw_request_tx: None,
            withdraw_request_output_index: None,
            withdraw_request_block: None,
            withdraw_request_ar: None,
            withdraw_block: None,
            withdraw_tx: None,
            withdraw_request_occupied_capacity: None,
            withdraw_to_output_index: None,
            compensation: None,
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, _) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(&tx_hash))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
}

// ---------------------------------------------------------------------------
// F-9 (readability review 2026-11-18): a live Nervos DAO deposit's cell page
// showed no compensation while its owner's address page showed it. The cell
// route sent the lifecycle row's stored `compensation`, which the indexer sets
// only when the withdrawal completes (phase 2); the address route computes it
// at the tip with `dao_compensation_for_entry_at`. The fixture is one deposit's
// lifecycle as the indexer writes it, at each of its three states: deposited
// at block 123, withdraw request at 150, completion at 180, tip at 200.
// ---------------------------------------------------------------------------

const DAO_TYPE_CODE_HASH: &str = "82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e";
const DAO_CAPACITY: u64 = 100_000_000_000;
/// capacity field 8 + lock (32 + 1 + 20 args) + DAO type (32 + 1) + data 8 bytes.
const DAO_OCCUPIED: i64 = 102_00000000;
const DAO_DEPOSIT_BLOCK: i64 = 123;
const DAO_REQUEST_BLOCK: i64 = 150;
const DAO_COMPLETION_BLOCK: i64 = 180;
const DAO_TIP_BLOCK: i64 = 200;
const DAO_DEPOSIT_AR: u64 = 10_000_000_000_000_000;
const DAO_REQUEST_AR: u64 = 10_100_000_000_123_456;
const DAO_COMPLETION_AR: u64 = 10_150_000_000_000_000;
const DAO_TIP_AR: u64 = 10_250_000_123_456_789;
/// floor(898 CKB free x DAO_TIP_AR / DAO_DEPOSIT_AR) - 898 CKB, in shannons.
const DAO_ACCRUED_AT_TIP: i64 = 2_245_001_108;
/// floor(898 CKB free x DAO_REQUEST_AR / DAO_DEPOSIT_AR) - 898 CKB, in shannons.
const DAO_FROZEN_AT_REQUEST: i64 = 898_000_001;

#[derive(Clone, Copy, PartialEq, Eq)]
enum DaoPhase {
    Deposited,
    Withdrawing,
    Withdrawn,
}

struct DaoCellFixture {
    app: axum::Router,
    store: Arc<CkbadgerStore>,
    owner: Vec<u8>,
    deposit_tx: Vec<u8>,
    request_tx: Vec<u8>,
    deposit_key: Vec<u8>,
}

/// One 1,000 CKB deposit under one secp-shaped lock, written as the indexer
/// writes it at `phase`: the deposit cell live (deposited), or spent by the
/// request whose cell is live (withdrawing), or the request cell spent by the
/// completion (withdrawn); the lifecycle row, its indexes, the owner's live
/// cell index and balance, and the canonical headers with their ARs.
async fn dao_cell_fixture(phase: DaoPhase) -> DaoCellFixture {
    use ckb_types::{
        bytes::Bytes,
        core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder, TransactionView},
        packed,
        prelude::*,
    };
    let store = test_store();
    seed_genesis_baseline(&store);
    let lock = packed::Script::new_builder()
        .code_hash([0x11; 32].pack())
        .hash_type(1u8.into())
        .args(Bytes::from(vec![0x23; 20]).pack())
        .build();
    let owner = lock.calc_script_hash().as_slice().to_vec();
    let dao_code_hash: [u8; 32] = hex::decode(DAO_TYPE_CODE_HASH).unwrap().try_into().unwrap();
    let dao_output = packed::CellOutput::new_builder()
        .capacity(DAO_CAPACITY.pack())
        .lock(lock.clone())
        .type_(
            Some(
                packed::Script::new_builder()
                    .code_hash(dao_code_hash.pack())
                    .hash_type(1u8.into())
                    .build(),
            )
            .pack(),
        )
        .build();
    let spend = |tx: &TransactionView| {
        packed::CellInput::new_builder()
            .previous_output(
                packed::OutPoint::new_builder()
                    .tx_hash(tx.hash())
                    .index(0u32.pack())
                    .build(),
            )
            .build()
    };
    let deposit_data = vec![0u8; 8];
    let request_data = (DAO_DEPOSIT_BLOCK as u64).to_le_bytes().to_vec();
    let deposit = TransactionBuilder::default()
        .output(dao_output.clone())
        .output_data(Bytes::from(deposit_data.clone()).pack())
        .build();
    let request = TransactionBuilder::default()
        .input(spend(&deposit))
        .output(dao_output)
        .output_data(Bytes::from(request_data.clone()).pack())
        .build();
    let completion = TransactionBuilder::default()
        .input(spend(&request))
        .output(
            packed::CellOutput::new_builder()
                .capacity((DAO_CAPACITY + DAO_FROZEN_AT_REQUEST as u64).pack())
                .lock(lock)
                .build(),
        )
        .output_data(Bytes::new().pack())
        .build();
    let deposit_tx = deposit.hash().as_slice().to_vec();
    let request_tx = request.hash().as_slice().to_vec();
    let completion_tx = completion.hash().as_slice().to_vec();
    let dao_cell = |data: &[u8]| LiveCellInfo {
        capacity: DAO_CAPACITY as i64,
        lock_code_hash: [0x11; 32],
        lock_hash_type: 1,
        lock_args: vec![0x23; 20],
        type_code_hash: Some(dao_code_hash),
        type_hash_type: Some(1),
        type_args: Some(vec![]),
        data_size: 8,
        udt_amount: None,
        data_hash: Some(fixture_data_hash(data).try_into().unwrap()),
    };
    let deposit_cell = dao_cell(&deposit_data);
    let request_cell = dao_cell(&request_data);
    assert_eq!(
        deposit_cell.occupied_capacity(),
        DAO_OCCUPIED,
        "fixture occupied capacity"
    );

    let times = [
        (DAO_DEPOSIT_BLOCK, 1_700_000_000_000),
        (DAO_REQUEST_BLOCK, 1_700_000_100_000),
        (DAO_COMPLETION_BLOCK, 1_700_000_200_000),
        (DAO_TIP_BLOCK, 1_700_000_300_000),
    ];
    seed_block_headers_at(&store, &times);
    let mut headers = StoreBatch::new(store.as_ref());
    for (block, ar) in [
        (DAO_DEPOSIT_BLOCK, DAO_DEPOSIT_AR),
        (DAO_REQUEST_BLOCK, DAO_REQUEST_AR),
        (DAO_COMPLETION_BLOCK, DAO_COMPLETION_AR),
        (DAO_TIP_BLOCK, DAO_TIP_AR),
    ] {
        let mut header = store.get_block_header(block).unwrap().unwrap();
        header.dao[8..16].copy_from_slice(&ar.to_le_bytes());
        headers.put_block_header(block, &header);
    }
    headers.commit().unwrap();
    let tip_hash = store.get_block_header(DAO_TIP_BLOCK).unwrap().unwrap().hash;
    store
        .update_sync_status(|s| {
            s.tip_block_number = DAO_TIP_BLOCK;
            s.tip_block_hash = tip_hash;
        })
        .unwrap();

    let deposit_key = ckbadger_store::keys::encode_outpoint(&deposit_tx, 0).to_vec();
    let mut entry = DaoDepositCacheEntry {
        capacity: DAO_CAPACITY as i64,
        occupied_capacity: DAO_OCCUPIED,
        deposit_block_number: DAO_DEPOSIT_BLOCK,
        deposit_timestamp: times[0].1,
        lock_script_hash: owner.clone(),
        deposit_ar: DAO_DEPOSIT_AR as i64,
        status: 0,
        withdraw_request_tx: None,
        withdraw_request_output_index: None,
        withdraw_request_block: None,
        withdraw_request_ar: None,
        withdraw_request_occupied_capacity: None,
        withdraw_block: None,
        withdraw_tx: None,
        withdraw_to_output_index: None,
        compensation: None,
        deposit_chain_time_ms: times[0].1,
    };
    if phase != DaoPhase::Deposited {
        entry.status = 1;
        entry.withdraw_request_tx = Some(request_tx.clone());
        entry.withdraw_request_output_index = Some(0);
        entry.withdraw_request_block = Some(DAO_REQUEST_BLOCK);
        entry.withdraw_request_ar = Some(DAO_REQUEST_AR as i64);
        entry.withdraw_request_occupied_capacity = Some(DAO_OCCUPIED);
    }
    if phase == DaoPhase::Withdrawn {
        entry.status = 2;
        entry.withdraw_block = Some(DAO_COMPLETION_BLOCK);
        entry.withdraw_tx = Some(completion_tx.clone());
        entry.withdraw_to_output_index = Some(0);
        entry.compensation = Some(DAO_FROZEN_AT_REQUEST);
    }

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_dao_deposit(&deposit_key, &entry);
    let mut blocks = vec![(DAO_DEPOSIT_BLOCK, deposit)];
    // The one live cell the owner holds, if any: (outpoint tx, created at, payload).
    let live = match phase {
        DaoPhase::Deposited => {
            batch.put_cell(&deposit_tx, 0, &deposit_cell, DAO_DEPOSIT_BLOCK);
            Some((&deposit_tx, DAO_DEPOSIT_BLOCK))
        }
        DaoPhase::Withdrawing => {
            batch.put_consumed_cell(
                &deposit_tx,
                0,
                &deposit_cell,
                DAO_DEPOSIT_BLOCK,
                DAO_REQUEST_BLOCK,
                0,
            );
            batch.put_cell(&request_tx, 0, &request_cell, DAO_REQUEST_BLOCK);
            batch.put_dao_by_withdraw_tx(&request_tx, 0, &deposit_key);
            blocks.push((DAO_REQUEST_BLOCK, request));
            Some((&request_tx, DAO_REQUEST_BLOCK))
        }
        DaoPhase::Withdrawn => {
            batch.put_consumed_cell(
                &deposit_tx,
                0,
                &deposit_cell,
                DAO_DEPOSIT_BLOCK,
                DAO_REQUEST_BLOCK,
                0,
            );
            batch.put_consumed_cell(
                &request_tx,
                0,
                &request_cell,
                DAO_REQUEST_BLOCK,
                DAO_COMPLETION_BLOCK,
                0,
            );
            batch.put_dao_by_withdraw_tx(&request_tx, 0, &deposit_key);
            blocks.push((DAO_REQUEST_BLOCK, request));
            blocks.push((DAO_COMPLETION_BLOCK, completion));
            None
        }
    };
    if let Some((tx, block)) = live {
        batch.put_cell_by_lock(&owner, block, tx, 0);
        batch.put_addr_balance(
            &owner,
            &ckbadger_store::types::AddressBalance {
                balance: i128::from(DAO_CAPACITY),
                used_capacity: i128::from(DAO_OCCUPIED),
                live_cells_count: 1,
                total_cells_count: blocks.len() as i64,
                txs_count: blocks.len() as i64,
                cellbase_txs_count: 0,
                first_seen_block: DAO_DEPOSIT_BLOCK,
                first_seen_tx_idx: 0,
                last_activity_block: block,
                last_activity_tx_idx: 0,
            },
        );
    }
    batch.commit().unwrap();
    for (block, tx) in &blocks {
        seed_cell_transaction(&store, tx.hash().as_slice(), *block, 1);
    }
    let chain = seed_ckb_chain(
        &blocks
            .into_iter()
            .map(|(block, tx)| {
                BlockBuilder::default()
                    .number((block as u64).pack())
                    .epoch(EpochNumberWithFraction::new(1, 0, 1000).pack())
                    .transaction(tx)
                    .build()
            })
            .collect::<Vec<_>>(),
    );
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store.clone(),
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    ))
    .await;
    DaoCellFixture {
        app,
        store,
        owner,
        deposit_tx,
        request_tx,
        deposit_key,
    }
}

/// The deposit is live: its compensation accrues to the tip, and the cell page
/// answers the figure `dao_compensation_for_entry_at` gives there — the one
/// the owner's address page sums.
#[tokio::test]
async fn dao_deposit_cell_answers_its_unclaimed_compensation_at_the_tip() {
    let f = dao_cell_fixture(DaoPhase::Deposited).await;
    let (status, json) = get_json(
        &f.app,
        &format!("/cells/0x{}/0", hex::encode(&f.deposit_tx)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let dao = &json["daoInfo"];
    assert_eq!(dao["daoStatus"], "deposited", "{dao}");

    let entry = f.store.get_dao_deposit(&f.deposit_key).unwrap().unwrap();
    let at_tip = ckbadger_store::dao_compensation_for_entry_at(&entry, DAO_TIP_BLOCK, DAO_TIP_AR)
        .unwrap()
        .unclaimed;
    assert_eq!(at_tip, i128::from(DAO_ACCRUED_AT_TIP));
    assert_eq!(dao["compensation"], at_tip.to_string(), "{dao}");
    assert_eq!(dao["compensationCkb"], "22.45001108", "{dao}");
    assert_eq!(dao["compensationState"], "accruing", "{dao}");
    assert_eq!(dao["compensationAtBlock"], DAO_TIP_BLOCK, "{dao}");

    // The address page's figure for the same cell, from the same store.
    let (status, holdings) = get_json(
        &f.app,
        &format!("/addresses/0x{}/holdings", hex::encode(&f.owner)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{holdings}");
    assert_eq!(holdings["depositCellsCount"], 1, "{holdings}");
    assert_eq!(
        holdings["daoUnclaimedCompensation"], dao["compensation"],
        "{holdings}"
    );
}

/// A withdraw request stops the accrual: the figure is fixed at the request's
/// AR, on the live request cell and on the spent deposit cell alike, and the
/// owner's address page sums the same figure.
#[tokio::test]
async fn dao_withdraw_request_cell_answers_the_compensation_fixed_at_the_request() {
    let f = dao_cell_fixture(DaoPhase::Withdrawing).await;
    let entry = f.store.get_dao_deposit(&f.deposit_key).unwrap().unwrap();
    let at_tip = ckbadger_store::dao_compensation_for_entry_at(&entry, DAO_TIP_BLOCK, DAO_TIP_AR)
        .unwrap()
        .unclaimed;
    assert_eq!(at_tip, i128::from(DAO_FROZEN_AT_REQUEST));
    assert_eq!(
        ckbadger_store::dao_frozen_request_compensation(&entry).unwrap(),
        DAO_FROZEN_AT_REQUEST
    );

    for tx in [&f.request_tx, &f.deposit_tx] {
        let (status, json) = get_json(&f.app, &format!("/cells/0x{}/0", hex::encode(tx))).await;
        assert_eq!(status, StatusCode::OK, "{json}");
        let dao = &json["daoInfo"];
        assert_eq!(dao["daoStatus"], "withdrawing", "{dao}");
        assert_eq!(dao["compensation"], at_tip.to_string(), "{dao}");
        assert_eq!(dao["compensationCkb"], "8.98000001", "{dao}");
        assert_eq!(dao["compensationState"], "frozen", "{dao}");
        assert_eq!(dao["compensationAtBlock"], DAO_REQUEST_BLOCK, "{dao}");
    }

    let (status, holdings) = get_json(
        &f.app,
        &format!("/addresses/0x{}/holdings", hex::encode(&f.owner)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{holdings}");
    assert_eq!(holdings["withdrawalRequestCellsCount"], 1, "{holdings}");
    assert_eq!(
        holdings["daoUnclaimedCompensation"],
        DAO_FROZEN_AT_REQUEST.to_string(),
        "{holdings}"
    );
}

/// A completed withdrawal answers the compensation its completion claimed, the
/// value the indexer stored, at the completion's block.
#[tokio::test]
async fn dao_completed_withdrawal_cell_answers_its_claimed_compensation_unchanged() {
    let f = dao_cell_fixture(DaoPhase::Withdrawn).await;
    let entry = f.store.get_dao_deposit(&f.deposit_key).unwrap().unwrap();
    assert_eq!(entry.compensation, Some(DAO_FROZEN_AT_REQUEST));

    let (status, json) = get_json(
        &f.app,
        &format!("/cells/0x{}/0", hex::encode(&f.request_tx)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["status"], "dead", "{json}");
    let dao = &json["daoInfo"];
    assert_eq!(dao["daoStatus"], "withdrawn", "{dao}");
    assert_eq!(
        dao["compensation"],
        DAO_FROZEN_AT_REQUEST.to_string(),
        "{dao}"
    );
    assert_eq!(dao["compensationCkb"], "8.98000001", "{dao}");
    assert_eq!(dao["compensationState"], "claimed", "{dao}");
    assert_eq!(dao["compensationAtBlock"], DAO_COMPLETION_BLOCK, "{dao}");
    assert_eq!(dao["withdrawBlock"], DAO_COMPLETION_BLOCK, "{dao}");
}

/// `.cell` Cells Account type script, mainnet (docs/metadata/scripts/dotcell-account.toml;
/// `ACCOUNT_TYPE_CODE_HASH_MAINNET` in the indexer's dotcell fixtures).
const DOTCELL_ACCOUNT_TYPE_MAINNET: &str =
    "d96cee56727a2bb9a21408c154d278df5095fb4b4dcfd50516156424479bfe54";
/// `.cell` Cells Account Lock, mainnet (`ACCOUNT_LOCK_CODE_HASH_MAINNET`).
const DOTCELL_ACCOUNT_LOCK_MAINNET: &str =
    "9f0f0ba142b58cba2fe047546cfd8481d5b1769437cd3533e6458b21b61871ab";
/// The mainnet namespace args every name cell's type script carries
/// (`NAMESPACE_ARGS_MAINNET`).
const DOTCELL_NAMESPACE_ARGS_MAINNET: &str = "b4f4302965b7d6421481a520ee7eb5971a5e808c";

fn dotcell_name_cell_info(data_size: i32) -> LiveCellInfo {
    let lock_code_hash = hex::decode(DOTCELL_ACCOUNT_LOCK_MAINNET).unwrap();
    let type_code_hash = hex::decode(DOTCELL_ACCOUNT_TYPE_MAINNET).unwrap();
    let type_args = hex::decode(DOTCELL_NAMESPACE_ARGS_MAINNET).unwrap();
    LiveCellInfo {
        capacity: 240_00000000,
        lock_code_hash: lock_code_hash.try_into().unwrap(),
        lock_hash_type: 1,
        lock_args: vec![],
        type_code_hash: Some(type_code_hash.try_into().unwrap()),
        type_hash_type: Some(1),
        type_args: Some(type_args),
        data_size,
        udt_amount: None,
        data_hash: None,
    }
}

/// resync/protocol-pairs: the slug is the registry's for the script's pair.
/// The `.cell` Account Lock's code hash by `data` (a pair anyone can lock a
/// cell with; no such binary runs) is no protocol's lock: no slug, while the
/// type script keeps its own.
#[tokio::test]
async fn the_cell_detail_names_a_protocol_only_by_its_registered_pair() {
    let (app, tx_hash, _chain) = dotcell_name_cell_app_locked_by(
        hex::decode(DOTCELL_SUPPORT_DATA).unwrap(),
        ckb_types::core::ScriptHashType::Data,
    )
    .await;
    let (status, json) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx_hash))).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["protocolScript"]["lock"], serde_json::Value::Null);
    assert_eq!(json["protocolScript"]["type"], "dotcell-account");
}

/// The cell detail names each script's registry protocol by slug, so the
/// frontend never compares code hashes to recognise `.cell` / did:ckb cells.
#[tokio::test]
async fn test_cell_detail_exposes_registry_protocol_slugs() {
    let (app, tx_hash, _chain) =
        dotcell_name_cell_app(hex::decode(DOTCELL_SUPPORT_DATA).unwrap()).await;
    let (status, json) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx_hash))).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["protocolScript"]["lock"], "dotcell-account-lock");
    assert_eq!(json["protocolScript"]["type"], "dotcell-account");
    assert_eq!(
        json["cellOutputMolecule"]["lockScriptHash"],
        json["lockScriptHash"]
    );
    assert_eq!(
        json["cellOutputMolecule"]["typeScriptHash"],
        json["typeScriptHash"]
    );
}

/// `M2_OUT1_DATA` in the indexer's dotcell fixtures: `support.cell` as
/// registered on mainnet (tx 0xf20d2e96…663e output 1), 105 bytes.
const DOTCELL_SUPPORT_DATA: &str = "0372ad09e23868d88a8e85519ebeee56f60eda6c5a564e8a369a4c9d8ea29087e265b5fe7e7070b506f69bd8cabf9e4272111066455e00926c0057d926a44d83fc13b21ce037b1e31f4223e3c86757d926a44d83fc13b21ce037b1e31f4223e3c867737570706f7274";

/// `support.cell`'s records witness, at its own output index of its
/// registration (`M2_WITNESS_1` in the indexer's dotcell fixtures, mainnet tx
/// 0xf20d2e96…663e): `blake2b(records)` is `DOTCELL_SUPPORT_DATA[1..33]`.
const DOTCELL_SUPPORT_WITNESS: &str = "0x7f00000010000000550000007900000041000000ed734597ab6870f7b776f2a8027ff177955199ed326d8b9f87cf746459a90bb12a1bae3b6cf42d8099d6415562f9130513ae3200ce29175aeb395eec71e81f2f01200000007a3f3bc54d2f38c95ee986d87a0d3b4d2b1265a150bb56d82ea281397247490d020000000000";

/// Seed a CKB-node-format chain holding one transaction whose output 0 is a
/// mainnet `.cell` name cell with `data` and, at its own index, the records
/// witness of `support.cell` (the one read reads a name with its records,
/// re-sync round C), plus the matching live-cell row in the domain store.
/// Returns the router and the transaction hash.
async fn dotcell_name_cell_app(data: Vec<u8>) -> (axum::Router, [u8; 32], TestCkbChain) {
    dotcell_name_cell_app_locked_by(data, ckb_types::core::ScriptHashType::Type).await
}

/// The `.cell` name cell, its Account Lock's code hash by `lock_by`.
async fn dotcell_name_cell_app_locked_by(
    data: Vec<u8>,
    lock_by: ckb_types::core::ScriptHashType,
) -> (axum::Router, [u8; 32], TestCkbChain) {
    dotcell_name_cell_app_with(data, lock_by, None).await
}

/// [`dotcell_name_cell_app_locked_by`]; `unreadable`: the cell is one the
/// read refuses, and the store holds what both sync paths write for it,
/// its unreadable-protocol marker, and no identity row (lane "protocol
/// drift", U: the cell page holds the read to that record).
async fn dotcell_name_cell_app_with(
    data: Vec<u8>,
    lock_by: ckb_types::core::ScriptHashType,
    unreadable: Option<ckbadger_store::UnreadableProtocolMarker>,
) -> (axum::Router, [u8; 32], TestCkbChain) {
    use ckb_types::bytes::Bytes;
    use ckb_types::core::{Capacity, ScriptHashType, TransactionBuilder};
    use ckb_types::packed;
    use ckb_types::prelude::*;

    let script = |code_hash: &str, by: ScriptHashType, args: &[u8]| {
        let code_hash: [u8; 32] = hex::decode(code_hash).unwrap().try_into().unwrap();
        packed::Script::new_builder()
            .code_hash(packed::Byte32::new(code_hash))
            .hash_type(by.into())
            .args(Bytes::from(args.to_vec()).pack())
            .build()
    };
    let namespace = hex::decode(DOTCELL_NAMESPACE_ARGS_MAINNET).unwrap();
    let output = packed::CellOutput::new_builder()
        .capacity(Capacity::shannons(240_00000000).pack())
        .lock(script(DOTCELL_ACCOUNT_LOCK_MAINNET, lock_by, &[]))
        .type_(
            Some(script(
                DOTCELL_ACCOUNT_TYPE_MAINNET,
                ScriptHashType::Type,
                &namespace,
            ))
            .pack(),
        )
        .build();
    let data_size = data.len() as i32;
    let tx = TransactionBuilder::default()
        .output(output)
        .output_data(Bytes::from(data.clone()).pack())
        .witness(Bytes::from(hex::decode(&DOTCELL_SUPPORT_WITNESS[2..]).unwrap()).pack())
        .build();
    let tx_hash: [u8; 32] = tx.hash().unpack();
    let block = ckb_types::core::BlockBuilder::default()
        .number(123u64.pack())
        .epoch(ckb_types::core::EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(tx)
        .build();
    let chain = seed_ckb_chain(&[block]);

    let store = test_store();
    let mut batch = StoreBatch::new(store.as_ref());
    let mut indexed = dotcell_name_cell_info(data_size);
    indexed.lock_hash_type = i16::from(lock_by as u8);
    indexed.data_hash = Some(fixture_data_hash(&data).try_into().unwrap());
    batch.put_cell(&tx_hash, 0, &indexed, 123);
    if let Some(marker) = unreadable {
        batch.put_unreadable_protocol_outpoint(&tx_hash, 0, &marker);
    }
    // The identity row the indexer writes for the name `support.cell`: an
    // indexed name cell's display (as on the transaction page) requires it.
    if unreadable.is_none() {
        batch.put_identity(
            &ckbadger_store::types::derive_dotcell_id("support"),
            &IdentityEntry {
                unread: None,
                standard: IdentityStandard::DotCell,
                owner_lock_hash: None,
                name: Some("support.cell".into()),
                is_live: true,
                created_at_block: 123,
                created_at_tx: tx_hash.to_vec(),
                extra: IdentityExtra::DotCell {
                    label: "support".into(),
                    namespace_args: namespace.as_slice().try_into().unwrap(),
                    first_byte: 3,
                    expired_at: 0,
                    owner: ckbadger_store::types::ParticipantId::LockPrefix([0; 20]),
                    manager: ckbadger_store::types::ParticipantId::LockPrefix([0; 20]),
                    next_id: [0; 20],
                    records_hash: [0; 32],
                    records: vec![],
                    parent_id: None,
                },
            },
        );
    }
    batch.commit().unwrap();
    seed_cell_transaction(&store, &tx_hash, 123, 1);
    seed_block_headers_at(&store, &[(123, 1_700_000_000_000)]);

    let config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    (create_router(config).await, tx_hash, chain)
}

/// The first test that walks the whole direct-read path: cell bytes from the
/// CKB node store → `analyze_cell_data` → the `.cell` Layer-0 decode.
#[tokio::test]
async fn test_cell_detail_decodes_dotcell_name_from_ckb_store() {
    let data = hex::decode(DOTCELL_SUPPORT_DATA).unwrap();
    assert_eq!(data.len(), 105);
    let (app, tx_hash, _chain) = dotcell_name_cell_app(data).await;

    let (status, json) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx_hash))).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(
        json["dataAnalysis"]["deterministic"]["kind"],
        "dotcell_name"
    );
    let segments = json["dataAnalysis"]["deterministic"]["segments"]
        .as_array()
        .expect("segments");
    assert_eq!(segments.len(), 7);
    assert_eq!(segments[6]["label"], "label");
    assert!(
        segments[6]["humanValue"]
            .as_str()
            .unwrap()
            .starts_with("support.cell"),
        "got {}",
        segments[6]
    );
    assert_eq!(json["protocolScript"]["lock"], "dotcell-account-lock");
    assert_eq!(json["protocolScript"]["type"], "dotcell-account");
}

/// Seal kinds (A0-1): a `.cell` name cell's page serves the class the
/// transaction page gives it — `typeCellType` `dotcell-account` and the
/// identity display named from its own bytes (the mainnet `support.cell`
/// id) — beside the burn marker `cellType`, which a name cell has not.
#[tokio::test]
async fn test_cell_detail_classes_a_dotcell_name_cell_as_an_identity() {
    let (app, tx_hash, _chain) =
        dotcell_name_cell_app(hex::decode(DOTCELL_SUPPORT_DATA).unwrap()).await;
    let (status, json) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx_hash))).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["typeCellType"], "dotcell-account");
    assert_eq!(json["display"]["kind"], "identity");
    assert_eq!(json["display"]["standard"], "dotcell");
    assert_eq!(json["display"]["name"], "support.cell");
    assert_eq!(
        json["display"]["id"],
        "0x62d71147ac82b83c8531126cacb0d2f072bfd94a"
    );
    assert!(json.get("cellType").is_none(), "got {json}");
}

/// Re-pinned in re-sync round C (rule 7: a Cells Account cell the one read
/// cannot read is an ordinary cell, stored as one by both sync paths with
/// the unindexed-protocol marker). It was
/// `test_cell_detail_undecodable_dotcell_data_is_an_internal_error`, which
/// pinned a 500 naming the out point and "need>=98" for a 97-byte Cells
/// Account cell ("cannot have been stored by the indexer"). Now the page
/// answers 200 with no display and no `.cell` decode.
#[tokio::test]
async fn test_cell_detail_of_an_undecodable_dotcell_cell_is_an_ordinary_cell() {
    use ckbadger_store::unread::{protocol_code, reason_code};
    let mut data = hex::decode(DOTCELL_SUPPORT_DATA).unwrap();
    data.truncate(97);
    // The store holds the marker both sync paths write for this cell (the
    // fixture wrote none before lane "protocol drift", U, whose cell page
    // holds the read to the store's record).
    let marker = ckbadger_store::UnreadableProtocolMarker::new(
        protocol_code::DOTCELL_NAME,
        reason_code::DOTCELL_DATA_TOO_SHORT,
        97,
    )
    .unwrap();
    let (app, tx_hash, _chain) =
        dotcell_name_cell_app_with(data, ckb_types::core::ScriptHashType::Type, Some(marker)).await;

    let (status, json) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx_hash))).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert!(json["display"].is_null(), "got {}", json["display"]);
    assert!(
        json["dataAnalysis"]["deterministic"].is_null(),
        "got {}",
        json["dataAnalysis"]
    );
    assert_eq!(json["protocolScript"]["type"], "dotcell-account");
    // Re-pinned (lane "protocol drift", V): the store keeps the length the
    // read found, not the header length it needed, which is the layout's of
    // the first byte (98 under layout 3, 122 under layout 4); the words the
    // API answers from the store say the length alone (it was "len=97
    // need>=98", while the read knew layout 3 alone).
    assert_eq!(
        json["unreadable"]["reason"],
        "dotcell name data too short: len=97"
    );
}

#[tokio::test]
async fn test_dead_cell_exposes_consumer_metadata_in_cell_and_graph() {
    use ckb_types::{
        core::{BlockBuilder, TransactionBuilder},
        packed,
        prelude::*,
    };
    let store = test_store();
    let tx_hash = vec![0xab; 32];
    let output_index = 0i16;
    let consumed_by_tx = vec![0xcd; 32];

    let mut batch = StoreBatch::new(store.as_ref());
    // Consumed by `consumed_by_tx`, indexed at (456, 0) below.
    batch.put_consumed_cell(
        &tx_hash,
        output_index,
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
        456,
        0,
    );
    // graph route requires creating tx location to exist
    batch.put_tx_hash_map(&tx_hash, 123, 0);
    batch.commit().unwrap();
    seed_cell_transaction(&store, &tx_hash, 123, 1);
    seed_cell_transaction(&store, &consumed_by_tx, 456, 1);
    seed_block_headers_at(
        &store,
        &[(123, 1_700_000_000_000), (456, 1_700_000_060_000)],
    );

    let input = packed::CellInput::new_builder()
        .previous_output(
            packed::OutPoint::new_builder()
                .tx_hash(packed::Byte32::from_slice(&tx_hash).unwrap())
                .index(0u32.pack())
                .build(),
        )
        .build();
    let spending = TransactionBuilder::default()
        .input(input)
        .output(packed::CellOutput::default())
        .output_data(Vec::<u8>::new().pack())
        .build()
        .fake_hash(packed::Byte32::from_slice(&consumed_by_tx).unwrap());
    let original_output = packed::CellOutput::new_builder()
        .capacity(100_00000000u64.pack())
        .lock(
            packed::Script::new_builder()
                .code_hash(packed::Byte32::from_slice(&[0x22; 32]).unwrap())
                .hash_type(ckb_types::core::ScriptHashType::Type.into())
                .args(ckb_types::bytes::Bytes::from(vec![0x33; 20]).pack())
                .build(),
        )
        .build();
    let original = TransactionBuilder::default()
        .output(original_output)
        .output_data(Vec::<u8>::new().pack())
        .build()
        .fake_hash(packed::Byte32::from_slice(&tx_hash).unwrap());
    let chain = seed_ckb_chain(&[
        BlockBuilder::default()
            .number(123u64.pack())
            .epoch(ckb_types::core::EpochNumberWithFraction::new(1, 0, 1000).pack())
            .transaction(original)
            .build(),
        BlockBuilder::default()
            .number(456u64.pack())
            .epoch(ckb_types::core::EpochNumberWithFraction::new(1, 0, 1000).pack())
            .transaction(spending)
            .build(),
    ]);

    let config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    let app = create_router(config).await;
    let tx_hash_hex = format!("0x{}", hex::encode(&tx_hash));
    let consumed_by_tx_hex = format!("0x{}", hex::encode(&consumed_by_tx));

    let cell_request = Request::builder()
        .uri(format!("/api/v1/cells/{}/{}", tx_hash_hex, output_index))
        .body(Body::empty())
        .unwrap();
    let cell_response = app.clone().oneshot(cell_request).await.unwrap();
    assert_eq!(cell_response.status(), StatusCode::OK);
    let cell_body = cell_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let cell_json: serde_json::Value = serde_json::from_slice(&cell_body).unwrap();
    write_redesign_fixture("cell-spent", &cell_json);
    assert_eq!(cell_json["status"], "dead");
    assert_eq!(cell_json["consumedAtBlock"], serde_json::Value::from(456));
    assert_eq!(cell_json["consumingInputIndex"], 0);
    assert_eq!(cell_json["lifetimeMs"], 60_000);
    // SC-C9: the epoch of the creating block, from its indexed header.
    assert_eq!(
        cell_json["createdEpoch"],
        serde_json::json!({ "number": 1, "index": 0, "length": 1800 })
    );
    // SC-C6: the data hash a script would reference (CKB defines the empty
    // data's hash as 32 zero bytes).
    assert_eq!(cell_json["dataHash"], format!("0x{}", "00".repeat(32)));
    assert_eq!(
        cell_json["consumedByTx"],
        serde_json::Value::from(consumed_by_tx_hex.clone())
    );

    let graph_request = Request::builder()
        .uri(format!(
            "/api/v1/graph/cell/{}/{}?depth=1",
            tx_hash_hex, output_index
        ))
        .body(Body::empty())
        .unwrap();
    let graph_response = app.oneshot(graph_request).await.unwrap();
    assert_eq!(graph_response.status(), StatusCode::OK);
    let graph_body = graph_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let graph_json: serde_json::Value = serde_json::from_slice(&graph_body).unwrap();

    let links = graph_json["links"].as_array().unwrap();
    assert!(links.iter().any(|link| {
        link["linkType"] == "consumed_by" && link["source"] == format!("cell-{}-{}", tx_hash_hex, 0)
    }));

    let nodes = graph_json["nodes"].as_array().unwrap();
    assert!(nodes
        .iter()
        .any(|node| node["data"]["hash"] == consumed_by_tx_hex));
}

// ---------------------------------------------------------------------------
// cells/by-script: per-form indexes and script_kind=both pagination
// ---------------------------------------------------------------------------

/// Insert a live cell plus its cell-by-code index rows, mirroring the indexer
/// write path so `cells/by-script` reads the same key shape production writes.
#[allow(clippy::too_many_arguments)]
fn insert_by_script_cell(
    store: &Arc<CkbadgerStore>,
    tx_hash: &[u8],
    created_at_block: i64,
    lock_code_hash: &[u8],
    lock_hash_type: i16,
    type_code_hash: Option<&[u8]>,
    type_hash_type: Option<i16>,
) {
    let cell = LiveCellInfo {
        capacity: 100_00000000,
        lock_code_hash: lock_code_hash.to_vec().try_into().unwrap(),
        lock_hash_type,
        lock_args: vec![],
        type_code_hash: (type_code_hash.map(|h| h.to_vec())).map(|hash| hash.try_into().unwrap()),
        type_hash_type,
        type_args: type_code_hash.map(|_| vec![]),
        data_size: 0,
        udt_amount: None,
        data_hash: None,
    };

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(tx_hash, 0, &cell, created_at_block);
    batch.put_cell_by_lock_code(
        lock_code_hash,
        lock_hash_type as u8,
        created_at_block,
        tx_hash,
        0,
    );
    if let (Some(type_code_hash), Some(type_hash_type)) = (type_code_hash, type_hash_type) {
        batch.put_cell_by_type_code(
            type_code_hash,
            type_hash_type as u8,
            created_at_block,
            tx_hash,
            0,
        );
    }
    batch.commit().unwrap();
}

async fn fetch_by_script(
    app: &axum::Router,
    code_hash: &[u8],
    hash_type: &str,
    script_kind: &str,
    limit: usize,
    cursor: Option<&str>,
) -> (StatusCode, serde_json::Value) {
    let mut uri = format!(
        "/api/v1/cells/by-script?code_hash=0x{}&hash_type={}&script_kind={}&limit={}",
        hex::encode(code_hash),
        hash_type,
        script_kind,
        limit
    );
    if let Some(cursor) = cursor {
        uri.push_str(&format!("&cursor={}", cursor));
    }
    let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json = if body.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    (status, json)
}

#[tokio::test]
async fn test_cells_by_script_sparse_form_is_isolated_from_dense_sibling() {
    // Same code_hash bytes used by a dense `type` form (8 live cells) and a
    // sparse `data` form (1 live cell). Each query must read only its own
    // form's index range: rows, total, and cursor semantics all per-form.
    let store = test_store();
    seed_genesis_baseline(&store);

    let code_hash = vec![0x9b; 32];

    for i in 0..8u8 {
        insert_by_script_cell(
            &store,
            &[0x10 + i; 32],
            100 + i as i64,
            &code_hash,
            1,
            None,
            None,
        );
    }
    insert_by_script_cell(&store, &[0xd1; 32], 200, &code_hash, 0, None, None);

    store
        .put_script_reference_info_direct(
            1,
            &code_hash,
            &ScriptReferenceInfo {
                reference_hash: code_hash.clone(),
                hash_type: 1,
                lock_cells_count: 8,
                lock_live_cells_count: 8,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_reference_info_direct(
            0,
            &code_hash,
            &ScriptReferenceInfo {
                reference_hash: code_hash.clone(),
                hash_type: 0,
                lock_cells_count: 1,
                lock_live_cells_count: 1,
                ..Default::default()
            },
        )
        .unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    // Sparse form: one row, one total — the dense sibling never leaks in.
    let (status, json) = fetch_by_script(&app, &code_hash, "data", "lock", 20, None).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["total"], 1);
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["txHash"], format!("0x{}", hex::encode([0xd1; 32])));
    assert!(data[0]["address"].as_str().is_some());
    assert_eq!(data[0]["commonKnowledgeSize"], "4100000000");
    assert_eq!(
        data[0]["commonKnowledgeSizeBreakdown"]["lockScriptBytes"],
        33
    );
    assert!(data[0]["typeHashType"].is_null());
    assert_eq!(data[0]["createdAtBlock"], 200);
    assert_eq!(json["hasMore"], false);
    assert!(json["nextCursor"].is_null());

    // Dense form: exact per-form pagination, every row exactly once.
    let mut seen: Vec<String> = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..10 {
        let (status, json) =
            fetch_by_script(&app, &code_hash, "type", "lock", 3, cursor.as_deref()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["total"], 8);
        for cell in json["data"].as_array().unwrap() {
            seen.push(cell["txHash"].as_str().unwrap().to_string());
            assert_eq!(cell["matchedScriptKind"], "lock");
            assert_eq!(cell["typeHashType"], serde_json::Value::Null);
        }
        match json["nextCursor"].as_str() {
            Some(next) => cursor = Some(next.to_string()),
            None => break,
        }
    }
    let expected: Vec<String> = (0..8u8)
        .map(|i| format!("0x{}", hex::encode([0x10 + i; 32])))
        .collect();
    assert_eq!(
        seen, expected,
        "dense form paginates exactly, no duplicates"
    );
}

#[tokio::test]
async fn test_cells_by_script_type_reference_does_not_alias_sibling_anchor() {
    let store = test_store();
    seed_genesis_baseline(&store);
    let anchor_a = vec![0xa1; 32];
    let anchor_b = vec![0xb2; 32];
    for (anchor, count, first) in [(&anchor_a, 3u8, 0x10u8), (&anchor_b, 2, 0x20)] {
        store
            .put_script_reference_info_direct(
                1,
                anchor,
                &ScriptReferenceInfo {
                    reference_hash: anchor.clone(),
                    hash_type: 1,
                    lock_cells_count: i64::from(count),
                    lock_live_cells_count: i64::from(count),
                    ..Default::default()
                },
            )
            .unwrap();
        for offset in 0..count {
            insert_by_script_cell(
                &store,
                &[first + offset; 32],
                100 + i64::from(offset),
                anchor,
                1,
                None,
                None,
            );
        }
    }
    let app = create_router(test_config(store)).await;
    let (status, first) = fetch_by_script(&app, &anchor_b, "type", "lock", 1, None).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["total"], 2);
    assert_eq!(
        first["data"][0]["txHash"],
        format!("0x{}", hex::encode([0x20; 32]))
    );
    let cursor = first["nextCursor"].as_str().unwrap();
    let (status, next) = fetch_by_script(&app, &anchor_b, "type", "lock", 1, Some(cursor)).await;
    assert_eq!(status, StatusCode::OK, "{next}");
    assert_eq!(
        next["data"][0]["txHash"],
        format!("0x{}", hex::encode([0x21; 32]))
    );
    assert!(next["nextCursor"].is_null());
}

#[tokio::test]
async fn test_cells_by_script_both_paginates_the_full_lock_type_union() {
    // script_kind=both must enumerate the deduplicated union of the lock-form
    // and type-form cells across pages: lock rows first, then type-only rows,
    // with a phase-composite cursor. The cell matching on both sides appears
    // exactly once, and `total` is omitted because the deduplicated count is
    // not available from the per-form counters.
    let store = test_store();
    seed_genesis_baseline(&store);

    let code_hash = vec![0x9b; 32];
    let other_code_hash = vec![0x33; 32];

    // Lock-form cells.
    let lock_only: Vec<[u8; 32]> = (0..3u8).map(|i| [0x41 + i; 32]).collect();
    for (i, tx_hash) in lock_only.iter().enumerate() {
        insert_by_script_cell(&store, tx_hash, 100 + i as i64, &code_hash, 1, None, None);
    }
    // Cell matching on BOTH sides — must not be emitted twice.
    let both_tx = [0x51; 32];
    insert_by_script_cell(
        &store,
        &both_tx,
        110,
        &code_hash,
        1,
        Some(&code_hash),
        Some(1),
    );
    // Type-only cells (different lock code hash).
    let type_only: Vec<[u8; 32]> = (0..2u8).map(|i| [0x61 + i; 32]).collect();
    for (i, tx_hash) in type_only.iter().enumerate() {
        insert_by_script_cell(
            &store,
            tx_hash,
            120 + i as i64,
            &other_code_hash,
            1,
            Some(&code_hash),
            Some(1),
        );
    }

    store
        .put_script_reference_info_direct(
            1,
            &code_hash,
            &ScriptReferenceInfo {
                reference_hash: code_hash.clone(),
                hash_type: 1,
                lock_cells_count: 4,
                lock_live_cells_count: 4,
                type_cells_count: 3,
                type_live_cells_count: 3,
                ..Default::default()
            },
        )
        .unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let mut seen: Vec<String> = Vec::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0;
    loop {
        let (status, json) =
            fetch_by_script(&app, &code_hash, "type", "both", 2, cursor.as_deref()).await;
        assert_eq!(status, StatusCode::OK, "both-mode cursor must be accepted");
        assert!(
            json.get("total").is_none() || json["total"].is_null(),
            "script_kind=both omits total: {json}"
        );
        for cell in json["data"].as_array().unwrap() {
            seen.push(cell["txHash"].as_str().unwrap().to_string());
        }
        pages += 1;
        assert!(pages < 10, "pagination must terminate");
        match json["nextCursor"].as_str() {
            Some(next) => cursor = Some(next.to_string()),
            None => {
                assert_eq!(json["hasMore"], false);
                break;
            }
        }
    }

    let mut deduped = seen.clone();
    deduped.sort();
    deduped.dedup();
    assert_eq!(
        deduped.len(),
        seen.len(),
        "no row is returned twice: {seen:?}"
    );

    let mut expected: Vec<String> = lock_only
        .iter()
        .chain(std::iter::once(&both_tx))
        .chain(type_only.iter())
        .map(|tx_hash| format!("0x{}", hex::encode(tx_hash)))
        .collect();
    expected.sort();
    assert_eq!(
        deduped, expected,
        "both mode enumerates the full lock/type union"
    );
}

#[tokio::test]
async fn test_cells_by_script_rejects_cursors_from_another_form() {
    // A cursor is a key inside one (code_hash, hash_type) form. Replaying it
    // against a different form would silently page the wrong range.
    let store = test_store();
    seed_genesis_baseline(&store);

    let code_hash = vec![0x9b; 32];
    for i in 0..3u8 {
        insert_by_script_cell(
            &store,
            &[0x71 + i; 32],
            100 + i as i64,
            &code_hash,
            1,
            None,
            None,
        );
    }
    store
        .put_script_reference_info_direct(
            1,
            &code_hash,
            &ScriptReferenceInfo {
                reference_hash: code_hash.clone(),
                hash_type: 1,
                lock_cells_count: 3,
                lock_live_cells_count: 3,
                ..Default::default()
            },
        )
        .unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let (status, json) = fetch_by_script(&app, &code_hash, "type", "lock", 1, None).await;
    assert_eq!(status, StatusCode::OK);
    let cursor = json["nextCursor"].as_str().unwrap().to_string();

    // Same cursor, different hash_type form.
    let (status, _) = fetch_by_script(&app, &code_hash, "data", "lock", 1, Some(&cursor)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Composite cursor is required in both mode.
    let (status, _) = fetch_by_script(&app, &code_hash, "type", "both", 1, Some(&cursor)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // ...and a phase-composite cursor is accepted.
    let (status, _) = fetch_by_script(
        &app,
        &code_hash,
        "type",
        "both",
        1,
        Some(&format!("lock:{}", cursor)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

/// Five type-form lock cells (two share block 102) plus a sibling data-form
/// row, with the per-form counter the route checks its first page against.
async fn by_script_order_app() -> (axum::Router, Vec<u8>) {
    let store = test_store();
    seed_genesis_baseline(&store);
    let code_hash = vec![0x9b; 32];
    for (tx_byte, block) in [
        (0x51u8, 100i64),
        (0x52, 101),
        (0x53, 102),
        (0x54, 102),
        (0x55, 103),
    ] {
        insert_by_script_cell(&store, &[tx_byte; 32], block, &code_hash, 1, None, None);
    }
    insert_by_script_cell(&store, &[0x61; 32], 900, &code_hash, 0, None, None);
    store
        .put_script_reference_info_direct(
            1,
            &code_hash,
            &ScriptReferenceInfo {
                reference_hash: code_hash.clone(),
                hash_type: 1,
                lock_cells_count: 5,
                lock_live_cells_count: 5,
                ..Default::default()
            },
        )
        .unwrap();
    let app = create_router(test_config(store)).await;
    (app, code_hash)
}

fn by_script_rows(json: &serde_json::Value) -> Vec<(String, i64)> {
    json["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|cell| {
            (
                cell["txHash"].as_str().unwrap().to_string(),
                cell["createdAtBlock"].as_i64().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn test_cells_by_script_order_desc_pages_newest_block_first() {
    // Lane S (script page "Newest cells"): order=desc reads the same form's
    // rows backwards — newest block first, cursor continuing below the last
    // key, every row once, the same total as asc.
    let (app, code_hash) = by_script_order_app().await;
    let base = format!(
        "/cells/by-script?code_hash=0x{}&hash_type=type&script_kind=lock",
        hex::encode(&code_hash)
    );

    let (status, asc) = get_json(&app, &format!("{base}&limit=10")).await;
    assert_eq!(status, StatusCode::OK, "{asc}");
    let (status, explicit_asc) = get_json(&app, &format!("{base}&limit=10&order=asc")).await;
    assert_eq!(status, StatusCode::OK, "{explicit_asc}");
    assert_eq!(asc, explicit_asc, "order=asc is today's default, unchanged");

    let mut expected = by_script_rows(&asc);
    expected.reverse();
    assert_eq!(expected[0].1, 103);

    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..10 {
        let uri = match &cursor {
            Some(c) => format!("{base}&limit=2&order=desc&cursor={c}"),
            None => format!("{base}&limit=2&order=desc"),
        };
        let (status, page) = get_json(&app, &uri).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(
            page["total"], 5,
            "the per-form total does not depend on order"
        );
        for cell in page["data"].as_array().unwrap() {
            assert_eq!(cell["matchedScriptKind"], "lock");
        }
        seen.extend(by_script_rows(&page));
        match page["nextCursor"].as_str() {
            Some(next) => cursor = Some(next.to_string()),
            None => break,
        }
    }
    assert_eq!(seen, expected, "desc pages = asc reversed, no row twice");
    assert!(
        seen.iter()
            .all(|(tx, _)| tx != &format!("0x{}", hex::encode([0x61; 32]))),
        "the sibling data form never leaks in"
    );
}

#[tokio::test]
async fn test_cells_by_script_rejects_an_unknown_order_and_desc_over_both() {
    let (app, code_hash) = by_script_order_app().await;
    let base = format!(
        "/cells/by-script?code_hash=0x{}&hash_type=type",
        hex::encode(&code_hash)
    );
    for bad in ["newest", "DESC", ""] {
        let (status, json) = get_json(&app, &format!("{base}&script_kind=lock&order={bad}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "order={bad:?} → {json}");
        assert!(
            json.to_string().contains("asc or desc"),
            "order={bad:?} names the two values: {json}"
        );
    }
    // `both` is enumerated lock phase, then type phase: not by block, so a
    // newest-first `both` list would be a lie.
    let (status, json) = get_json(&app, &format!("{base}&script_kind=both&order=desc")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    assert!(
        json.to_string().contains("script_kind=lock or type"),
        "{json}"
    );
    // ...while asc over both keeps working as before.
    let (status, json) = get_json(&app, &format!("{base}&script_kind=both&order=asc")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
}

// ---------------------------------------------------------------------------
// R4-E bug 2: /addresses/{lock_hash} must resolve its lock script through
// CF_LOCK_SCRIPTS (`get_lock_script`), the same single path every other handler
// uses. It used to derive the script from one *live* cell, so any fully spent
// address (completed DAO withdrawers, emptied wallets) reported
// `address: null` and no `lockScript` even though the script is stored.
// ---------------------------------------------------------------------------

/// secp256k1_blake160_sighash_all code hash + args with an externally verified
/// mainnet address (see `crates/api/src/utils/address.rs` tests).
fn known_secp_lock() -> (Vec<u8>, Vec<u8>, &'static str) {
    (
        hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8").unwrap(),
        hex::decode("b39bbc0b3673c7d36450bc14cfcdad2d559c6c64").unwrap(),
        "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqdnnw7qkdnnclfkg59uzn8umtfd2kwxceqxwquc4",
    )
}

#[tokio::test]
async fn test_get_address_resolves_lock_script_with_zero_live_cells() {
    let store = test_store();
    let (code_hash, args, expected_address) = known_secp_lock();
    let lock_hash = compute_script_hash(&code_hash, 1, &args);

    let mut batch = StoreBatch::new(store.as_ref());
    // Address with history but every cell spent: no live cell, lock script stored.
    batch.put_lock_script(
        &lock_hash,
        &ckbadger_store::types::LockScriptEntry {
            code_hash: code_hash.clone(),
            hash_type: 1,
            args: args.clone(),
        },
    );
    batch.put_addr_balance(
        &lock_hash,
        &ckbadger_store::types::AddressBalance {
            balance: 0,
            used_capacity: 0,
            live_cells_count: 0,
            total_cells_count: 3,
            txs_count: 3,
            cellbase_txs_count: 0,
            first_seen_block: 10,
            first_seen_tx_idx: 0,
            last_activity_block: 90,
            last_activity_tx_idx: 0,
        },
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/addresses/0x{}", hex::encode(&lock_hash))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["liveCellsCount"], 0);
    assert_eq!(json["transactionsCount"], 3);
    assert_eq!(
        json["address"],
        serde_json::Value::String(expected_address.to_string()),
        "fully spent address must still resolve from CF_LOCK_SCRIPTS, got {}",
        json["address"]
    );
    assert_eq!(
        json["lockScript"]["codeHash"],
        format!("0x{}", hex::encode(&code_hash))
    );
    assert_eq!(json["lockScript"]["hashType"], "type");
    assert_eq!(
        json["lockScript"]["args"],
        format!("0x{}", hex::encode(&args))
    );
}

#[tokio::test]
async fn test_get_address_keeps_exact_hash_type_for_live_address() {
    // Control: an address that still has live cells resolves identically, and the
    // stored hash_type (data1 == 2) is reported exactly, never a canonical guess.
    let store = test_store();
    let code_hash = [0x9c; 32];
    let args = vec![0x44; 20];
    let lock_hash = compute_script_hash(&code_hash, 2, &args);
    let expected_address =
        ckbadger_common::script_to_address(&code_hash, 2, &args, "mainnet").unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_lock_script(
        &lock_hash,
        &ckbadger_store::types::LockScriptEntry {
            code_hash: code_hash.to_vec(),
            hash_type: 2,
            args: args.clone(),
        },
    );
    batch.put_cell(
        &[0x51; 32],
        0,
        &LiveCellInfo {
            capacity: 200_00000000,
            lock_code_hash: code_hash,
            lock_hash_type: 2,
            lock_args: args.clone(),
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        },
        77,
    );
    batch.put_cell_by_lock(&lock_hash, 77, &[0x51; 32], 0);
    batch.put_addr_balance(
        &lock_hash,
        &ckbadger_store::types::AddressBalance {
            balance: 200_00000000,
            used_capacity: 61_00000000,
            live_cells_count: 1,
            total_cells_count: 1,
            txs_count: 1,
            cellbase_txs_count: 0,
            first_seen_block: 77,
            first_seen_tx_idx: 0,
            last_activity_block: 77,
            last_activity_tx_idx: 0,
        },
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/addresses/0x{}", hex::encode(&lock_hash))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["liveCellsCount"], 1);
    assert_eq!(json["balance"], "20000000000");
    assert_eq!(
        json["address"],
        serde_json::Value::String(expected_address),
        "live address must resolve, got {}",
        json["address"]
    );
    assert_eq!(json["lockScript"]["hashType"], "data1");
}

#[tokio::test]
async fn test_get_address_fails_fast_on_invalid_stored_hash_type() {
    // 0/1/2/4 are the only hash_type values CKB consensus allows. Anything else in
    // CF_LOCK_SCRIPTS is a store corruption: report it instead of rendering a guess.
    let store = test_store();
    let code_hash = vec![0x8d; 32];
    let args = vec![0x66; 20];
    let lock_hash = vec![0xBE; 32];

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_lock_script(
        &lock_hash,
        &ckbadger_store::types::LockScriptEntry {
            code_hash,
            hash_type: 3,
            args,
        },
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/addresses/0x{}", hex::encode(&lock_hash))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let message = json["message"].as_str().unwrap_or_default();
    assert!(
        message.contains(&hex::encode(&lock_hash)) && message.contains("hash_type"),
        "error must name the lock hash and the bad hash_type, got {message}"
    );
}

// ---------------------------------------------------------------------------
// R4-G item 2: the `/cells/{tx_hash}/{index}` detail handler carried the same
// class of silent guard 288730bb removed from `get_address` in this module — a
// local `_ => "data"` hash_type fallback, `type_hash_type.unwrap_or(1)`, and
// `script_to_address(...).ok()`. Each rendered a plausible guess over corrupt
// stored state instead of reporting it.
// ---------------------------------------------------------------------------

/// A live cell whose fields the individual tests perturb.
fn cell_with(lock_hash_type: i16, type_hash_type: Option<i16>) -> LiveCellInfo {
    let lock_code_hash = [0x22; 32];
    let lock_args = vec![0x33; 20];
    let type_code_hash = [0x55; 32];
    let type_args = vec![0xaa, 0xbb];
    LiveCellInfo {
        capacity: 200_00000000,
        lock_code_hash,
        lock_hash_type,
        lock_args,
        type_code_hash: Some(type_code_hash),
        type_hash_type,
        type_args: Some(type_args),
        data_size: 42,
        udt_amount: None,
        data_hash: Some((fixture_data_hash(&[0; 42])).try_into().unwrap()),
    }
}

async fn get_cell_json(tx_hash: &[u8], cell: LiveCellInfo) -> (StatusCode, serde_json::Value) {
    let store = test_store();
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(tx_hash, 1, &cell, 123);
    batch.commit().unwrap();

    // The node side is built from `cell` itself: a payload the store refuses
    // to decode must still reach the endpoint, which reports it.
    let config = cell_bytes_config_for(store, tx_hash, 1, vec![0; 42], &cell, None, None);
    let app = create_router(config).await;
    get_json(&app, &format!("/cells/0x{}/1", hex::encode(tx_hash))).await
}

#[tokio::test]
async fn cell_detail_rejects_double_live_and_consumed_markers() {
    let store = test_store();
    let tx = vec![0xd4; 32];
    let cell = cell_with(1, Some(1));
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(&tx, 0, &cell, 123);
    batch.put_consumed_cell(&tx, 0, &cell, 123, 456, 0);
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, body) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(body["message"]
        .as_str()
        .unwrap()
        .contains("both live and consumed canonical markers"));
}

#[tokio::test]
async fn cell_detail_missing_outpoint_is_not_found() {
    let store = test_store();
    let app = create_router(test_config(store)).await;
    let (status, _) = get_json(&app, &format!("/cells/0x{}/0", hex::encode([0xfa; 32]))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn cell_detail_rejects_a_consumer_position_without_a_transaction() {
    let store = test_store();
    let tx = vec![0xd6; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    // The consumed marker points at (456, 3); no transaction is indexed there.
    batch.put_consumed_cell(&tx, 0, &cell_with(1, Some(1)), 123, 456, 3);
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, body) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(&tx))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(
        body["message"].as_str().unwrap().contains(&format!(
            "consumed_cells row of item=0x{0} outpoint=0x{0}:0 points at block=456, tx_idx=3, \
                 which has no tx_index row",
            hex::encode(&tx)
        )),
        "{body}"
    );
}

#[tokio::test]
async fn cell_detail_rejects_same_block_consumer_before_creation() {
    let store = test_store();
    let tx = vec![0xd7; 32];
    let consumer = vec![0xd8; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    // Consumed by `consumer` at (123, 0), before the creating tx at (123, 1).
    batch.put_consumed_cell(&tx, 0, &cell_with(1, Some(1)), 123, 123, 0);
    for (hash, index) in [(&consumer, 0), (&tx, 1)] {
        batch.put_tx_hash_map(hash, 123, index);
        batch.put_tx_index(
            123,
            index,
            &TxIndexEntry {
                tx_hash: hash.as_slice().try_into().unwrap(),
                is_cellbase: false,
                timestamp: 1_700_000_000_000,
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
    let app = create_router(test_config(store)).await;
    let (status, body) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(
        body["message"].as_str().unwrap().contains("consumer order"),
        "{body}"
    );
}

#[tokio::test]
async fn test_get_cell_fails_fast_on_invalid_stored_lock_hash_type() {
    // 0/1/2/4 are the only hash_type values CKB consensus allows; 3 in the store
    // is corruption. It used to render as "data" — a valid-looking lie.
    let tx_hash = vec![0xc1; 32];
    let (status, json) = get_cell_json(&tx_hash, cell_with(3, Some(1))).await;

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "got {json}");
    let message = json["message"].as_str().unwrap_or_default();
    assert!(
        message.contains(&hex::encode(&tx_hash)) && message.contains("hash_type"),
        "error must name the outpoint and the bad hash_type, got {message}"
    );
}

#[tokio::test]
async fn test_get_cell_fails_fast_on_invalid_stored_type_hash_type() {
    let tx_hash = vec![0xc2; 32];
    let (status, json) = get_cell_json(&tx_hash, cell_with(1, Some(3))).await;

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "got {json}");
    let message = json["message"].as_str().unwrap_or_default();
    assert!(
        message.contains(&hex::encode(&tx_hash)) && message.contains("hash_type"),
        "error must name the outpoint and the bad hash_type, got {message}"
    );
}

#[tokio::test]
async fn test_cell_missing_its_type_hash_type_is_never_stored() {
    // A cell with a type script always has a hash_type on chain. `unwrap_or(1)`
    // silently rendered "type" for a cell the indexer stored incompletely; the
    // v2 payload is whole or refused, here at write (and at read, in
    // `ckbadger-store` `types::tests`), so the cell page can never be handed one.
    let store = test_store();
    let tx_hash = vec![0xc3; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    let error = batch
        .put_cell_payload_by_outpoint(&tx_hash, 1, &cell_with(1, None))
        .expect_err("a typed payload without its hash_type must not be stored")
        .to_string();
    assert!(
        error.contains(&hex::encode(&tx_hash)) && error.contains("hash_type=None"),
        "error must name the outpoint and the missing hash_type, got {error}"
    );
    assert!(batch.is_empty(), "nothing staged");
}

/// The [`test_get_cell_has_the_address_of_a_lock_past_the_bech32_code_length`]
/// lock (`cell_with`'s code hash 0x22 * 32, `type`, args 0x33 * 700) on
/// mainnet: 1,185 characters. From an independent BIP-350 encoder with no
/// length cap (`lane-A-bip350-reference.py` of the 2026-11-12 review's lane A).
const ARGS_700_ADDRESS: &str = "ckb1qq3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyqfnxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvenxvcedn99f";

/// RE-PINNED (A1): this was `test_get_cell_fails_fast_when_address_cannot_be_encoded`
/// and expected 500 "lock script cannot be encoded as an address" for a lock
/// its own comment called valid, because the encoder kept the `bech32` crate's
/// 1,023-character code length, which caps a full address at 599 bytes of
/// args. RFC 0021 on that limit: "Similar with BOLT, we simply remove the
/// length limit." Lock args are unbounded on chain, so every lock has an
/// address, however long: the cell page answers 200 with it. A lock that truly
/// cannot be encoded (a hash_type no CKB script has) still fails fast:
/// `test_get_cell_fails_fast_on_invalid_stored_lock_hash_type`.
#[tokio::test]
async fn test_get_cell_has_the_address_of_a_lock_past_the_bech32_code_length() {
    let tx_hash = vec![0xc4; 32];
    let mut cell = cell_with(1, Some(1));
    // Capacity and occupied follow the longer args.
    cell.lock_args = vec![0x33; 700];
    cell.capacity = 100_000_000_000;

    let (status, json) = get_cell_json(&tx_hash, cell).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["address"], ARGS_700_ADDRESS);

    // The API's own decoder takes the same address back to the same lock.
    let decoded = ckbadger_api::utils::address::parse_address_to_script(ARGS_700_ADDRESS).unwrap();
    assert_eq!(decoded.code_hash, vec![0x22; 32]);
    assert_eq!(decoded.hash_type, 1);
    assert_eq!(decoded.args, vec![0x33; 700]);
}

#[tokio::test]
async fn test_get_cell_keeps_exact_hash_types() {
    // Control (passes on both revisions): every valid hash_type renders as
    // itself, never collapsed to the "data" fallback.
    let tx_hash = vec![0xc5; 32];
    let (status, json) = get_cell_json(&tx_hash, cell_with(2, Some(4))).await;

    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["lock"]["hashType"], "data1");
    assert_eq!(json["type"]["hashType"], "data2");
    assert!(
        json["address"]
            .as_str()
            .unwrap_or_default()
            .starts_with("ckb1"),
        "a live cell always has an encodable address, got {}",
        json["address"]
    );
}

/// Review finding 9: the DAS root AccountCell (`.bit` AccountCell type, data
/// naming the all-zero account id, `expired_at = u64::MAX`) is no identity to
/// the indexer, which logs it and indexes no identity row; the cell page
/// answered 500 "malformed dotbit-account cell" for it. Its display is none,
/// like any plain cell's.
#[tokio::test]
async fn test_get_cell_of_a_dotbit_account_cell_naming_no_account_has_no_display() {
    let store = test_store();
    let tx_hash = vec![0xc6; 32];
    let mut data = vec![0x11; 32];
    data.extend_from_slice(&[0; 20]);
    data.extend_from_slice(&[0x22; 20]);
    data.extend_from_slice(&u64::MAX.to_le_bytes());
    let mut cell = cell_with(1, Some(1));
    cell.type_code_hash = Some(
        hex::decode(
            ckbadger_indexer::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID.trim_start_matches("0x"),
        )
        .unwrap()
        .try_into()
        .unwrap(),
    );
    cell.type_args = Some(vec![]);
    cell.data_size = i32::try_from(data.len()).unwrap();
    cell.data_hash = Some(fixture_data_hash(&data).try_into().unwrap());
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(&tx_hash, 1, &cell, 123);
    // Its account id is all zero: the read takes it for the DAS root, the
    // protocol's infrastructure, and both sync paths record its out point
    // with that kind (lane T, layout 15); the cell page holds the read to
    // that record (lane "protocol drift", U).
    batch.put_protocol_infrastructure_outpoint(&tx_hash, 1);
    batch.commit().unwrap();
    let config = cell_bytes_config_for(store, &tx_hash, 1, data, &cell, None, None);
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/cells/0x{}/1", hex::encode(&tx_hash))).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert!(json["display"].is_null(), "{json}");
    assert_eq!(
        json["type"]["codeHash"],
        ckbadger_indexer::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID
    );
}

/// The live DAS root AccountCell of mainnet, as the node gave it on
/// 2026-11-24 (the one of 5,865 live cells under the `.bit` AccountCell type
/// script whose account id is all zero): out point
/// `0x4eb85b95…8a28:0`, block 13,336,556 (its time from that block's
/// transaction detail), 322 CKB, the `.bit` Lock over 42 zero bytes, the
/// AccountCell type script with empty args, and 176 data bytes: a hash, the
/// all-zero id, `next`, `expired_at = u64::MAX`, then 96 bytes that are not
/// UTF-8.
const DAS_ROOT_ACCOUNT_CELL_TX: &str =
    "4eb85b95846ae41c36de9f3bf3129dcdd944bd4e9840a7c4e310fd1c58cf8a28";
const DAS_ROOT_ACCOUNT_CELL_BLOCK: (i64, i64) = (13_336_556, 1_719_460_365_043);
const DAS_ROOT_ACCOUNT_CELL_DATA: &str = "9497d5f06279e284fb4a98d565f15fdb9f9964b72dcbdec2ff9788d121fc7b720000000000000000000000000000000000000000000063c0e5d40b236bb9b6b7b5831d87e4429d5cffffffffffffffff1efc6340e3f0520d03a4af6f0dd9e152453482558358e5c79b92812654136d08b8b4ab3f45492a8942ba065938d5f065e29597aeb28941efe66e2c0d420d1a421748a38ee6f920076ba87f235f7c97137e4cf45be0af58b5f55355bc0996e7d0";
/// The `.bit` Lock's mainnet reference (`docs/metadata/scripts/bit-lock.toml`).
const DOTBIT_LOCK_CODE_HASH: &str =
    "9376c3b5811942960a846691e16e477cf43d7c7fa654067c9948dfcd09a32137";

/// The cell page of the real DAS root AccountCell (lane "rvom harvest, no
/// re-sync", round 4): it answered 500, "dotbit account name is not UTF-8:
/// bytes 80..176 of the AccountCell data", because the page's data reading
/// took the bytes after `expired_at` for the account's name. The indexer's
/// one rule (`DotbitParser::parse_account_id_from_data`) finds no account in
/// this cell and never reads those bytes; a name comes from the DAS witness.
/// So the answer states the four fields as they are, says the cell names no
/// account, and leaves the 96 bytes to the byte map as bytes no decode
/// labels. Its answer is the cell page's fixture (`CKBADGER_D4_PRODUCER_DIR`):
/// `frontend/__tests__/fixtures/cell-inventory/dotbit-das-root.json`.
#[tokio::test]
async fn test_get_cell_of_the_mainnet_das_root_account_cell_states_its_bytes() {
    let store = test_store();
    let tx_hash = hex::decode(DAS_ROOT_ACCOUNT_CELL_TX).unwrap();
    let data = hex::decode(DAS_ROOT_ACCOUNT_CELL_DATA).unwrap();
    assert_eq!(data.len(), 176);
    let cell = LiveCellInfo {
        capacity: 32_200_000_000,
        lock_code_hash: hex::decode(DOTBIT_LOCK_CODE_HASH)
            .unwrap()
            .try_into()
            .unwrap(),
        lock_hash_type: 1,
        lock_args: vec![0; 42],
        type_code_hash: Some(
            hex::decode(
                ckbadger_indexer::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID
                    .trim_start_matches("0x"),
            )
            .unwrap()
            .try_into()
            .unwrap(),
        ),
        type_hash_type: Some(1),
        type_args: Some(vec![]),
        data_size: 176,
        udt_amount: None,
        data_hash: Some(fixture_data_hash(&data).try_into().unwrap()),
    };
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(&tx_hash, 0, &cell, DAS_ROOT_ACCOUNT_CELL_BLOCK.0);
    // What both sync paths record for the DAS root (lane T, layout 15),
    // which the cell page holds its read to (lane "protocol drift", U).
    batch.put_protocol_infrastructure_outpoint(&tx_hash, 0);
    batch.commit().unwrap();
    let config = cell_bytes_config_in_block(
        store,
        &tx_hash,
        0,
        DAS_ROOT_ACCOUNT_CELL_BLOCK,
        data,
        node_output(&cell, None, None),
    );
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/cells/0x{DAS_ROOT_ACCOUNT_CELL_TX}/0")).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    capture_producer("cell-das-root-account-cell", &json);
    assert!(json["display"].is_null(), "{json}");
    assert_eq!(json["unreadable"]["infrastructure"], true, "{json}");
    assert_eq!(
        json["unreadable"]["reason"],
        "DAS root AccountCell, not an account"
    );
    assert_eq!(json["data"], format!("0x{DAS_ROOT_ACCOUNT_CELL_DATA}"));
    assert_eq!(
        json["dataAnalysis"],
        serde_json::json!({
            "deterministic": {
                "kind": "dotbit_account",
                "summary": "DAS account cell layout detected from type script; its account id \
                            is all zero, so it names no account, and its 96 bytes after \
                            expired_at are not read as an account name",
                "segments": [
                    {
                        "label": "account_hash",
                        "start": 0,
                        "end": 32,
                        "meaning": "DAS account hash prefix",
                        "humanValue":
                            "0x9497d5f06279e284fb4a98d565f15fdb9f9964b72dcbdec2ff9788d121fc7b72",
                    },
                    {
                        "label": "account_id",
                        "start": 32,
                        "end": 52,
                        "meaning": "Unique 20-byte DAS account id",
                        "humanValue": "0x0000000000000000000000000000000000000000",
                    },
                    {
                        "label": "next_account_id",
                        "start": 52,
                        "end": 72,
                        "meaning": "Linked-list pointer to next account",
                        "humanValue": "0x000063c0e5d40b236bb9b6b7b5831d87e4429d5c",
                    },
                    {
                        "label": "expired_at",
                        "start": 72,
                        "end": 80,
                        "meaning": "Account expiration timestamp (seconds)",
                        "humanValue": "unix:18446744073709551615",
                    },
                ],
            },
        }),
        "{json}"
    );
}

// ---------------------------------------------------------------------------
// Audited bugs (2026-08-01 night, agent E `format_probe_mainnet.txt`):
// `/addresses/{addr}` accepted RFC-invalid full addresses carrying the legacy
// Bech32 checksum (RFC-0021 mandates Bech32m for the 0x00 format), served full
// stats, and echoed the invalid input string back as `address`; all-uppercase
// bech32m (legal per spec case rules) fell into the hex-hash branch and got a
// misleading 400. The response `address` must always be the canonical
// lowercase encoding of the lock script on the serving network — never an
// input echo.
// ---------------------------------------------------------------------------

/// Mainnet burn lock (secp sighash, hash_type `type`, args = 20 zero bytes):
/// canonical bech32m form, the same payload under the WRONG legacy bech32
/// checksum, and the same payload under the testnet HRP (all audit vectors).
const BURN_BECH32M: &str = "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqgqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq5m759c";
const BURN_WRONG_BECH32_CHECKSUM: &str = "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqgqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqp8wcq6";
const BURN_BECH32M_CKT: &str = "ckt1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqgqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq6f4m0q";

/// Seed the burn lock's script + balance so the endpoint has real stats to
/// serve (the audited live probe reported balance 35,417,100,000,000 and 11
/// live cells; values mirrored here so a wrongly accepted request would
/// observably return them).
fn seed_burn_lock(store: &Arc<CkbadgerStore>) -> Vec<u8> {
    let code_hash =
        hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8").unwrap();
    let args = vec![0u8; 20];
    let lock_hash = compute_script_hash(&code_hash, 1, &args);

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_lock_script(
        &lock_hash,
        &ckbadger_store::types::LockScriptEntry {
            code_hash,
            hash_type: 1,
            args,
        },
    );
    batch.put_addr_balance(
        &lock_hash,
        &ckbadger_store::types::AddressBalance {
            balance: 35_417_100_000_000,
            used_capacity: 1_100_000_000_000,
            live_cells_count: 11,
            total_cells_count: 20,
            txs_count: 9,
            cellbase_txs_count: 0,
            first_seen_block: 1,
            first_seen_tx_idx: 0,
            last_activity_block: 5,
            last_activity_tx_idx: 0,
        },
    );
    batch.commit().unwrap();
    lock_hash
}

#[tokio::test]
async fn test_get_address_rejects_full_address_with_bech32_checksum() {
    let store = test_store();
    seed_burn_lock(&store);
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, &format!("/addresses/{BURN_WRONG_BECH32_CHECKSUM}")).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an RFC-invalid checksum must be rejected, not served (the audited bug answered 200 with full stats), got {json}"
    );
    let message = json["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("bech32m"),
        "error must name the checksum requirement, got: {message}"
    );
}

#[tokio::test]
async fn test_get_address_uppercase_equals_lowercase_and_canonicalizes() {
    let store = test_store();
    let lock_hash = seed_burn_lock(&store);
    let app = create_router(test_config(store)).await;

    let (status_lower, lower) = get_json(&app, &format!("/addresses/{BURN_BECH32M}")).await;
    assert_eq!(status_lower, StatusCode::OK, "got {lower}");
    assert_eq!(lower["address"], BURN_BECH32M);
    assert_eq!(lower["balance"], "35417100000000");
    assert_eq!(lower["liveCellsCount"], 11);
    assert_eq!(lower["transactionsCount"], 9);
    assert_eq!(
        lower["lockScriptHash"],
        format!("0x{}", hex::encode(&lock_hash))
    );

    let (status_upper, upper) =
        get_json(&app, &format!("/addresses/{}", BURN_BECH32M.to_uppercase())).await;
    assert_eq!(
        status_upper,
        StatusCode::OK,
        "all-uppercase bech32m is a legal encoding and must resolve, got {upper}"
    );
    assert_eq!(
        upper, lower,
        "uppercase input must yield the identical response, canonical lowercase `address` included"
    );
}

#[tokio::test]
async fn test_get_address_returns_canonical_network_encoding_not_input_echo() {
    // A valid bech32m encoding under the testnet HRP resolves the same lock
    // hash (the HRP is not part of the script), but the response `address`
    // must be the canonical encoding for the SERVING network (mainnet here),
    // never the raw input echoed back.
    let store = test_store();
    seed_burn_lock(&store);
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(&app, &format!("/addresses/{BURN_BECH32M_CKT}")).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["balance"], "35417100000000");
    assert_eq!(
        json["address"], BURN_BECH32M,
        "`address` is the canonical lock-script encoding on the serving network, not an input echo"
    );
}

/// Lane "address without a length limit": RFC 0021 removes Bech32m's length
/// limit, so the address routes take an address past the `bech32` crate's
/// 1,023-character code length and answer with it, canonical (an uppercase
/// input too), as they do a short one; a full address of that length under
/// the legacy checksum is refused with the checksum named, as a short one is.
#[tokio::test]
async fn test_address_routes_take_an_address_past_the_bech32_code_length() {
    let store = test_store();
    let lock_hash = compute_script_hash(&default_lock_code_hash(), 1, &[0x77; LONG_LOCK_ARGS_LEN]);
    seed_long_args_lock(&store, &lock_hash);
    let app = create_router(test_config(store)).await;
    assert_eq!(LONG_ARGS_LOCK_ADDRESS.len(), 1_025);

    let (status, json) = get_json(&app, &format!("/addresses/{LONG_ARGS_LOCK_ADDRESS}")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["address"], LONG_ARGS_LOCK_ADDRESS, "{json}");
    assert_eq!(
        json["lockScriptHash"],
        format!("0x{}", hex::encode(&lock_hash)),
        "{json}"
    );
    assert_eq!(
        json["lockScript"]["args"],
        format!("0x{}", "77".repeat(LONG_LOCK_ARGS_LEN)),
        "{json}"
    );
    let (status, upper) = get_json(
        &app,
        &format!("/addresses/{}", LONG_ARGS_LOCK_ADDRESS.to_uppercase()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{upper}");
    assert_eq!(upper, json);

    for list in ["transactions", "tokens", "activities"] {
        let (status, body) =
            get_json(&app, &format!("/addresses/{LONG_ARGS_LOCK_ADDRESS}/{list}")).await;
        assert_eq!(status, StatusCode::OK, "{list}: {body}");
    }

    let (status, json) = get_json(&app, &format!("/addresses/{LONG_ARGS_LEGACY_BECH32}")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    let message = json["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("require the bech32m checksum, found legacy bech32"),
        "got: {message}"
    );
}

#[tokio::test]
async fn test_get_address_unindexed_uppercase_reports_canonical_form() {
    // Never-indexed address: no stored lock script, but the input itself
    // decodes to the lock script, so the canonical lowercase form is still
    // reported (with honest zero stats and no guessed `lockScript`).
    let store = test_store();
    let app = create_router(test_config(store)).await;

    let (status, json) =
        get_json(&app, &format!("/addresses/{}", BURN_BECH32M.to_uppercase())).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["balance"], "0");
    assert_eq!(json["liveCellsCount"], 0);
    assert_eq!(
        json["address"], BURN_BECH32M,
        "canonical form comes from the decoded lock script even with no stored entry"
    );
    assert_eq!(json["lockScript"], serde_json::Value::Null);
}

/// The address page must report the lock script's deprecated flag from the
/// store, not a hardcoded `false`. Vector: the old testnet Anyone-Can-Pay
/// deployment 0x86a1c698... is marked `deprecated = true` in
/// docs/metadata/scripts/anyone-can-pay-lock.toml, which label import persists
/// on the reference's ScriptInfo row.
#[tokio::test]
async fn test_get_address_lock_script_info_reports_deprecated_version() {
    let store = test_store();
    let code_hash =
        hex::decode("86a1c6987a4acbe1a887cca4c9dd2ac9fcb07405bbeda51b861b18bbf7492c4b").unwrap();
    let args = vec![0x44; 20];
    let lock_hash = compute_script_hash(&code_hash, 1, &args);

    store
        .put_script_info_direct(
            &code_hash,
            1,
            &ckbadger_store::types::ScriptInfo {
                name: "Anyone-Can-Pay Lock".to_string(),
                deprecated: true,
                ..Default::default()
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_lock_script(
        &lock_hash,
        &ckbadger_store::types::LockScriptEntry {
            code_hash: code_hash.clone(),
            hash_type: 1,
            args: args.clone(),
        },
    );
    batch.put_addr_balance(
        &lock_hash,
        &ckbadger_store::types::AddressBalance {
            balance: 100_00000000,
            used_capacity: 61_00000000,
            live_cells_count: 1,
            total_cells_count: 1,
            txs_count: 1,
            cellbase_txs_count: 0,
            first_seen_block: 10,
            first_seen_tx_idx: 0,
            last_activity_block: 20,
            last_activity_tx_idx: 0,
        },
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let (status, json) = get_json(&app, &format!("/addresses/0x{}", hex::encode(&lock_hash))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["lockScriptInfo"]["name"], "Anyone-Can-Pay Lock");
    assert_eq!(
        json["lockScriptInfo"]["deprecated"], true,
        "store marks this script version deprecated; the address response must reflect it"
    );
}

// ---------------------------------------------------------------------------
// Tx-pool rows on the address transaction list
// ---------------------------------------------------------------------------

const TX_POOL_LOCK_HASH: [u8; 32] = [0x51; 32];

fn seed_pool_address_balance(store: &Arc<CkbadgerStore>, lock_hash: &[u8], txs_count: i64) {
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_addr_balance(
        lock_hash,
        &ckbadger_store::types::AddressBalance {
            balance: 10_000_000_000,
            used_capacity: 6_100_000_000,
            live_cells_count: 1,
            total_cells_count: 1,
            txs_count,
            cellbase_txs_count: 0,
            first_seen_block: 1,
            first_seen_tx_idx: 0,
            last_activity_block: 10,
            last_activity_tx_idx: 0,
        },
    );
    batch.commit().unwrap();
}

#[tokio::test]
async fn test_address_transactions_page_one_puts_pool_rows_above_committed_rows() {
    use ckbadger_store::types::semantic_tags;

    let store = test_store();
    seed_committed_activity(&store, &TX_POOL_LOCK_HASH, &[0xc1; 32], 10, 0, 100, 0);
    seed_pool_address_balance(&store, &TX_POOL_LOCK_HASH, 1);

    let state = test_app_state(test_config(store));
    let mut record = make_test_pool_record(
        &[0xf1; 32],
        &TX_POOL_LOCK_HASH,
        -500,
        1_700_000_500_000,
        ckbadger_api::pool::PoolStatus::Pending,
    );
    record.semantic_tags = semantic_tags::DAO;
    state
        .pool_mirror
        .publish(healthy_pool_snapshot(vec![record]));
    let app = create_router_with_state(state).await;

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/addresses/0x{}/transactions",
                    hex::encode(TX_POOL_LOCK_HASH)
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let rows = json["data"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "pool row then committed row: {json:?}");

    let pool_row = &rows[0];
    assert_eq!(pool_row["txHash"], format!("0x{}", "f1".repeat(32)));
    assert_eq!(pool_row["blockNumber"], serde_json::Value::Null);
    assert_eq!(pool_row["timestamp"], serde_json::Value::Null);
    assert_eq!(pool_row["poolStatus"], "pending");
    assert!(pool_row["timeAddedToPool"].as_str().is_some());
    // capacityChange and txType come from the same AddrTxValue constructor the
    // indexer uses for committed rows.
    assert_eq!(pool_row["capacityChange"], "-500");
    assert_eq!(pool_row["txType"], "sent");
    // fee / size / cycles are the node's own pool-entry values.
    assert_eq!(pool_row["fee"], "1000");
    assert_eq!(pool_row["txSize"], 500);
    assert_eq!(pool_row["cycles"], 200000);
    // scriptLabels come from the same semantic-tag derivation the tx_index
    // writer uses.
    assert_eq!(pool_row["scriptLabels"][0], "NervosDAO");

    assert_eq!(rows[1]["blockNumber"], 10);
    assert_eq!(
        json["total"], 1,
        "total stays the committed count; pool rows are reported beside it"
    );
    assert_eq!(json["pool"]["count"], 1);
    assert_eq!(json["pool"]["pendingCkbDelta"], "-500");
    assert_eq!(json["pool"]["healthy"], true);
}

#[tokio::test]
async fn test_address_transactions_cursor_page_contains_no_pool_rows() {
    let store = test_store();
    seed_committed_activity(&store, &TX_POOL_LOCK_HASH, &[0xc1; 32], 10, 0, 100, 0);
    seed_pool_address_balance(&store, &TX_POOL_LOCK_HASH, 1);

    let state = test_app_state(test_config(store));
    state
        .pool_mirror
        .publish(healthy_pool_snapshot(vec![make_test_pool_record(
            &[0xf1; 32],
            &TX_POOL_LOCK_HASH,
            -500,
            1_700_000_500_000,
            ckbadger_api::pool::PoolStatus::Pending,
        )]));
    let app = create_router_with_state(state).await;

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/addresses/0x{}/transactions?cursor=999:0",
                    hex::encode(TX_POOL_LOCK_HASH)
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        json["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["poolStatus"].is_null()),
        "cursor pages carry committed rows only: {json:?}"
    );
    assert!(json["pool"].is_null());
}

#[tokio::test]
async fn test_address_transactions_omit_pool_rows_the_store_already_has() {
    let store = test_store();
    let tx_hash = [0xc1; 32];
    seed_committed_activity(&store, &TX_POOL_LOCK_HASH, &tx_hash, 10, 0, 100, 0);
    seed_pool_address_balance(&store, &TX_POOL_LOCK_HASH, 1);

    let state = test_app_state(test_config(store));
    state
        .pool_mirror
        .publish(healthy_pool_snapshot(vec![make_test_pool_record(
            &tx_hash,
            &TX_POOL_LOCK_HASH,
            100,
            1_700_000_500_000,
            ckbadger_api::pool::PoolStatus::CommittedAwaitingIndex {
                block_number: 10,
                block_hash: [0xba; 32],
            },
        )]));
    let app = create_router_with_state(state).await;

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/addresses/0x{}/transactions",
                    hex::encode(TX_POOL_LOCK_HASH)
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let rows = json["data"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "committed wins, exactly once: {json:?}");
    assert_eq!(rows[0]["blockNumber"], 10);
    assert_eq!(json["pool"]["count"], 0);
}

// ── Phase 1a: protocol-named participants ────────────────────────────────

#[tokio::test]
async fn test_address_transactions_count_includes_prefix_participations() {
    let store = test_store();
    let lock_hash = [0x42u8; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_addr_balance(
        &lock_hash,
        &ckbadger_store::types::AddressBalance {
            txs_count: 3,
            ..Default::default()
        },
    );
    batch.put_addr_prefix_stats(
        &lock_hash[..20],
        &ckbadger_store::types::AddrPrefixStats { txs_count: 2 },
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/addresses/0x{}", hex::encode(lock_hash)))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["transactionsCount"], 5, "{json:?}");
}

#[tokio::test]
async fn test_address_transactions_list_merges_prefix_rows_with_named_tx_type() {
    let store = test_store();
    let lock_hash = [0x42u8; 32];
    let named_tx = [0xf7u8; 32];

    // A committed cell participation at block 10.
    seed_committed_activity(&store, &lock_hash, &[0xc1; 32], 10, 0, 100, 0);
    // A protocol-named participation at block 11, in the prefix index only.
    let mut batch = StoreBatch::new(store.as_ref());
    // `seed_committed_activity` writes no addr_balance; the cell participation
    // it seeded is counted here so `total` can be checked as a real sum.
    batch.put_addr_balance(
        &lock_hash,
        &ckbadger_store::types::AddressBalance {
            txs_count: 1,
            ..Default::default()
        },
    );
    batch.put_tx_hash_map(&named_tx, 11, 0);
    batch.put_tx_index(
        11,
        0,
        &ckbadger_store::types::TxIndexEntry {
            tx_hash: named_tx.as_slice().try_into().unwrap(),
            is_cellbase: false,
            timestamp: 1_700_000_000_011,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 150,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.put_block_header(
        11,
        &ckbadger_store::CachedBlockHeader {
            hash: vec![0xbc; 32],
            timestamp: 1_700_000_000_011,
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
            chain_time_ms: 1_700_000_000_011,
        },
    );
    batch.put_addr_tx_by_prefix(
        &lock_hash[..20],
        11,
        0,
        &ckbadger_store::types::AddrTxValue::new(
            0,
            false,
            false,
            ckbadger_store::types::TAG_IDENTITY,
        ),
    );
    batch.put_addr_prefix_stats(
        &lock_hash[..20],
        &ckbadger_store::types::AddrPrefixStats { txs_count: 1 },
    );
    batch.commit().unwrap();
    store
        .update_sync_status(|s| s.tip_block_number = 11)
        .unwrap();

    let app = create_router(test_config(store)).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/addresses/0x{}/transactions",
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
    let rows = json["data"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{json:?}");
    assert_eq!(rows[0]["blockNumber"], 11, "descending by block");
    assert_eq!(rows[0]["txType"], "named");
    assert_eq!(rows[0]["capacityChange"], "0");
    assert_eq!(rows[1]["blockNumber"], 10);
    assert_eq!(json["total"], 2, "cell + named participations");
}

#[tokio::test]
async fn test_prefix_transactions_endpoint_lists_named_participations() {
    let store = test_store();
    let prefix = [0x99u8; 20];
    let mut batch = StoreBatch::new(store.as_ref());
    for (block, tx_byte) in [(10i64, 0xa1u8), (11, 0xa2)] {
        seed_tx_at(&mut batch, &[tx_byte; 32], block, 0);
        batch.put_addr_tx_by_prefix(
            &prefix,
            block,
            0,
            &ckbadger_store::types::AddrTxValue::new(
                0,
                false,
                false,
                ckbadger_store::types::TAG_IDENTITY,
            ),
        );
    }
    // Another prefix's row must not leak into this one's page.
    batch.put_addr_tx_by_prefix(
        &[0x11u8; 20],
        12,
        0,
        &ckbadger_store::types::AddrTxValue::new(0, false, false, 0),
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/addresses/prefix/0x{}/transactions",
                    hex::encode(prefix)
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let rows = json["data"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{json:?}");
    assert_eq!(rows[0]["blockNumber"], 11, "descending by block");
    assert_eq!(rows[0]["txType"], "named");
    assert_eq!(rows[0]["capacityChange"], "0");
    assert_eq!(rows[1]["blockNumber"], 10);

    // A prefix of the wrong width is a 400, never a widened scan.
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/addresses/prefix/0x9999/transactions")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

/// `.cell` names an address owns are found by prefix-seeking its own lock hash.
#[tokio::test]
async fn test_address_dotcell_names_lists_names_owned_by_prefix() {
    let store = test_store();
    let lock_hash: [u8; 32] =
        hex::decode("57d926a44d83fc13b21ce037b1e31f4223e3c867cfa3f60e1324d5bfd5cd742d")
            .unwrap()
            .try_into()
            .unwrap();
    let owner20: [u8; 20] = lock_hash[..20].try_into().unwrap();
    let support_id: [u8; 20] = hex::decode("62d71147ac82b83c8531126cacb0d2f072bfd94a")
        .unwrap()
        .try_into()
        .unwrap();
    let other_id: [u8; 20] = hex::decode("a8d5f7507b9f3d30090253a741c1c80cb0cb121c")
        .unwrap()
        .try_into()
        .unwrap();

    {
        let mut batch = StoreBatch::new(store.as_ref());
        for (id, label, owner) in [
            (support_id, "support", owner20),
            (other_id, "abuse", [0xAAu8; 20]),
        ] {
            batch.put_identity(
                &id,
                &IdentityEntry {
                    unread: None,
                    standard: IdentityStandard::DotCell,
                    owner_lock_hash: None,
                    name: Some(format!("{label}.cell")),
                    is_live: true,
                    created_at_block: 20_518_306,
                    created_at_tx: vec![0xD1; 32],
                    extra: IdentityExtra::DotCell {
                        label: label.to_string(),
                        namespace_args: [0xb4; 20],
                        first_byte: 3,
                        expired_at: 1_821_507_678,
                        owner: ckbadger_store::types::ParticipantId::LockPrefix(owner),
                        manager: ckbadger_store::types::ParticipantId::LockPrefix(owner),
                        next_id: [0x65; 20],
                        records_hash: [0x72; 32],
                        records: Vec::new(),
                        parent_id: None,
                    },
                },
            );
            batch.put_dotcell_name_by_owner(&owner, &id);
        }
        batch.commit().unwrap();
    }

    let config = test_config(store);
    let app = create_router(config).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/addresses/0x{}/dotcell-names",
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
    let rows = json["data"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "only this address's names: {json}");
    assert_eq!(rows[0]["label"], "support");
    assert_eq!(rows[0]["name"], "support.cell");
    assert_eq!(
        rows[0]["identityId"],
        "0x62d71147ac82b83c8531126cacb0d2f072bfd94a"
    );
    assert_eq!(rows[0]["expiredAt"], 1_821_507_678u64);
}

#[tokio::test]
async fn redesign_cell_data_requires_node_bytes() {
    let store = test_store();
    let tx = [0xaa; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(
        &tx,
        0,
        &LiveCellInfo {
            capacity: 10000000000,
            lock_code_hash: [0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![0x33; 20],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 16,
            udt_amount: None,
            data_hash: None,
        },
        10,
    );
    batch.commit().unwrap();
    seed_cell_transaction(&store, &tx, 10, 1);
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(json["message"].as_str().unwrap().contains("CKB RocksDB"));
}

/// SC-S7: an "Its cells" row named its type reference only from the protocol
/// registry, so a COTA cell showed a raw code hash. Rows carry the script
/// registry's name for both references — the name the Scripts page shows.
#[tokio::test]
async fn test_cells_by_script_rows_name_registered_type_and_lock_references() {
    let store = test_store();
    seed_genesis_baseline(&store);
    run_label_import_bundled(store.as_ref(), "mainnet").unwrap();
    // the genesis default lock's Type ID bound to its binary, as the indexer records it
    observe_default_lock_deployment(store.as_ref());
    let joyid =
        hex::decode("d00c84f0ec8fd441c38bc3f87a371f547190f2fcff88e642bc5bf54b9e318323").unwrap();
    let cota =
        hex::decode("1122a4fb54697cf2e6e3a96c9d80fd398a936559b90954c6e88eb7ba0cf652df").unwrap();
    let unregistered = vec![0x9c; 32];
    // JoyID's and COTA's Type IDs bound to their binaries, as the indexer
    // records them: the code a pair runs names it (lane rd/api-lock-names)
    observe_registered_type_deployments(store.as_ref());
    insert_by_script_cell(&store, &[0x41; 32], 10, &joyid, 1, Some(&cota), Some(1));
    insert_by_script_cell(
        &store,
        &[0x42; 32],
        11,
        &joyid,
        1,
        Some(&unregistered),
        Some(1),
    );
    let mut joyid_form = store
        .get_script_reference_info(1, &joyid)
        .unwrap()
        .unwrap_or_default();
    joyid_form.reference_hash = joyid.clone();
    joyid_form.hash_type = 1;
    joyid_form.lock_cells_count = 2;
    joyid_form.lock_live_cells_count = 2;
    store
        .put_script_reference_info_direct(1, &joyid, &joyid_form)
        .unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = fetch_by_script(&app, &joyid, "type", "lock", 10, None).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let rows = json["data"].as_array().unwrap();
    let row = |tx: u8| {
        rows.iter()
            .find(|row| row["txHash"] == format!("0x{}", hex::encode([tx; 32])))
            .unwrap_or_else(|| panic!("row 0x{tx:02x} missing: {json}"))
    };
    assert_eq!(row(0x41)["typeScriptName"], "COTA", "{json}");
    assert_eq!(row(0x41)["lockScriptName"], "JoyID", "{json}");
    assert!(row(0x42)["typeScriptName"].is_null(), "{json}");
}

/// Seed a CKB-node-format chain holding one transaction whose output 0 has
/// `lock` / `type_` / `data` and `capacity`, plus the matching live-cell row
/// (exact occupied capacity, data hash) in the domain store. Lane B (B1/B3):
/// the cell detail reads a cell's bytes from the node store, so the bugs of
/// what those bytes say can only be reached this way.
async fn one_output_cell_app(
    lock: ckb_types::packed::Script,
    type_: Option<ckb_types::packed::Script>,
    data: Vec<u8>,
    capacity: u64,
    seed: impl FnOnce(&mut StoreBatch),
) -> (axum::Router, [u8; 32], TestCkbChain) {
    one_output_cell_app_at(123, lock, type_, data, capacity, seed).await
}

/// [`one_output_cell_app`] with the transaction in block `block` (the
/// network's genesis baseline seeded too, for a block-0 burn cell).
async fn one_output_cell_app_at(
    block: u64,
    lock: ckb_types::packed::Script,
    type_: Option<ckb_types::packed::Script>,
    data: Vec<u8>,
    capacity: u64,
    seed: impl FnOnce(&mut StoreBatch),
) -> (axum::Router, [u8; 32], TestCkbChain) {
    one_output_cell_app_seeding(block, lock, type_, data, capacity, |batch, _| seed(batch)).await
}

/// [`one_output_cell_app_at`] whose `seed` is handed the cell's transaction
/// hash too (a row keyed by the cell's out point: its code index row).
async fn one_output_cell_app_seeding(
    block: u64,
    lock: ckb_types::packed::Script,
    type_: Option<ckb_types::packed::Script>,
    data: Vec<u8>,
    capacity: u64,
    seed: impl FnOnce(&mut StoreBatch, &[u8; 32]),
) -> (axum::Router, [u8; 32], TestCkbChain) {
    use ckb_types::bytes::Bytes;
    use ckb_types::core::{Capacity, TransactionBuilder};
    use ckb_types::packed;
    use ckb_types::prelude::*;

    let output = packed::CellOutput::new_builder()
        .capacity(Capacity::shannons(capacity).pack())
        .lock(lock.clone())
        .type_(type_.clone().pack())
        .build();
    let tx = TransactionBuilder::default()
        .output(output)
        .output_data(Bytes::from(data.clone()).pack())
        .build();
    let tx_hash: [u8; 32] = tx.hash().unpack();
    let chain = seed_ckb_chain(&[ckb_types::core::BlockBuilder::default()
        .number(block.pack())
        .epoch(ckb_types::core::EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(tx)
        .build()]);
    let block = i64::try_from(block).unwrap();

    let hash_type = |script: &packed::Script| -> i16 {
        let byte: u8 = script.hash_type().into();
        i16::from(byte)
    };
    let lock_args = lock.args().raw_data().to_vec();
    let type_args = type_.as_ref().map(|t| t.args().raw_data().to_vec());
    let store = test_store();
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(
        &tx_hash,
        0,
        &LiveCellInfo {
            capacity: capacity as i64,
            lock_code_hash: lock.code_hash().as_slice().to_vec().try_into().unwrap(),
            lock_hash_type: hash_type(&lock),
            lock_args,
            type_code_hash: (type_.as_ref().map(|t| t.code_hash().as_slice().to_vec()))
                .map(|hash| hash.try_into().unwrap()),
            type_hash_type: type_.as_ref().map(hash_type),
            type_args,
            data_size: data.len() as i32,
            udt_amount: None,
            data_hash: Some(fixture_data_hash(&data).try_into().unwrap()),
        },
        block,
    );
    seed(&mut batch, &tx_hash);
    batch.commit().unwrap();
    seed_genesis_baseline(&store);
    seed_cell_transaction(&store, &tx_hash, block, 1);
    seed_block_headers_at(&store, &[(block, 1_700_000_000_000)]);

    let config = test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path.clone(),
        Some(chain.cleanup.clone()),
    );
    (create_router(config).await, tx_hash, chain)
}

fn fixture_script(
    code_hash: &str,
    hash_type: ckb_types::core::ScriptHashType,
    args: &[u8],
) -> ckb_types::packed::Script {
    use ckb_types::bytes::Bytes;
    use ckb_types::packed;
    use ckb_types::prelude::*;
    let code_hash: [u8; 32] = hex::decode(code_hash.trim_start_matches("0x"))
        .unwrap()
        .try_into()
        .unwrap();
    packed::Script::new_builder()
        .code_hash(packed::Byte32::new(code_hash))
        .hash_type(hash_type.into())
        .args(Bytes::from(args.to_vec()).pack())
        .build()
}

/// The `.bit` Time Info binary, mainnet 0x3ba4c4b6…c905a5:0 (23,328 bytes,
/// "Linker: LLD 11.0.0"), as its cell carries it.
fn bit_time_info_code_cell() -> Vec<u8> {
    hex::decode(include_str!("fixtures/bit-time-info-code-cell.hex").trim()).unwrap()
}

/// Lane B (B1), regression: this cell answered 500 "ELF parse failed: …
/// RISC-V attribute vendor subsection truncated". Its `.riscv.attributes`
/// section is 47 whole format-A attribute sections back to back (LLD 11
/// concatenated each object's section), which the RISC-V psABI framing does
/// not admit — chain data to describe, not a ckbadger invariant. The cell is
/// served; the ELF layout is parsed; only the attributes say why they do not
/// read.
#[tokio::test]
async fn test_code_cell_with_non_psabi_riscv_attributes_is_served() {
    use ckb_types::core::ScriptHashType;
    let data = bit_time_info_code_cell();
    assert_eq!(data.len(), 23_328);
    let lock = fixture_script(
        "0x5c5069eb0857efc65e1bca0c07df34c31663b3622fd3876c876320fc9634e2a8",
        ScriptHashType::Type,
        &hex::decode("0e65e63058c5b76b44ab13c15e9245fb8c301e04").unwrap(),
    );
    let type_id = fixture_script(
        &hex::encode(ckbadger_store::keys::TYPE_ID_CODE_HASH),
        ScriptHashType::Type,
        &hex::decode("4b673f820a6278ece8515bc358ccf5bf6ef385736d30bc2a990f923fe7f33b95").unwrap(),
    );
    let (app, tx_hash, _chain) =
        one_output_cell_app(lock, Some(type_id), data, 2_354_000_000_000, |_| {}).await;

    let (status, json) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx_hash))).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    let elf = &json["elf"];
    assert_eq!(elf["status"], "parsed", "got {elf}");
    assert_eq!(elf["header"]["entry"], "69694");
    assert_eq!(elf["sections"].as_array().unwrap().len(), 9);
    assert!(
        elf["comment"].as_str().unwrap().contains("LLD 11.0.0"),
        "got {}",
        elf["comment"]
    );
    let attributes = &elf["riscvAttributes"];
    assert_eq!(attributes["status"], "unparsed", "got {attributes}");
    let reason = attributes["reason"].as_str().unwrap();
    assert!(reason.contains("section byte 43"), "got {reason}");
    assert!(reason.contains("10817"), "got {reason}");
    assert!(reason.contains("1974"), "got {reason}");
    // Still code: the code-cell evidence does not depend on the attributes.
    assert_eq!(json["codeCell"]["versionHash"], json["dataHash"]);
}

/// Lane B (B1): an ELF whose own headers do not parse is chain data too. The
/// cell is served with `elf: { status: "unparsed", reason }` and its code-cell
/// evidence (scripts name bytes, not parse results), never a 500.
#[tokio::test]
async fn test_code_cell_whose_elf_does_not_parse_is_served_with_the_reason() {
    use ckb_types::core::ScriptHashType;
    let mut data = b"\x7fELF\x02\x01\x01".to_vec();
    data.resize(64, 0); // a whole ELF64 header naming machine 0, not RISC-V
    let lock = fixture_script(
        "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8",
        ScriptHashType::Type,
        &[0x31; 20],
    );
    let (app, tx_hash, _chain) =
        one_output_cell_app(lock, None, data, 200_000_000_000, |_| {}).await;

    let (status, json) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx_hash))).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(
        json["elf"],
        serde_json::json!({
            "status": "unparsed",
            "reason": "ELF machine 0 is not RISC-V",
        })
    );
    assert_eq!(json["codeCell"]["versionHash"], json["dataHash"]);
}

/// A family `name` whose one version is `binary`, registered by `reference`
/// with `hash_type` (as label import writes the registry), and, for a `type`
/// reference, the binding the indexer records when it sees the code cell.
fn register_code_cell_family(
    batch: &mut StoreBatch,
    family_id: &str,
    name: &str,
    binary: &[u8],
    reference: &[u8],
    hash_type: u8,
) {
    batch.put_script_family(
        family_id,
        &ckbadger_store::types::ScriptFamilyInfo {
            family_id: family_id.to_string(),
            name: name.to_string(),
            versions_count: 1,
            ..Default::default()
        },
    );
    batch.put_script_version(
        binary,
        &ckbadger_store::types::ScriptVersionInfo {
            version_hash: binary.to_vec(),
            registered_references: vec![(reference.to_vec(), hash_type)],
            name: Some(name.to_string()),
            family_id: Some(family_id.to_string()),
            ..Default::default()
        },
    );
    batch.put_script_version_by_family(family_id, binary);
    if hash_type == 1 {
        batch.put_script_reference_to_version(1, reference, binary);
    }
}

/// `cells` cells observed under the pair (`reference`, `hash_type`) as a lock.
fn observe_pair_usage(batch: &mut StoreBatch, reference: &[u8], hash_type: u8, cells: i64) {
    batch.put_script_reference_info(
        hash_type,
        reference,
        &ckbadger_store::types::ScriptReferenceInfo {
            reference_hash: reference.to_vec(),
            hash_type,
            lock_cells_count: cells,
            lock_live_cells_count: cells,
            ..Default::default()
        },
    );
}

/// A whole RISC-V-free ELF64 header: code by `keys::is_code_cell`, its bytes
/// distinct per `tag`.
fn code_cell_bytes(tag: u8) -> Vec<u8> {
    let mut data = b"\x7fELF\x02\x01\x01".to_vec();
    data.resize(64, 0);
    data.push(tag);
    data
}

/// Lane rd/api-lock-names, T MUST-2: what `codeCellOf` lists for a code cell
/// deployed under a Type ID. The registry registers the Type ID by `type`; the
/// chain also runs the binary by `data1`. Both pairs are listed, each named by
/// the code it runs: the registered pair plainly, the data1 pair with its hash
/// type beside the name. The binary by `data` and by `data2` is neither used
/// nor registered and is not listed.
#[tokio::test]
async fn code_cell_of_a_type_id_deployment_lists_its_type_pair_and_its_used_data1_pair() {
    use ckb_types::core::ScriptHashType;
    use ckb_types::prelude::*;
    let data = code_cell_bytes(0x31);
    let binary = fixture_data_hash(&data);
    let lock = fixture_script(
        "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8",
        ScriptHashType::Type,
        &[0x31; 20],
    );
    let type_id = fixture_script(
        &hex::encode(ckbadger_store::keys::TYPE_ID_CODE_HASH),
        ScriptHashType::Type,
        &[0x5a; 32],
    );
    let deployment: [u8; 32] = type_id.calc_script_hash().unpack();
    let (binary_in, deployment_in) = (binary.clone(), deployment);
    let (app, tx_hash, _chain) =
        one_output_cell_app(lock, Some(type_id), data, 200_000_000_000, move |batch| {
            register_code_cell_family(
                batch,
                "item3-type-id",
                "Item Three Lock",
                &binary_in,
                &deployment_in,
                1,
            );
            observe_pair_usage(batch, &binary_in, 2, 7);
        })
        .await;

    let (status, json) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx_hash))).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(
        json["codeCellOf"],
        serde_json::json!([
            {
                "name": "Item Three Lock",
                "nameBy": null,
                "codeHash": format!("0x{}", hex::encode(deployment)),
                "hashType": "type",
                "deploymentTypeHash": format!("0x{}", hex::encode(deployment)),
                "deploymentDataHash": format!("0x{}", hex::encode(&binary)),
            },
            {
                "name": "Item Three Lock",
                "nameBy": "data1",
                "codeHash": format!("0x{}", hex::encode(&binary)),
                "hashType": "data1",
                "deploymentTypeHash": format!("0x{}", hex::encode(deployment)),
                "deploymentDataHash": format!("0x{}", hex::encode(&binary)),
            },
        ])
    );
}

/// Protocol drift round, lane W, step 1: a code cell's Type ID lineage says of
/// each version whether the registry names it. One code cell under one Type
/// ID, twice: with the version row label import writes (registered by the
/// Type ID) it reads `registered: true`; with the row the indexer's Type ID
/// lineage writes for a binary the registry does not list (the family, the
/// deployment, no registered reference) it reads `false`.
#[tokio::test]
async fn a_code_cells_type_id_lineage_says_whether_the_registry_names_each_version() {
    use ckb_types::core::ScriptHashType;
    use ckb_types::prelude::*;
    const SECP: &str = "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";
    for registered in [true, false] {
        let data = code_cell_bytes(0x32);
        let binary = fixture_data_hash(&data);
        let lock = fixture_script(SECP, ScriptHashType::Type, &[0x32; 20]);
        let type_id = fixture_script(
            &hex::encode(ckbadger_store::keys::TYPE_ID_CODE_HASH),
            ScriptHashType::Type,
            &[0x5b; 32],
        );
        let deployment: [u8; 32] = type_id.calc_script_hash().unpack();
        let (binary_in, deployment_in) = (binary.clone(), deployment);
        let (app, tx_hash, _chain) = one_output_cell_app_seeding(
            123,
            lock,
            Some(type_id),
            data,
            200_000_000_000,
            move |batch, tx_hash| {
                batch.put_script_family(
                    "drift-type",
                    &ckbadger_store::types::ScriptFamilyInfo {
                        family_id: "drift-type".to_string(),
                        name: "Drift Type".to_string(),
                        versions_count: 1,
                        ..Default::default()
                    },
                );
                batch.put_script_version(
                    &binary_in,
                    &ckbadger_store::types::ScriptVersionInfo {
                        version_hash: binary_in.clone(),
                        registered_references: if registered {
                            vec![(deployment_in.to_vec(), 1)]
                        } else {
                            Vec::new()
                        },
                        type_id_deployments: vec![(deployment_in.to_vec(), 123)],
                        name: Some("Drift Type".to_string()),
                        family_id: Some("drift-type".to_string()),
                        canonical_reference_hash: Some(deployment_in.to_vec()),
                        canonical_hash_type: Some(1),
                        ..Default::default()
                    },
                );
                batch.put_script_version_by_family("drift-type", &binary_in);
                batch.put_script_reference_to_version(1, &deployment_in, &binary_in);
                batch.put_cell_by_data_hash(
                    &binary_in,
                    123,
                    tx_hash,
                    0,
                    code_cell_place(0, 1_700_000_000_000),
                );
                let secp = hex::decode(SECP.trim_start_matches("0x")).unwrap();
                batch.put_live_code_cell(
                    &deployment_in,
                    tx_hash,
                    0,
                    &code_cell_row(&binary_in, true, &secp, 1, &[0x32; 20]),
                );
            },
        )
        .await;

        let (status, json) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx_hash))).await;
        assert_eq!(status, StatusCode::OK, "got {json}");
        let versions = json["codeCell"]["typeIdVersions"].as_array().unwrap();
        assert_eq!(versions.len(), 1, "{json}");
        assert_eq!(
            versions[0]["versionHash"],
            format!("0x{}", hex::encode(&binary)),
            "{json}"
        );
        assert_eq!(versions[0]["thisBinary"], true, "{json}");
        assert_eq!(versions[0]["registered"], registered, "{json}");
    }
}

/// Lane rd/api-lock-names, T MUST-2: a code cell with no type script is
/// referenced by its data hash only. Its registered pair (by `data`) is listed
/// though no cell uses it yet, and a pair the chain uses by `data2` is listed
/// with its hash type beside the family's name; neither carries a deployment
/// type hash.
#[tokio::test]
async fn code_cell_of_a_data_only_code_cell_lists_its_registered_and_used_data_pairs() {
    use ckb_types::core::ScriptHashType;
    let data = code_cell_bytes(0x32);
    let binary = fixture_data_hash(&data);
    let lock = fixture_script(
        "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8",
        ScriptHashType::Type,
        &[0x32; 20],
    );
    let binary_in = binary.clone();
    let (app, tx_hash, _chain) =
        one_output_cell_app(lock, None, data, 200_000_000_000, move |batch| {
            register_code_cell_family(
                batch,
                "item3-data",
                "Item Three Data",
                &binary_in,
                &binary_in,
                0,
            );
            observe_pair_usage(batch, &binary_in, 4, 3);
        })
        .await;

    let (status, json) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx_hash))).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    let code_hash = format!("0x{}", hex::encode(&binary));
    assert_eq!(
        json["codeCellOf"],
        serde_json::json!([
            {
                "name": "Item Three Data",
                "nameBy": null,
                "codeHash": code_hash,
                "hashType": "data",
                "deploymentDataHash": code_hash,
            },
            {
                "name": "Item Three Data",
                "nameBy": "data2",
                "codeHash": code_hash,
                "hashType": "data2",
                "deploymentDataHash": code_hash,
            },
        ])
    );
}

/// Lane rd/api-lock-names, T MUST-2: a cell whose data is not code serves no
/// script, even where a script by its data hash is used and registered: the
/// chain resolves no script to state data.
#[tokio::test]
async fn code_cell_of_a_cell_that_is_no_code_cell_is_null() {
    use ckb_types::core::ScriptHashType;
    let data = b"{\"state\":1}".to_vec();
    let data_hash = fixture_data_hash(&data);
    let lock = fixture_script(
        "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8",
        ScriptHashType::Type,
        &[0x33; 20],
    );
    let hash_in = data_hash.clone();
    let (app, tx_hash, _chain) =
        one_output_cell_app(lock, None, data, 200_000_000_000, move |batch| {
            register_code_cell_family(
                batch,
                "item3-state",
                "Item Three State",
                &hash_in,
                &hash_in,
                0,
            );
            observe_pair_usage(batch, &hash_in, 0, 5);
        })
        .await;

    let (status, json) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx_hash))).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert!(json["codeCellOf"].is_null(), "got {}", json["codeCellOf"]);
}

/// Lane B (B3): the cell page of an xUDT-typed cell whose data holds no amount
/// (mainnet 0xfbe2782f…d3c11c:11, 0 bytes) names its token and says it has no
/// readable amount, by the same rule as the transaction tile — the cell page's
/// inventory line read the missing `dataAnalysis.token` as broken data.
#[tokio::test]
async fn test_xudt_cell_without_an_amount_names_its_token_and_the_reason() {
    use ckb_types::core::ScriptHashType;
    use ckb_types::prelude::*;
    let lock = fixture_script(
        "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8",
        ScriptHashType::Type,
        &[0x31; 20],
    );
    let xudt = fixture_script(
        ckbadger_indexer::parser::udt::XUDT_CODE_HASH_DATA1,
        ScriptHashType::Data1,
        &[0x08; 32],
    );
    let type_hash = xudt.calc_script_hash().as_slice().to_vec();
    let (app, tx_hash, _chain) =
        one_output_cell_app(lock, Some(xudt), Vec::new(), 828_099_995_918, |batch| {
            put_token_in_batch_as_indexed(
                batch,
                &type_hash,
                &TokenInfo {
                    type_code_hash: hex::decode(
                        ckbadger_indexer::parser::udt::XUDT_CODE_HASH_DATA1
                            .trim_start_matches("0x"),
                    )
                    .unwrap(),
                    hash_type: 2,
                    type_args: vec![0x08; 32],
                    standard: "xudt".into(),
                    name: Some("RGB++".into()),
                    symbol: Some("RGB++".into()),
                    decimals: Some(8),
                    max_supply: None,
                    first_seen_block: 100,
                    icon_url: None,
                    description: None,
                    transfers_count: 1,
                    metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
                    chain_metadata: None,
                },
            );
        })
        .await;

    let (status, json) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx_hash))).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["protocolScript"]["type"], "xudt");
    assert_eq!(
        json["dataAnalysis"]["token"],
        serde_json::json!({
            "name": "RGB++",
            "symbol": "RGB++",
            "decimals": 8,
            "rawAmount": null,
            "formattedAmount": null,
            "noAmountReason": "xUDT data is 0 bytes; an amount is its first 16 bytes (u128 LE)",
        })
    );
}

/// Seal kinds (A0-1): the genesis Satoshi cell keeps its burn marker
/// `cellType` and its virtual size; its class `typeCellType` is still
/// `cell_type()`'s — `plain`, no type script — with no display. This is the
/// one cell whose transaction-page `cellType` (the burn marker) differs from
/// its cell-page `typeCellType`; both class it as plain CKB.
#[tokio::test]
async fn test_genesis_satoshi_cell_keeps_its_burn_marker_beside_its_class() {
    use ckb_types::core::ScriptHashType;
    let lock = fixture_script(
        "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8",
        ScriptHashType::Type,
        &ckbadger_common::dao::SATOSHI_PUBKEY_HASH,
    );
    let (app, tx_hash, _chain) =
        one_output_cell_app_at(0, lock, None, Vec::new(), 100_000_000_000, |_| {}).await;

    let (status, json) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx_hash))).await;
    assert_eq!(status, StatusCode::OK, "got {json}");
    assert_eq!(json["cellType"], "genesis_special_burn");
    assert_eq!(json["virtualCommonKnowledgeSize"], "504000000000000000");
    assert_eq!(json["typeCellType"], "plain");
    assert!(json["display"].is_null(), "got {}", json["display"]);
}

/// Review P1-2 / 27: the address transactions page reads its positions, then
/// the page's `tx_index` entries and block headers with one multi_get each —
/// nothing per row.
#[tokio::test]
async fn address_transactions_page_reads_entries_and_headers_once_per_page() {
    let store = test_store();
    let lock_hash = [0x43u8; 32];
    for block in 40..52i64 {
        seed_committed_activity(&store, &lock_hash, &[block as u8; 32], block, 0, 100, 0);
    }
    let app = create_router(test_config(store.clone())).await;
    store.reset_read_call_counters();
    let (status, json) = get_json(
        &app,
        &format!(
            "/addresses/0x{}/transactions?limit=5",
            hex::encode(lock_hash)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"].as_array().unwrap().len(), 5);
    assert_eq!(store.point_reads(ckbadger_store::CF_TX_INDEX), 0);
    assert_eq!(store.multi_gets(ckbadger_store::CF_TX_INDEX), 1);
    assert_eq!(store.multi_gets(ckbadger_store::CF_BLOCK_HEADERS), 1);
}

/// D-4b: the cell page's current spend requirements call a type script
/// built-in exactly when it is the consensus Type ID script
/// (`keys::is_type_id_script`): the Type ID code hash referenced by `type`.
/// The same code hash referenced by `data` is an ordinary data reference the
/// chain resolves by data hash, so it is not built-in.
#[tokio::test]
async fn spend_requirements_call_only_the_consensus_type_id_script_builtin() {
    use ckb_types::core::ScriptHashType;
    let lock = fixture_script(
        "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8",
        ScriptHashType::Type,
        &[0x31; 20],
    );
    for (hash_type, expected) in [
        (ScriptHashType::Type, "builtin"),
        (ScriptHashType::Data, "not_found"),
    ] {
        let type_script = fixture_script(
            &hex::encode(ckbadger_store::keys::TYPE_ID_CODE_HASH),
            hash_type,
            &[0x4b; 32],
        );
        let (app, tx_hash, _chain) = one_output_cell_app(
            lock.clone(),
            Some(type_script),
            b"state".to_vec(),
            200_000_000_000,
            |_| {},
        )
        .await;
        let (status, json) = get_json(&app, &format!("/cells/0x{}/0", hex::encode(tx_hash))).await;
        assert_eq!(status, StatusCode::OK, "got {json}");
        let requirements = json["currentSpendRequirements"].as_array().unwrap();
        let type_requirement = requirements
            .iter()
            .find(|requirement| requirement["kind"] == "type")
            .unwrap_or_else(|| panic!("no type requirement: {json}"));
        assert_eq!(
            type_requirement["resolution"], expected,
            "{hash_type:?}: {type_requirement}"
        );
    }
}

/// Regression (mainnet 2026-11-15, verify `asset_top_holders_address_consistency`:
/// `transactions endpoint total=2036204 != address transactionsCount=2036203`
/// in 11 of 76 runs against a holder that transacts every two minutes).
/// `/addresses/{addr}` cached its chain view for 30 s under a key that named
/// the address but not the block, so after a new block it answered one block
/// behind the transaction list of the same address.
#[tokio::test]
async fn test_address_detail_is_never_served_from_an_earlier_block() {
    let store = test_store();
    let lock = [0x61u8; 32];
    seed_block_headers_at(&store, &[(0, 1_000), (1, 2_000)]);
    seed_pool_address_balance(&store, &lock, 1);
    let app = create_router(test_config(store.clone())).await;
    let detail_path = format!("/addresses/0x{}", hex::encode(lock));
    let transactions_path = format!("{detail_path}/transactions?limit=1");

    let (status, detail) = get_json(&app, &detail_path).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["transactionsCount"], 1);

    // Block 2 gives the address its second transaction.
    seed_pool_address_balance(&store, &lock, 2);
    seed_block_headers_at(&store, &[(2, 3_000)]);

    let (_, transactions) = get_json(&app, &transactions_path).await;
    assert_eq!(transactions["total"], 2);
    let (_, detail) = get_json(&app, &detail_path).await;
    assert_eq!(
        detail["transactionsCount"], transactions["total"],
        "the detail and the transaction list of one address answer at one block"
    );
    assert_eq!(detail["recentActivitiesCount"], 2);
}

/// The other half: a change the tip does not move for is not a new chain view,
/// so within one block the detail is still answered from its memo.
#[tokio::test]
async fn test_address_detail_is_memoized_within_one_block() {
    let store = test_store();
    let lock = [0x62u8; 32];
    seed_block_headers_at(&store, &[(0, 1_000), (1, 2_000)]);
    seed_pool_address_balance(&store, &lock, 1);
    let app = create_router(test_config(store.clone())).await;
    let detail_path = format!("/addresses/0x{}", hex::encode(lock));

    let (_, detail) = get_json(&app, &detail_path).await;
    assert_eq!(detail["transactionsCount"], 1);

    // No block commits a row without moving the tip; the memo is keyed by it.
    seed_pool_address_balance(&store, &lock, 2);
    let (_, detail) = get_json(&app, &detail_path).await;
    assert_eq!(detail["transactionsCount"], 1);
}

/// Lane rd/api-lock-names: a cell row names its lock by the pair (code hash,
/// hash type). Under the default lock's code hash a cell locked by `type` is
/// the default lock's; one locked by `data` is another script, and the
/// default lock's name does not reach it.
#[tokio::test]
async fn by_pair_cells_by_script_rows_name_a_lock_by_its_pair() {
    let store = test_store();
    seed_genesis_baseline(&store);
    run_label_import_bundled(store.as_ref(), "mainnet").unwrap();
    // the genesis default lock's Type ID bound to its binary, as the indexer records it
    observe_default_lock_deployment(store.as_ref());
    let secp = default_lock_code_hash();
    insert_by_script_cell(&store, &[0x51; 32], 10, &secp, 1, None, None);
    insert_by_script_cell(&store, &[0x52; 32], 11, &secp, 0, None, None);
    for hash_type in [1u8, 0] {
        store
            .put_script_reference_info_direct(
                hash_type,
                &secp,
                &ScriptReferenceInfo {
                    reference_hash: secp.clone(),
                    hash_type,
                    lock_cells_count: 1,
                    lock_live_cells_count: 1,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let app = create_router(test_config(store)).await;

    let (status, json) = fetch_by_script(&app, &secp, "type", "lock", 10, None).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let rows = json["data"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{json}");
    assert_eq!(rows[0]["lockScriptName"], "Default Lock", "{json}");

    let (status, json) = fetch_by_script(&app, &secp, "data", "lock", 10, None).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let rows = json["data"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{json}");
    assert_eq!(
        rows[0]["txHash"],
        format!("0x{}", hex::encode([0x52; 32])),
        "{json}"
    );
    assert!(
        rows[0]["lockScriptName"].is_null(),
        "the default lock's name does not reach the lock by data: {json}"
    );
}

/// Lane rd/api-lock-names: an address's `lockScriptInfo` is the registry's
/// label of its lock's pair. An address whose lock is the default lock's code
/// hash by `data` has no label: it is not the default lock.
#[tokio::test]
async fn by_pair_address_lock_info_names_only_the_registered_pair() {
    let store = test_store();
    run_label_import_bundled(store.as_ref(), "mainnet").unwrap();
    // the genesis default lock's Type ID bound to its binary, as the indexer records it
    observe_default_lock_deployment(store.as_ref());
    let secp = default_lock_code_hash();
    let args = vec![0x46; 20];
    let mut batch = StoreBatch::new(store.as_ref());
    let mut lock_hashes = Vec::new();
    for hash_type in [1u8, 0] {
        let lock_hash = compute_script_hash(&secp, hash_type, &args);
        batch.put_lock_script(
            &lock_hash,
            &ckbadger_store::types::LockScriptEntry {
                code_hash: secp.clone(),
                hash_type: hash_type.into(),
                args: args.clone(),
            },
        );
        batch.put_addr_balance(
            &lock_hash,
            &ckbadger_store::types::AddressBalance {
                balance: 100_00000000,
                used_capacity: 61_00000000,
                live_cells_count: 1,
                total_cells_count: 1,
                txs_count: 1,
                cellbase_txs_count: 0,
                first_seen_block: 10,
                first_seen_tx_idx: 0,
                last_activity_block: 20,
                last_activity_tx_idx: 0,
            },
        );
        lock_hashes.push(lock_hash);
    }
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;

    let (status, json) = get_json(
        &app,
        &format!("/addresses/0x{}", hex::encode(&lock_hashes[0])),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["lockScriptInfo"]["name"], "Default Lock", "{json}");
    let (status, json) = get_json(
        &app,
        &format!("/addresses/0x{}", hex::encode(&lock_hashes[1])),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(
        json["lockScriptInfo"].is_null(),
        "the default lock's label does not reach the lock by data: {json}"
    );
}

/// Registry 14 (R18): a cell under the first `.bit` account type deployment, a retired Type ID
/// the registry declares as a script of its own, is named by the declared family from block
/// 4,919,802 on, with nothing beside the name; on a store synced below that block, where the
/// reference is still bound to `.bit Account`'s binary of block 4,872,142, it is named by that
/// code, by `type` (the old rule).
#[tokio::test]
async fn test_cells_by_script_name_a_declared_retired_type_id_by_its_family_from_its_block() {
    let reference =
        hex::decode("e305abb02155db4393497ac45377808b7210bee5a0fe9b28f3e793d35714fec2").unwrap();
    let account_binary =
        hex::decode("1c2884360ad0a0e25867c841985aa6761a6685c6a197f5195c4f2e1ab09cf083").unwrap();
    for (synced, name, by) in [
        (
            4_919_802,
            ".bit Account (first deployment)",
            serde_json::Value::Null,
        ),
        (4_919_801, ".bit Account", serde_json::json!("type")),
    ] {
        let store = test_store();
        seed_genesis_baseline(&store);
        run_label_import_bundled(store.as_ref(), "mainnet").unwrap();
        observe_default_lock_deployment(store.as_ref());
        // `.bit Account`'s binary, deployed under the first deployment's Type ID at block
        // 4,872,142 and under `.bit Account`'s own at 4,872,287 (its lineage)
        let account_type_id =
            hex::decode("4f170a048198408f4f4d36bdbcddcebe7a0ae85244d3ab08fd40a80cbfc70918")
                .unwrap();
        store
            .put_script_version(
                &account_binary,
                &ScriptVersionInfo {
                    version_hash: account_binary.clone(),
                    family_id: Some("bit-account".into()),
                    name: Some(".bit Account".into()),
                    type_id_deployments: vec![
                        (reference.clone(), 4_872_142),
                        (account_type_id, 4_872_287),
                    ],
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_version_by_family_direct("bit-account", &account_binary)
            .unwrap();
        if synced < 4_919_802 {
            store
                .put_script_reference_to_version_direct(1, &reference, &account_binary)
                .unwrap();
        }
        insert_by_script_cell(
            &store,
            &[0x43; 32],
            4_900_000,
            &default_lock_code_hash(),
            1,
            Some(&reference),
            Some(1),
        );
        // the reference's own counter holds that cell
        store
            .put_script_reference_info_direct(
                1,
                &reference,
                &ScriptReferenceInfo {
                    reference_hash: reference.clone(),
                    hash_type: 1,
                    type_cells_count: 1,
                    type_live_cells_count: 1,
                    ..Default::default()
                },
            )
            .unwrap();
        store.update_sync_tip(synced, &[0x5a; 32], 0).unwrap();
        let app = create_router(test_config(store)).await;
        let (status, json) = fetch_by_script(&app, &reference, "type", "type", 10, None).await;
        assert_eq!(status, StatusCode::OK, "{json}");
        let row = &json["data"][0];
        assert_eq!(row["typeScriptName"], name, "synced at {synced}: {json}");
        assert_eq!(row["typeScriptNameBy"], by, "synced at {synced}: {json}");
    }
}
