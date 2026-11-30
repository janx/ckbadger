//! Lane I6B: a script version's words — its name, description, website and
//! category — are its FAMILY's, read from the family row
//! (`utils::version_words`). The fixture is the state a registry rename leaves
//! on a store written before it: a Type ID lineage version row whose stored
//! copy still says the OLD words, under a family row that says the NEW ones
//! (label import renames the family row; the block writer copied the
//! template's words into the lineage row at birth and nothing rewrites them).
//! Every route that names a version serves the new words.

use crate::common::*;

const FAMILY: &str = "gamma";
const OLD: (&str, &str, &str, &str) = (
    "Gamma",
    "the old words",
    "https://old.example",
    "old-category",
);
const NEW: (&str, &str, &str, &str) = (
    "gamma, renamed",
    "the new words",
    "https://new.example",
    "nft",
);
/// The lineage version's binary, the args of its Type ID, and its code cell.
const BINARY: [u8; 32] = [0x47; 32];
const TYPE_ID_ARGS: [u8; 32] = [0x52; 32];
const CODE_CELL_TX: [u8; 32] = [0x63; 32];

/// The Type ID type script's code hash.
fn type_id_code_hash() -> [u8; 32] {
    hex::decode("00000000000000000000000000000000000000000000000000545950455f4944")
        .unwrap()
        .try_into()
        .unwrap()
}

/// The lineage version's Type ID reference: the hash of its code cell's type script.
fn reference() -> Vec<u8> {
    ckbadger_common::script_hash(&type_id_code_hash(), 1, &TYPE_ID_ARGS).to_vec()
}
const DEPLOYED_AT: i64 = 10;

fn header(timestamp: i64, epoch_number: i64) -> CachedBlockHeader {
    CachedBlockHeader {
        hash: vec![timestamp as u8; 32],
        timestamp,
        epoch_number,
        epoch_index: 0,
        epoch_length: 1800,
        dao: vec![0; 32],
        transactions_count: 1,
        uncles_count: 0,
        proposals_count: 0,
        compact_target: 0,
        miner_lock_hash: None,
        cycles: None,
        chain_time_ms: timestamp,
    }
}

/// The family row under its NEW words and name index, and a Type ID lineage
/// version of it whose stored copy says the OLD words, deployed at
/// [`DEPLOYED_AT`] by a code cell holding its binary.
fn renamed_family_over_a_stale_lineage_copy() -> std::sync::Arc<CkbadgerStore> {
    let store = test_store();
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        FAMILY,
        &ScriptFamilyInfo {
            family_id: FAMILY.into(),
            name: NEW.0.into(),
            description: Some(NEW.1.into()),
            website: Some(NEW.2.into()),
            category: Some(NEW.3.into()),
            versions_count: 1,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name(NEW.0, FAMILY);
    batch.put_script_version(
        &BINARY,
        &ScriptVersionInfo {
            version_hash: BINARY.to_vec(),
            family_id: Some(FAMILY.into()),
            name: Some(OLD.0.into()),
            description: Some(OLD.1.into()),
            website: Some(OLD.2.into()),
            category: Some(OLD.3.into()),
            type_id_deployments: vec![(reference(), DEPLOYED_AT)],
            canonical_reference_hash: Some(reference()),
            canonical_hash_type: Some(1),
            ..Default::default()
        },
    );
    batch.put_script_version_by_family(FAMILY, &BINARY);
    batch.put_block_header(0, &header(1_573_852_190_812, 0));
    batch.put_block_header(DEPLOYED_AT, &header(1_700_000_000_000, 42));
    batch.put_cell(
        &CODE_CELL_TX,
        0,
        &LiveCellInfo {
            capacity: 10_000_000_000,
            lock_code_hash: [0x20; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some(type_id_code_hash()),
            type_hash_type: Some(1),
            type_args: Some(TYPE_ID_ARGS.to_vec()),
            data_size: 32,
            udt_amount: None,
            data_hash: Some(BINARY),
        },
        DEPLOYED_AT,
    );
    batch.put_cell_by_type(&reference(), DEPLOYED_AT, &CODE_CELL_TX, 0);
    batch.put_cell_by_data_hash(
        &BINARY,
        DEPLOYED_AT,
        &CODE_CELL_TX,
        0,
        code_cell_place(0, 1_700_000_000_000),
    );
    batch.put_tx_hash_map(&CODE_CELL_TX, DEPLOYED_AT, 0);
    batch.put_tx_index(
        DEPLOYED_AT,
        0,
        &TxIndexEntry {
            tx_hash: CODE_CELL_TX,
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
    batch.commit().unwrap();
    store
}

#[tokio::test]
async fn the_family_page_names_a_lineage_version_by_its_family() {
    let app = create_router(test_config(renamed_family_over_a_stale_lineage_copy())).await;
    let (status, json) = get_json(&app, "/scripts/gamma%2C%20renamed").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let version = &json["versions"][0];
    assert_eq!(
        version["versionHash"],
        format!("0x{}", hex::encode(BINARY)),
        "{json}"
    );
    assert_eq!(version["name"], NEW.0, "{json}");
    assert_eq!(version["description"], NEW.1, "{json}");
    assert_eq!(version["website"], NEW.2, "{json}");
}

#[tokio::test]
async fn hardforks_names_a_lineage_version_by_its_family() {
    let mut config = test_config(renamed_family_over_a_stale_lineage_copy());
    let rpc = MockServer::start().await;
    mount_consensus_rpc(&rpc, mainnet_get_consensus_result()).await;
    config.ckb_rpc_url = rpc.uri();
    let app = create_router(config).await;
    let (status, json) = get_json(&app, "/hardforks").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let marks = json["scriptDeployments"].as_array().unwrap();
    assert_eq!(marks.len(), 1, "{json}");
    assert_eq!(marks[0]["familyName"], NEW.0, "{json}");
    assert_eq!(marks[0]["versionName"], NEW.0, "{json}");
}

#[tokio::test]
async fn search_by_a_lineage_version_hash_names_it_by_its_family() {
    let app = create_router(test_config(renamed_family_over_a_stale_lineage_copy())).await;
    let (status, json) = get_json(&app, &format!("/search?q=0x{}", hex::encode(BINARY))).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let script = json["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["resultType"] == "script")
        .unwrap_or_else(|| panic!("no script result: {json}"));
    assert_eq!(script["label"], format!("Script {}", NEW.0), "{json}");
}

#[tokio::test]
async fn the_lookup_gives_a_lineage_version_its_family_category() {
    let app = create_router(test_config(renamed_family_over_a_stale_lineage_copy())).await;
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/scripts/lookup")
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    r#"{{"scripts":[{{"codeHash":"0x{}","hashType":"data"}}]}}"#,
                    hex::encode(BINARY)
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let pair = &json[format!("0x{}:data", hex::encode(BINARY))];
    assert_eq!(pair["resolutionState"], "resolved", "{json}");
    assert_eq!(pair["decoderType"], NEW.3, "{json}");
}

/// A version row with no family is a binary the registry does not name: no
/// writer gives it a name, and the rule refuses one that has one, naming its
/// hash, instead of serving the stored copy.
#[tokio::test]
async fn a_named_version_with_no_family_is_refused_with_its_hash() {
    let store = test_store();
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_version(
        &BINARY,
        &ScriptVersionInfo {
            version_hash: BINARY.to_vec(),
            name: Some(OLD.0.into()),
            lock_cells_count: 1,
            lock_live_cells_count: 1,
            ..Default::default()
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, &format!("/search?q=0x{}", hex::encode(BINARY))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json.to_string().contains(&format!(
            "script version 0x{} has no family but holds the name",
            hex::encode(BINARY)
        )),
        "{json}"
    );
}
