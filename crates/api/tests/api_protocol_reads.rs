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
/// The standard xUDT binary, which the testnet registry lists under `xudt`
/// (`docs/metadata/scripts/xudt.toml`): another family's binary for `.cell`'s
/// Type ID to run (lane U, fourth dispatch; the shape USDI Asset's testnet
/// Type ID held, lane X).
const XUDT_BINARY: &str = "50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95";
const OTHER_FAMILY_BLOCK: i64 = 23_201_600;
/// The binary testnet's `.cell` Type ID runs since block 23,213,534, in the
/// code cell `0x188d2103…:0` (`docs/metadata/scripts/dotcell-account.toml`,
/// listed since lane "protocol drift", V, with the two before it).
const DOTCELL_TESTNET_SINCE_23213534: &str =
    "ae2f3f10432e7635774b5a2cd9f9496482db53d001fff2461f54358d245d94e5";
const SINCE_23213534_BLOCK: i64 = 23_213_534;
const SINCE_23213534_CELL_TX: &str =
    "188d2103c980b03d5eca008f30686e2fb92c34894467431b08e557971ca3cd93";
const OTHER_FAMILY_CELL_TX: [u8; 32] = [0xc1; 32];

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
    /// The chain replaced its binary with one the registry lists under
    /// another family (the xUDT binary).
    OtherFamily,
    /// Its code cell holds the binary it runs on testnet since block
    /// 23,213,534 ([`DOTCELL_TESTNET_SINCE_23213534`]), as the chain has it.
    Since23213534,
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
        DotCellTypeId::Since23213534 => {
            let binary = bytes(DOTCELL_TESTNET_SINCE_23213534);
            let mut version = store.get_script_version(&binary).unwrap().unwrap();
            version
                .type_id_deployments
                .push((reference.clone(), SINCE_23213534_BLOCK));
            batch.put_script_version(&binary, &version);
            batch.put_script_reference_to_version(1, &reference, &binary);
            let cell_tx: [u8; 32] = bytes(SINCE_23213534_CELL_TX).try_into().unwrap();
            batch.put_live_code_cell(
                &reference,
                &cell_tx,
                0,
                &code_cell_row(&binary, true, &secp, 1, &[0x21; 20]),
            );
        }
        DotCellTypeId::OtherFamily => {
            let xudt = bytes(XUDT_BINARY);
            let mut version = store.get_script_version(&xudt).unwrap().unwrap();
            assert_eq!(version.family_id.as_deref(), Some("xudt"), "{version:?}");
            version
                .type_id_deployments
                .push((reference.clone(), OTHER_FAMILY_BLOCK));
            batch.put_script_version(&xudt, &version);
            batch.put_script_reference_to_version(1, &reference, &xudt);
            batch.put_live_code_cell(
                &reference,
                &OTHER_FAMILY_CELL_TX,
                0,
                &code_cell_row(&xudt, true, &secp, 1, &[0x21; 20]),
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
                // A binary the registry lists nowhere is no other family's
                // (lane U, sixth dispatch: the key every answer stating a
                // binary's `registered` carries).
                "otherFamily": null,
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
            "otherFamily": null,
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

/// Protocol drift round, lane W, step 3: F11 `protocol_binaries_registered`
/// reads the route's real answer over each store, as `ckbadger verify` does.
/// `.cell`'s Type ID running a binary the registry does not list leaves it
/// inconclusive (not fail: on testnet it is the standing state), one finding
/// naming the protocol, the Type ID, the binary, its code cell and block;
/// running the listed binary, it passes; with no Type ID of an item protocol
/// running a binary on the network, it is not applicable.
#[tokio::test]
async fn f11_holds_each_item_protocol_type_id_to_a_registered_binary_on_the_real_route() {
    use ckbadger_indexer::verify::api_checks::ProtocolBinariesRegistered;
    use ckbadger_indexer::verify::checks::CheckStatus;
    async fn f11(state: DotCellTypeId) -> ckbadger_indexer::verify::checks::CheckResult {
        let app = testnet_router(dotcell_testnet_store(state)).await;
        crate::api_verify::run_check_on_real_router(app, Box::new(ProtocolBinariesRegistered))
            .await
            .unwrap()
    }

    let delivered = f11(DotCellTypeId::Delivered).await;
    assert_eq!(delivered.status, CheckStatus::Inconclusive, "{delivered:?}");
    assert_eq!(delivered.items_checked, 1, "{delivered:?}");
    assert_eq!(delivered.items_failed, 0, "{delivered:?}");
    assert_eq!(
        delivered.detail.as_deref(),
        Some(
            "1 of 1 item-protocol Type ID references run a binary the registry does not list; \
             this explorer's reading of their cells was not checked against it"
        )
    );
    assert_eq!(delivered.findings.len(), 1, "{delivered:?}");
    assert_eq!(
        delivered.findings[0].entity,
        format!("dotcell-account · Type ID 0x{DOTCELL_TESTNET_TYPE_ID}")
    );
    assert_eq!(
        delivered.findings[0].details,
        vec![format!(
            "runs the binary {} (code cell {}:0, created at block {UPGRADE_BLOCK}), which the \
             registry does not list: this explorer's reading of dotcell-account cells was not \
             checked against it",
            hex0x(&DELIVERED),
            hex0x(&DELIVERED_CELL_TX)
        )]
    );

    let listed = f11(DotCellTypeId::Listed).await;
    assert_eq!(listed.status, CheckStatus::Pass, "{listed:?}");
    assert_eq!(listed.items_checked, 1, "{listed:?}");
    assert!(listed.findings.is_empty(), "{listed:?}");

    let unbound = f11(DotCellTypeId::Unbound).await;
    assert_eq!(unbound.status, CheckStatus::NotApplicable, "{unbound:?}");
    assert_eq!(
        unbound.detail.as_deref(),
        Some("GET /protocol-reads: no Type ID reference of the 9 item protocols runs a binary on testnet")
    );
}

/// Lane U, fourth dispatch: `.cell`'s Type ID running a binary the registry
/// lists under ANOTHER family (the xUDT binary). The route answers it
/// `registered: false` (not listed for `.cell`'s family, lane X) with the
/// binary's own family `xudt`; F11 stays `inconclusive` (the reading was
/// written against neither) and says whose binary it is, never "which the
/// registry does not list" of a binary it lists.
#[tokio::test]
async fn f11_names_another_familys_binary_as_that_familys() {
    use ckbadger_indexer::verify::api_checks::ProtocolBinariesRegistered;
    use ckbadger_indexer::verify::checks::CheckStatus;
    let store = dotcell_testnet_store(DotCellTypeId::OtherFamily);
    let app = testnet_router(store.clone()).await;
    let (status, answer) = get_json(&app, "/protocol-reads").await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let reference = protocol(&answer, "dotcell-account")["references"]
        .as_array()
        .unwrap()
        .iter()
        .find(|reference| reference["hashType"] == "type")
        .unwrap_or_else(|| panic!("{answer}"))
        .clone();
    assert_eq!(
        reference["binary"]["versionHash"],
        format!("0x{XUDT_BINARY}"),
        "{reference}"
    );
    assert_eq!(reference["binary"]["registered"], false, "{reference}");
    assert_eq!(reference["binary"]["familyId"], "xudt", "{reference}");
    // Lane U, sixth dispatch: the same fact in the shape every answer that
    // states a binary's `registered` gives it.
    assert_eq!(
        reference["binary"]["otherFamily"],
        serde_json::json!({ "familyId": "xudt", "familyName": "xUDT" }),
        "{reference}"
    );

    let app = testnet_router(store).await;
    let f11 =
        crate::api_verify::run_check_on_real_router(app, Box::new(ProtocolBinariesRegistered))
            .await
            .unwrap();
    assert_eq!(f11.status, CheckStatus::Inconclusive, "{f11:?}");
    assert_eq!((f11.items_checked, f11.items_failed), (1, 0), "{f11:?}");
    assert_eq!(
        f11.detail.as_deref(),
        Some(
            "1 of 1 item-protocol Type ID references run another family's binary; this \
             explorer's reading of their cells was not checked against it"
        )
    );
    assert_eq!(f11.findings.len(), 1, "{f11:?}");
    assert_eq!(
        f11.findings[0].entity,
        format!("dotcell-account · Type ID 0x{DOTCELL_TESTNET_TYPE_ID}")
    );
    assert_eq!(
        f11.findings[0].details,
        vec![format!(
            "runs xudt's binary 0x{XUDT_BINARY} (code cell {}:0, created at block \
             {OTHER_FAMILY_BLOCK}): this explorer's reading of dotcell-account cells was not \
             checked against it",
            hex0x(&OTHER_FAMILY_CELL_TX)
        )]
    );
}

/// Lane "protocol drift", V, second dispatch: testnet's `.cell` Type ID as
/// the chain has it since block 23,213,534 runs the binary
/// [`DOTCELL_TESTNET_SINCE_23213534`], which the registry lists for the
/// family since lane V's first dispatch (with the two binaries before it,
/// each `binary_pairs = "unread"`: their data-hash pairs are not `.cell`'s).
/// The route answers it `registered: true` of `.cell`'s family, and F11
/// passes on it: the inconclusive F11 gave every testnet store (the registry
/// listed one testnet binary, of 2026-09-23) is not the standing state of a
/// testnet store synced with this read.
#[tokio::test]
async fn f11_passes_on_the_binary_testnets_dotcell_type_id_runs_since_block_23213534() {
    use ckbadger_indexer::verify::api_checks::ProtocolBinariesRegistered;
    use ckbadger_indexer::verify::checks::CheckStatus;
    let store = dotcell_testnet_store(DotCellTypeId::Since23213534);
    let app = testnet_router(store.clone()).await;
    let (status, answer) = get_json(&app, "/protocol-reads").await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        protocol(&answer, "dotcell-account")["references"][0]["binary"],
        serde_json::json!({
            "versionHash": format!("0x{DOTCELL_TESTNET_SINCE_23213534}"),
            "registered": true,
            "familyId": "dotcell-account",
            "otherFamily": null,
            "codeCell": {
                "txHash": format!("0x{SINCE_23213534_CELL_TX}"),
                "outputIndex": 0,
                "blockNumber": SINCE_23213534_BLOCK,
            },
        }),
        "{answer}"
    );
    let f11 = crate::api_verify::run_check_on_real_router(
        testnet_router(store).await,
        Box::new(ProtocolBinariesRegistered),
    )
    .await
    .unwrap();
    assert_eq!(f11.status, CheckStatus::Pass, "{f11:?}");
    assert_eq!(f11.items_checked, 1, "{f11:?}");
    assert!(f11.findings.is_empty(), "{f11:?}");
}
