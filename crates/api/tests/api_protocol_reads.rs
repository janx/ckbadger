//! `/protocol-reads` (protocol drift round, lane W, step 2): the protocols
//! this explorer reads as items, and the binary each registered reference runs.

use crate::common::*;
use axum::http::StatusCode;
use ckbadger_indexer::label_import::run_label_import_bundled;
use ckbadger_store::types::ScriptVersionInfo;
use ckbadger_store::{CkbadgerStore, StoreBatch};
use std::sync::Arc;

/// `.cell`'s testnet Type ID (the registry's `dotcell-account.toml`) and the
/// one binary the registry lists under it.
const DOTCELL_TESTNET_TYPE_ID: &str =
    "e0706b176678181d982290d93dfcd82098e60cceaa4a87f10f32dcbcc91df1d9";
const DOTCELL_TESTNET_LISTED: &str =
    "76ed462c0278e2d3f1413ae6ac254210fb72a8cb2f2c87a1d9d5f37d4e06cc27";
/// A binary the registry does not list (a fixture's: the upgrade's own hash
/// was not read, plan appendix A).
pub(crate) const DELIVERED: [u8; 32] = [0x4e; 32];
/// The block of the fixture's upgrade (between testnet blocks 23,201,343 and
/// 23,206,788, where the first `.cell` name of layout 4 stands).
pub(crate) const UPGRADE_BLOCK: i64 = 23_201_500;
const LISTED_BLOCK: i64 = 19_000_000;
const LISTED_CELL_TX: [u8; 32] = [0xa1; 32];
pub(crate) const DELIVERED_CELL_TX: [u8; 32] = [0xb1; 32];

fn bytes(hex_str: &str) -> Vec<u8> {
    hex::decode(hex_str).unwrap()
}

fn hex0x(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(bytes))
}

/// What `.cell`'s Type ID runs in a fixture store.
pub(crate) enum DotCellTypeId {
    /// No code cell under it on this network: label import alone.
    Unbound,
    /// Its code cell holds the binary the registry lists.
    Listed,
    /// The chain replaced its binary with one the registry does not list.
    Delivered,
}

/// A testnet store as label import and the indexer leave it: the bundled
/// registry imported; then, as the indexer's Type ID lineage records a code
/// cell under `.cell`'s Type ID, the binary's version row (the deployment
/// block under the Type ID; for a binary the registry does not list, the
/// family, no registered reference), the reference's binding, and the live
/// code cell under the Type ID.
pub(crate) fn dotcell_testnet_store(state: DotCellTypeId) -> Arc<CkbadgerStore> {
    let store = test_store();
    run_label_import_bundled(store.as_ref(), "testnet").unwrap();
    let reference = bytes(DOTCELL_TESTNET_TYPE_ID);
    let listed = bytes(DOTCELL_TESTNET_LISTED);
    let secp = default_lock_code_hash();
    let mut batch = StoreBatch::new(store.as_ref());
    match state {
        DotCellTypeId::Unbound => {}
        DotCellTypeId::Listed => {
            let mut version = store.get_script_version(&listed).unwrap().unwrap();
            version
                .type_id_deployments
                .push((reference.clone(), LISTED_BLOCK));
            batch.put_script_version(&listed, &version);
            batch.put_script_reference_to_version(1, &reference, &listed);
            batch.put_live_code_cell(
                &reference,
                &LISTED_CELL_TX,
                0,
                &code_cell_row(&listed, true, &secp, 1, &[0x21; 20]),
            );
        }
        DotCellTypeId::Delivered => {
            let mut version = store.get_script_version(&listed).unwrap().unwrap();
            version
                .type_id_deployments
                .push((reference.clone(), LISTED_BLOCK));
            batch.put_script_version(&listed, &version);
            batch.put_script_version(
                &DELIVERED,
                &ScriptVersionInfo {
                    version_hash: DELIVERED.to_vec(),
                    family_id: Some("dotcell-account".to_string()),
                    name: version.name.clone(),
                    type_id_deployments: vec![(reference.clone(), UPGRADE_BLOCK)],
                    canonical_reference_hash: Some(reference.clone()),
                    canonical_hash_type: Some(1),
                    ..Default::default()
                },
            );
            batch.put_script_version_by_family("dotcell-account", &DELIVERED);
            batch.put_script_reference_to_version(1, &reference, &DELIVERED);
            batch.put_live_code_cell(
                &reference,
                &DELIVERED_CELL_TX,
                0,
                &code_cell_row(&DELIVERED, true, &secp, 1, &[0x21; 20]),
            );
        }
    }
    batch.commit().unwrap();
    store
}

/// A testnet router over `store`.
pub(crate) async fn testnet_router(store: Arc<CkbadgerStore>) -> axum::Router {
    let mut config = test_config(store);
    config.ckb_network = "testnet".to_string();
    create_router(config).await
}

fn protocol<'a>(answer: &'a serde_json::Value, family: &str) -> &'a serde_json::Value {
    answer["protocols"]
        .as_array()
        .unwrap()
        .iter()
        .find(|protocol| protocol["familyId"] == family)
        .unwrap_or_else(|| panic!("no protocol {family}: {answer}"))
}

/// Every data-hash reference of `protocol`'s, each a binary the registry lists
/// by definition: it runs itself, with no code cell, its family its version
/// row's on this store (`familyIds`: one of them; a binary the registry
/// validates for the other network's deployment has no row here, `null`).
fn assert_data_references_run_themselves(
    protocol: &serde_json::Value,
    family_ids: &[serde_json::Value],
) -> usize {
    let references = protocol["references"].as_array().unwrap();
    let data: Vec<_> = references
        .iter()
        .filter(|reference| reference["hashType"] != "type")
        .collect();
    for reference in &data {
        assert!(
            ["data", "data1", "data2"].contains(&reference["hashType"].as_str().unwrap()),
            "{protocol}"
        );
        let binary = &reference["binary"];
        assert_eq!(binary["versionHash"], reference["codeHash"], "{protocol}");
        assert_eq!(binary["registered"], true, "{protocol}");
        assert!(binary["codeCell"].is_null(), "{protocol}");
        assert!(family_ids.contains(&binary["familyId"]), "{protocol}");
    }
    data.len()
}

/// The route's answer for `.cell` on testnet after the chain replaced its
/// binary with one the registry does not list: its registered Type ID, first,
/// runs that binary, not registered, of the family, in the live code cell the
/// upgrade created at its block; the binaries the registry validates (the
/// mainnet deployment's three, which run alike on either network) by every
/// data hash type run themselves, listed by definition. Every protocol the
/// indexer reads as items is there, by family id, and nothing else.
#[tokio::test]
async fn the_protocol_reads_name_a_type_id_binary_the_registry_does_not_list() {
    let app = testnet_router(dotcell_testnet_store(DotCellTypeId::Delivered)).await;
    let (status, answer) = get_json(&app, "/protocol-reads").await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    if let Ok(path) = std::env::var("PROTOCOL_READS_ANSWER") {
        std::fs::write(path, serde_json::to_string_pretty(&answer).unwrap()).unwrap();
    }
    assert_eq!(answer["network"], "testnet", "{answer}");
    assert_eq!(
        answer["protocols"]
            .as_array()
            .unwrap()
            .iter()
            .map(|protocol| protocol["familyId"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec![
            "bit-account",
            "bit-cell",
            "did-ckb",
            "dotcell-account",
            "m-nft",
            "m-nft-class",
            "m-nft-issuer",
            "spore",
            "spore-cluster",
        ],
        "{answer}"
    );
    let dotcell = protocol(&answer, "dotcell-account");
    assert_eq!(
        dotcell["references"][0],
        serde_json::json!({
            "codeHash": format!("0x{DOTCELL_TESTNET_TYPE_ID}"),
            "hashType": "type",
            "binary": {
                "versionHash": hex0x(&DELIVERED),
                "registered": false,
                "familyId": "dotcell-account",
                "codeCell": {
                    "txHash": hex0x(&DELIVERED_CELL_TX),
                    "outputIndex": 0,
                    "blockNumber": UPGRADE_BLOCK,
                },
            },
        }),
        "{answer}"
    );
    assert_eq!(
        dotcell["references"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|reference| reference["hashType"] == "type")
            .count(),
        1,
        "{answer}"
    );
    assert_eq!(
        assert_data_references_run_themselves(dotcell, &[serde_json::Value::Null]),
        3 * 3,
        "{answer}"
    );
    // Spore registers its binaries by data hash alone: each runs itself, the
    // testnet deployments' of the family, mainnet's with no row here
    let spore = protocol(&answer, "spore");
    let spore_data = assert_data_references_run_themselves(
        spore,
        &[serde_json::json!("spore"), serde_json::Value::Null],
    );
    assert_eq!(
        spore_data,
        spore["references"].as_array().unwrap().len(),
        "{answer}"
    );
    assert!(
        spore["references"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reference| reference["binary"]["familyId"] == "spore"),
        "{answer}"
    );
    // the Type IDs no code cell stands under in this store run nothing
    for family in ["bit-account", "bit-cell", "did-ckb", "m-nft-issuer"] {
        let references = protocol(&answer, family)["references"].as_array().unwrap();
        let by_type: Vec<_> = references
            .iter()
            .filter(|reference| reference["hashType"] == "type")
            .collect();
        assert!(!by_type.is_empty(), "{family}: {answer}");
        for reference in by_type {
            assert!(reference["binary"].is_null(), "{family}: {answer}");
        }
    }
}

/// Before the upgrade the Type ID runs the binary the registry lists: the
/// same answer says `registered: true`, with that binary's code cell; with no
/// code cell under it the Type ID runs nothing (`binary: null`).
#[tokio::test]
async fn a_type_id_running_the_listed_binary_is_registered_and_one_unbound_runs_nothing() {
    let app = testnet_router(dotcell_testnet_store(DotCellTypeId::Listed)).await;
    let (status, answer) = get_json(&app, "/protocol-reads").await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        protocol(&answer, "dotcell-account")["references"][0]["binary"],
        serde_json::json!({
            "versionHash": format!("0x{DOTCELL_TESTNET_LISTED}"),
            "registered": true,
            "familyId": "dotcell-account",
            "codeCell": {
                "txHash": hex0x(&LISTED_CELL_TX),
                "outputIndex": 0,
                "blockNumber": LISTED_BLOCK,
            },
        })
    );

    let app = testnet_router(dotcell_testnet_store(DotCellTypeId::Unbound)).await;
    let (status, answer) = get_json(&app, "/protocol-reads").await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        protocol(&answer, "dotcell-account")["references"][0],
        serde_json::json!({
            "codeHash": format!("0x{DOTCELL_TESTNET_TYPE_ID}"),
            "hashType": "type",
            "binary": null,
        }),
        "{answer}"
    );
}

/// A binding with no live code cell under the Type ID is a state no writer
/// leaves (the indexer binds a Type ID from the code cell it creates and
/// unbinds it when the cell goes): the store contradicting itself, refused
/// with the reference named, never answered as a binary with no cell.
#[tokio::test]
async fn a_type_id_binding_with_no_live_code_cell_is_refused() {
    let store = dotcell_testnet_store(DotCellTypeId::Unbound);
    store
        .put_script_reference_to_version_direct(
            1,
            &bytes(DOTCELL_TESTNET_TYPE_ID),
            &bytes(DOTCELL_TESTNET_LISTED),
        )
        .unwrap();
    let app = testnet_router(store).await;
    let (status, answer) = get_json(&app, "/protocol-reads").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{answer}");
    let message = answer["message"].as_str().unwrap();
    assert!(message.contains(DOTCELL_TESTNET_TYPE_ID), "{message}");
    assert!(message.contains("0 live code cells"), "{message}");
}
