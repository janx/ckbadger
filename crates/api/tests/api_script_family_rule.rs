//! Protocol drift round, lane X: a registered Type ID may run another
//! family's binary, and the API answers a store that holds the shape.
//!
//! The real shape (testnet, read from a node by the lead on 2026-12-06): USDI
//! Asset's registered Type ID (args `0xf0bad054…0f0b`, type hash
//! `0xcc9dc33e…7037`) first held the standard xUDT binary (block 15,069,956,
//! data hash `0x50bd8d66…1b95`, which `xudt.toml` lists under xUDT's own Type
//! ID) and from block 15,880,637 USDI Asset's own binary (`0x28a734e1…94d8`).
//! The fixture's code cells are the real bytes (the indexer's
//! `tests/fixtures/testnet_type_id_code_*.bin`), the registry the BUNDLED
//! testnet one; xUDT's own Type ID is not deployed (its args are not among the
//! facts read). Block 1 deploys the xUDT binary under USDI's Type ID beside a
//! cell under the binary by `data1`; block 2 a cell under USDI's Type ID
//! (between); with the upgrade, block 3 replaces the binary with USDI Asset's
//! own and block 4 adds a second cell under the Type ID (after).

use crate::api_layout_pins::{hex32, lock_hash, plain, typed, Chain, FUND, GENESIS_CELLBASE};
use crate::api_registry_pairs::{app_on_seeded, App, Written};
use crate::common::*;
use ckbadger_indexer::rpc::{BlockResponseWithCycles, Script};

const XUDT_CODE: &[u8] =
    include_bytes!("../../indexer/tests/fixtures/testnet_type_id_code_15069956_xudt.bin");
const USDI_CODE: &[u8] =
    include_bytes!("../../indexer/tests/fixtures/testnet_type_id_code_15880637_usdi_asset.bin");
const USDI_TYPE_ID: &str = "0xcc9dc33ef234e14bc788c43a4848556a5fb16401a04662fc55db9bb201987037";
const XUDT_TYPE_ID: &str = "0x25c29dc317811a6f6f3985a7a9ebc4838bd388d19d0feeecf0bcd60f6c0975bb";
const XUDT_BINARY: &str = "0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95";
const USDI_BINARY: &str = "0x28a734e118e2f972004f44063a2e795088ca2ed1340dc48ad85ac9d84dcc94d8";

const DEPLOY: u16 = 0x0d01;
const USDI_CELL: u16 = 0x0d02;
const UPGRADE: u16 = 0x0d03;
const USDI_CELL_2: u16 = 0x0d04;
const AMOUNT: [u8; 16] = [7; 16];

fn usdi_type_id() -> Script {
    Script {
        code_hash: hex32(ckbadger_store::keys::TYPE_ID_CODE_HASH),
        hash_type: "type".to_string(),
        args: "0xf0bad0541211603bf14946e09ceac920dd7ed4f862f0ffd53d0d477d6e1d0f0b".to_string(),
    }
}

fn under(code_hash: &str, hash_type: &str, seed: u8) -> Script {
    Script {
        code_hash: code_hash.to_string(),
        hash_type: hash_type.to_string(),
        args: format!("0x{}", hex::encode([seed; 32])),
    }
}

fn fixture(upgraded: bool) -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let deploy = c.tx(
        DEPLOY,
        vec![c.input(GENESIS_CELLBASE, 0)],
        vec![
            typed(40_000, 0x31, usdi_type_id(), XUDT_CODE),
            typed(200, 0x32, under(XUDT_BINARY, "data1", 0x51), &AMOUNT),
            plain(FUND - 40_201, 0x33),
        ],
    );
    let b1 = c.block(1, 0, vec![deploy]);
    let cell = c.tx(
        USDI_CELL,
        vec![c.input(GENESIS_CELLBASE, 1)],
        vec![
            typed(200, 0x34, under(USDI_TYPE_ID, "type", 0x52), &AMOUNT),
            plain(FUND - 201, 0x35),
        ],
    );
    let b2 = c.block(2, 0, vec![cell]);
    let mut blocks = vec![genesis, b1, b2];
    if upgraded {
        let upgrade = c.tx(
            UPGRADE,
            vec![
                c.input(DEPLOY, 0),
                c.input(GENESIS_CELLBASE, 2),
                c.input(GENESIS_CELLBASE, 3),
            ],
            vec![
                typed(120_000, 0x31, usdi_type_id(), USDI_CODE),
                plain(40_000 + 2 * FUND - 120_001, 0x36),
            ],
        );
        blocks.push(c.block(3, 0, vec![upgrade]));
        let second = c.tx(
            USDI_CELL_2,
            vec![c.input(GENESIS_CELLBASE, 4)],
            vec![
                typed(200, 0x37, under(USDI_TYPE_ID, "type", 0x53), &AMOUNT),
                plain(FUND - 201, 0x38),
            ],
        );
        blocks.push(c.block(4, 0, vec![second]));
    }
    (c, blocks)
}

/// The binding a real genesis gives the default lock's Type ID (its code cell
/// is a genesis Type ID cell): the fixture's genesis carries no code cell, and
/// the script list refuses a registered reference with cells and no binding.
/// Written after the sync, so the family rows do not count the default lock's
/// cells (no route this test asks reads them).
pub(crate) fn genesis_default_lock(store: &ckbadger_store::CkbadgerStore) {
    let default_lock = default_lock_code_hash();
    let (binary, _) = store
        .list_script_versions()
        .unwrap()
        .into_iter()
        .find(|(_, version)| {
            version
                .registered_references
                .contains(&(default_lock.clone(), 1))
        })
        .expect("the bundled registry registers the default lock's Type ID");
    // In genesis's scope, as the indexer writes a binding (a block's journal).
    ckbadger_store::commit_journaled(store, |batch| {
        batch
            .at(0)
            .put_script_reference_to_version(1, &default_lock, &binary);
    })
    .unwrap();
}

async fn lookup(app: &App, pairs: &[(&str, &str)]) -> (axum::http::StatusCode, serde_json::Value) {
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let scripts: Vec<_> = pairs
        .iter()
        .map(|(code_hash, hash_type)| serde_json::json!({"codeHash": code_hash, "hashType": hash_type}))
        .collect();
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::json!({ "scripts": scripts }).to_string(),
        ))
        .unwrap();
    let response = app.app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap())
}

/// Every route that names a script's family or version answers a store that
/// holds the shape, between and after, written by either sync path: the
/// script list, both families' detail, the reference lookup, both code cells'
/// cell answers, `/protocol-reads`, a cell and an address under each
/// reference. And what each says: USDI Asset's Type ID is USDI Asset's
/// (named, counted, its reference row running the xUDT binary between), the
/// xUDT binary is xUDT's version, registered for xUDT and not for USDI Asset
/// (the code cell's lineage under USDI's Type ID), and each family's answer
/// names the other's part in the shape (additive fields).
#[tokio::test]
async fn every_route_naming_a_script_answers_a_store_where_a_registered_type_id_runs_another_familys_binary(
) {
    for written in [Written::Live, Written::Bulk] {
        for upgraded in [false, true] {
            let case = format!("{written:?}, upgraded {upgraded}");
            let app =
                app_on_seeded("testnet", written, fixture(upgraded), &genesis_default_lock).await;
            let tx = |tag: u16| hex32(app.chain.tx_hash(tag));
            let mut paths = vec![
                "/scripts".to_string(),
                "/scripts/USDI%20Asset".to_string(),
                "/scripts/xUDT".to_string(),
                "/protocol-reads".to_string(),
                format!("/cells/{}/0", tx(DEPLOY)),
                format!("/cells/{}/1", tx(DEPLOY)),
                format!("/cells/{}/0", tx(USDI_CELL)),
                format!("/addresses/{}", lock_hash(0x32)),
                format!("/addresses/{}", lock_hash(0x34)),
            ];
            if upgraded {
                paths.push(format!("/cells/{}/0", tx(UPGRADE)));
            }
            let mut answers = std::collections::HashMap::new();
            let mut wrong = Vec::new();
            for path in &paths {
                let (status, body) = get_json(&app.app, path).await;
                if status == axum::http::StatusCode::OK {
                    answers.insert(path.clone(), body);
                } else {
                    wrong.push(format!("{path}: {status} {body}"));
                }
            }
            let (status, looked_up) = lookup(
                &app,
                &[
                    (USDI_TYPE_ID, "type"),
                    (XUDT_TYPE_ID, "type"),
                    (XUDT_BINARY, "data1"),
                ],
            )
            .await;
            if status != axum::http::StatusCode::OK {
                wrong.push(format!("/scripts/lookup: {status} {looked_up}"));
            }
            assert!(wrong.is_empty(), "{case}: {wrong:#?}");

            // USDI's Type ID is USDI Asset's, whatever it runs.
            let usdi_pair = &looked_up[&format!("{USDI_TYPE_ID}:type")];
            assert_eq!(usdi_pair["familyId"], "usdi-asset", "{case}");
            assert_eq!(usdi_pair["name"], "USDI Asset", "{case}");
            let runs = if upgraded { USDI_BINARY } else { XUDT_BINARY };
            assert_eq!(usdi_pair["codeHash"], runs, "{case}");
            assert_eq!(
                usdi_pair["registered"], upgraded,
                "{case}: registered for USDI Asset only once it runs USDI Asset's binary"
            );
            let xudt_pair = &looked_up[&format!("{XUDT_BINARY}:data1")];
            assert_eq!(xudt_pair["familyId"], "xudt", "{case}");
            assert_eq!(xudt_pair["registered"], true, "{case}");

            let usdi = &answers["/scripts/USDI%20Asset"];
            let reference = usdi["references"]
                .as_array()
                .unwrap()
                .iter()
                .find(|reference| reference["referenceHash"] == USDI_TYPE_ID)
                .unwrap_or_else(|| panic!("{case}: USDI's Type ID in its family: {usdi}"));
            assert_eq!(reference["currentVersionHash"], runs, "{case}");
            let others = usdi["binariesOfOtherFamilies"]
                .as_array()
                .unwrap_or_else(|| panic!("{case}: {usdi}"));
            assert_eq!(
                others,
                &vec![serde_json::json!({
                    "versionHash": XUDT_BINARY,
                    "familyId": "xudt",
                    "familyName": "xUDT",
                    "typeScriptHash": USDI_TYPE_ID,
                    "blockNumber": 1,
                })],
                "{case}: the binary USDI Asset's Type ID ran that is xUDT's"
            );
            let xudt = &answers["/scripts/xUDT"];
            let version = xudt["versions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|version| version["versionHash"] == XUDT_BINARY)
                .unwrap_or_else(|| panic!("{case}: the xUDT binary in xUDT: {xudt}"));
            assert_eq!(version["registered"], true, "{case}");
            assert_eq!(
                version["deployedUnderOtherFamilies"],
                serde_json::json!([{
                    "typeScriptHash": USDI_TYPE_ID,
                    "familyId": "usdi-asset",
                    "familyName": "USDI Asset",
                    "blockNumber": 1,
                }]),
                "{case}: the xUDT version says another family's Type ID deployed it"
            );
            assert!(
                xudt["binariesOfOtherFamilies"]
                    .as_array()
                    .unwrap()
                    .is_empty(),
                "{case}"
            );

            let code_cell = &answers[&format!("/cells/{}/0", tx(DEPLOY))];
            let lineage = code_cell["codeCell"]["typeIdVersions"]
                .as_array()
                .unwrap_or_else(|| panic!("{case}: {code_cell}"));
            let marker = lineage
                .iter()
                .find(|marker| marker["versionHash"] == XUDT_BINARY)
                .unwrap_or_else(|| panic!("{case}: {code_cell}"));
            assert_eq!(marker["typeScriptHash"], USDI_TYPE_ID, "{case}");
            assert_eq!(
                marker["registered"], false,
                "{case}: the xUDT binary is not registered for USDI Asset's Type ID"
            );
            if upgraded {
                let upgraded_cell = &answers[&format!("/cells/{}/0", tx(UPGRADE))];
                let lineage = upgraded_cell["codeCell"]["typeIdVersions"]
                    .as_array()
                    .unwrap();
                let usdi_marker = lineage
                    .iter()
                    .find(|marker| marker["versionHash"] == USDI_BINARY)
                    .unwrap();
                assert_eq!(usdi_marker["registered"], true, "{case}");
            }
        }
    }
}

/// Lane U, sixth dispatch: every answer that states a binary's `registered`
/// for a reference says whose the binary is where it is another family's
/// (`otherFamily: {familyId, familyName}`, lane X's rule), so `registered:
/// false` of the xUDT binary under USDI Asset's Type ID is told from a binary
/// the registry lists nowhere: the code cell's Type ID lineage (the lead's
/// measurement on a real testnet store: the entry said `registered: false`
/// and nothing more) and the lookup of USDI's Type ID while it runs the xUDT
/// binary. Where the binary is the reference's family's (USDI Asset's own
/// binary after the upgrade, the xUDT binary by `data1`) it is `null`.
#[tokio::test]
async fn every_answer_that_says_registered_false_of_another_familys_binary_says_whose() {
    let xudt = serde_json::json!({ "familyId": "xudt", "familyName": "xUDT" });
    for written in [Written::Live, Written::Bulk] {
        for upgraded in [false, true] {
            let case = format!("{written:?}, upgraded {upgraded}");
            let app =
                app_on_seeded("testnet", written, fixture(upgraded), &genesis_default_lock).await;
            let tx = |tag: u16| hex32(app.chain.tx_hash(tag));

            let mut cells = vec![tx(DEPLOY)];
            if upgraded {
                cells.push(tx(UPGRADE));
            }
            for code_cell in cells {
                let (status, answer) = get_json(&app.app, &format!("/cells/{code_cell}/0")).await;
                assert_eq!(status, axum::http::StatusCode::OK, "{case}: {answer}");
                let lineage = answer["codeCell"]["typeIdVersions"]
                    .as_array()
                    .unwrap_or_else(|| panic!("{case}: {answer}"));
                for marker in lineage {
                    let (registered, other) = if marker["versionHash"] == XUDT_BINARY {
                        (false, xudt.clone())
                    } else {
                        (true, serde_json::Value::Null)
                    };
                    assert_eq!(marker["registered"], registered, "{case}: {marker}");
                    assert_eq!(marker["otherFamily"], other, "{case}: {marker}");
                }
                assert!(
                    lineage
                        .iter()
                        .any(|marker| marker["versionHash"] == XUDT_BINARY),
                    "{case}: the xUDT binary's entry under USDI's Type ID: {answer}"
                );
            }

            let (status, looked_up) =
                lookup(&app, &[(USDI_TYPE_ID, "type"), (XUDT_BINARY, "data1")]).await;
            assert_eq!(status, axum::http::StatusCode::OK, "{case}: {looked_up}");
            let usdi_pair = &looked_up[&format!("{USDI_TYPE_ID}:type")];
            if upgraded {
                assert_eq!(usdi_pair["registered"], true, "{case}: {usdi_pair}");
                assert!(usdi_pair["otherFamily"].is_null(), "{case}: {usdi_pair}");
            } else {
                assert_eq!(usdi_pair["registered"], false, "{case}: {usdi_pair}");
                assert_eq!(usdi_pair["otherFamily"], xudt, "{case}: {usdi_pair}");
            }
            let xudt_pair = &looked_up[&format!("{XUDT_BINARY}:data1")];
            assert!(xudt_pair["otherFamily"].is_null(), "{case}: {xudt_pair}");
            assert!(
                xudt_pair
                    .as_object()
                    .is_some_and(|pair| pair.contains_key("otherFamily")),
                "{case}: the key is there, null: {xudt_pair}"
            );
        }
    }
}
