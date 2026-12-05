use crate::common::*;

fn put_canonical_script_tx(
    batch: &mut StoreBatch<'_>,
    hash: &[u8],
    block: i64,
    index: i32,
    outputs: i16,
) {
    batch.put_tx_hash_map(hash, block, index);
    batch.put_tx_index(
        block,
        index,
        &TxIndexEntry {
            tx_hash: hash.try_into().expect("fixture tx hash width"),
            is_cellbase: false,
            timestamp: 1_704_153_601_000,
            inputs_count: 1,
            outputs_count: outputs,
            fee: 0,
            tx_size: 1,
            cycles: None,
            semantic_tags: 0,
        },
    );
}

fn set_script_fixture_block_tx_count(store: &CkbadgerStore, block: i64, count: i32) {
    let mut header = store
        .get_block_header(block)
        .expect("read fixture header")
        .expect("fixture block must exist");
    header.transactions_count = count;
    let mut batch = StoreBatch::new(store);
    batch.put_block_header(block, &header);
    batch.commit().expect("update fixture header");
}

#[tokio::test]
async fn test_multisig_never_signed_requires_complete_custodian_spend_evidence() {
    use ckbadger_store::types::AddressBalance;

    let store = test_store();
    let family_id = "multisig-evidence";
    let version = [0x91; 32];
    // Each reference is the derived hash of its code cell's type script
    // (code 0x61.., `type`, args [n]), in ascending order as the response
    // lists them, so `refs[0]` (the canonical one) comes first.
    let mut refs: Vec<(u8, Vec<u8>)> = (1..=3u8)
        .map(|n| (n, compute_script_hash(&[0x61; 32], 1, &[n])))
        .collect();
    refs.sort_by(|a, b| a.1.cmp(&b.1));
    let (type_args, refs): (Vec<u8>, Vec<Vec<u8>>) = refs.into_iter().unzip();
    let multisig =
        hex::decode("5c5069eb0857efc65e1bca0c07df34c31663b3622fd3876c876320fc9634e2a8").unwrap();
    seed_block_headers_at(
        &store,
        &[
            (9, utc_ms("2024-01-02T00:00:01Z")),
            (10, utc_ms("2024-01-01T23:59:59Z")),
        ],
    );
    set_script_fixture_block_tx_count(&store, 10, 3);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        family_id,
        &ScriptFamilyInfo {
            family_id: family_id.to_string(),
            name: "Multisig Evidence".to_string(),
            versions_count: 1,
            lock_cells_count: 3,
            live_cells_count: 3,
            cells_count: 3,
            owned_capacity_sum: 300,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("Multisig Evidence", family_id);
    batch.put_script_version_by_family(family_id, &version);
    batch.put_script_version(
        &version,
        &ScriptVersionInfo {
            version_hash: version.to_vec(),
            family_id: Some(family_id.to_string()),
            registered_references: refs.iter().map(|r| (r.clone(), 1)).collect(),
            type_id_deployments: refs.iter().map(|r| (r.clone(), 10)).collect(),
            canonical_reference_hash: Some(refs[0].clone()),
            canonical_hash_type: Some(1),
            lock_cells_count: 3,
            lock_live_cells_count: 3,
            lock_owned_capacity_sum: 300,
            ..Default::default()
        },
    );
    for (i, reference) in refs.iter().enumerate() {
        let tx = vec![0x20 + i as u8; 32];
        put_canonical_script_tx(&mut batch, &tx, 10, i as i32, 1);
        // Each code cell has its own multisig lock; its address is the derived hash.
        let lock_args = vec![0x45 + i as u8; 20];
        let lock_hash = compute_script_hash(&multisig, 1, &lock_args);
        batch.put_script_reference_info(
            1,
            reference,
            &ScriptReferenceInfo {
                reference_hash: reference.clone(),
                hash_type: 1,
                lock_cells_count: 1,
                lock_live_cells_count: 1,
                lock_owned_capacity_sum: 100,
                ..Default::default()
            },
        );
        batch.put_script_reference_to_version(1, reference, &version);
        batch.put_cell(
            &tx,
            0,
            &LiveCellInfo {
                capacity: 100_00000000,
                lock_code_hash: multisig.clone().try_into().unwrap(),
                lock_hash_type: 1,
                lock_args,
                type_code_hash: Some([0x61; 32]),
                type_hash_type: Some(1),
                type_args: Some(vec![type_args[i]]),
                data_size: 32,
                udt_amount: None,
                data_hash: Some(version),
            },
            10,
        );
        batch.put_cell_by_type(reference, 10, &tx, 0);
        batch.put_cell_by_data_hash(
            &version,
            10,
            &tx,
            0,
            code_cell_place(i as u32, utc_ms("2024-01-01T23:59:59Z")),
        );
        batch.put_live_code_cell(
            reference,
            &tx,
            0,
            &code_cell_row(&version, false, &multisig, 1, &[0x45 + i as u8; 20]),
        );
        if i < 2 {
            batch.put_addr_balance(
                &lock_hash,
                &AddressBalance {
                    total_cells_count: if i == 0 { 1 } else { 2 },
                    live_cells_count: 1,
                    ..Default::default()
                },
            );
        }
    }
    batch.commit().unwrap();
    let app = create_router(test_config(store.clone())).await;
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/scripts/Multisig%20Evidence")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let detail: serde_json::Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let references = detail["references"].as_array().unwrap();
    assert_eq!(references.len(), 3);
    assert_eq!(references[0]["custody"]["witnessState"], "never_signed");
    assert_eq!(references[1]["custody"]["witnessState"], "unavailable");
    assert_eq!(references[2]["custody"]["witnessState"], "unavailable");
    assert_eq!(detail["history"].as_array().unwrap().len(), 3);
    if let Ok(dir) = std::env::var("CKBADGER_SCRIPT_FIXTURE_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            format!("{dir}/multisig-evidence-detail.json"),
            serde_json::to_vec_pretty(&detail).unwrap(),
        )
        .unwrap();
    }
}

#[tokio::test]
async fn test_type_reference_keeps_same_binary_multiple_holders_but_flags_different_binaries() {
    for different_binary in [false, true] {
        let store = test_store();
        let version = [0x81; 32];
        // The type reference is the derived hash of the code cells' type script.
        let reference = compute_script_hash(&[0x61; 32], 1, &[]);
        seed_block_headers_at(&store, &[(10, 1_700_000_000_000)]);
        set_script_fixture_block_tx_count(&store, 10, 2);
        let mut batch = StoreBatch::new(store.as_ref());
        batch.put_script_family(
            "mixed-holders",
            &ScriptFamilyInfo {
                family_id: "mixed-holders".to_string(),
                name: "Mixed Holders".to_string(),
                versions_count: 1,
                lock_cells_count: 2,
                live_cells_count: 2,
                cells_count: 2,
                owned_capacity_sum: 200,
                ..Default::default()
            },
        );
        batch.put_script_family_by_name("Mixed Holders", "mixed-holders");
        batch.put_script_version_by_family("mixed-holders", &version);
        batch.put_script_version(
            &version,
            &ScriptVersionInfo {
                version_hash: version.to_vec(),
                family_id: Some("mixed-holders".to_string()),
                registered_references: vec![(reference.clone(), 1)],
                type_id_deployments: Vec::new(),
                canonical_reference_hash: Some(reference.clone()),
                canonical_hash_type: Some(1),
                lock_cells_count: 2,
                lock_live_cells_count: 2,
                lock_owned_capacity_sum: 200,
                ..Default::default()
            },
        );
        batch.put_script_reference_info(
            1,
            &reference,
            &ScriptReferenceInfo {
                reference_hash: reference.clone(),
                hash_type: 1,
                lock_cells_count: 2,
                lock_live_cells_count: 2,
                lock_owned_capacity_sum: 200,
                ..Default::default()
            },
        );
        batch.put_script_reference_to_version(1, &reference, &version);
        for i in 0..2u8 {
            let tx = vec![0x91 + i; 32];
            put_canonical_script_tx(&mut batch, &tx, 10, i32::from(i), 1);
            batch.put_cell(
                &tx,
                0,
                &LiveCellInfo {
                    capacity: 100_00000000,
                    lock_code_hash: hex::decode(TEST_SECP_LOCK_CODE_HASH.trim_start_matches("0x"))
                        .unwrap()
                        .try_into()
                        .unwrap(),
                    lock_hash_type: 1,
                    lock_args: vec![0x51 + i; 20],
                    type_code_hash: Some([0x61; 32]),
                    type_hash_type: Some(1),
                    type_args: Some(vec![]),
                    data_size: 32,
                    udt_amount: None,
                    data_hash: Some(if different_binary && i == 1 {
                        [0x83; 32]
                    } else {
                        version
                    }),
                },
                10,
            );
            batch.put_cell_by_type(&reference, 10, &tx, 0);
            // Both cells hold code (the code-cell index files code only, and
            // only code is a binary: lane rd/api-lock-names, the lead's
            // ruling), each under its own data hash; the different binary was
            // filed nowhere, as no code cell is.
            let binary = if different_binary && i == 1 {
                [0x83; 32]
            } else {
                version
            };
            batch.put_cell_by_data_hash(
                &binary,
                10,
                &tx,
                0,
                code_cell_place(u32::from(i), 1_700_000_000_000),
            );
            batch.put_live_code_cell(
                &reference,
                &tx,
                0,
                &code_cell_row(
                    &binary,
                    false,
                    &default_lock_code_hash(),
                    1,
                    &[0x51 + i; 20],
                ),
            );
        }
        batch.commit().unwrap();
        let app = create_router(test_config(store)).await;
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/scripts/Mixed%20Holders")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            status,
            StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&bytes)
        );
        let detail: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let custody = &detail["references"][0]["custody"];
        if different_binary {
            // The lead's ruling (lane rd/api-lock-names): the registered binary
            // and a binary outside the registry under one generic type
            // reference: it runs either, so it is no longer the family's (not
            // listed among its references, not counted in it). It was listed
            // with an "ambiguous" custody and no current binary. Its own
            // resolution still says ambiguous (below).
            let reference_hex = format!("0x{}", hex::encode(&reference));
            assert!(
                detail["references"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|listed| listed["referenceHash"] != reference_hex),
                "{detail}"
            );
            let response = app
                .oneshot(
                    Request::builder()
                        .uri(format!(
                            "/api/v1/scripts/code-cells?code_hash=0x{}&hash_type=type",
                            hex::encode(&reference)
                        ))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let code_cells: serde_json::Value =
                serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                    .unwrap();
            assert!(code_cells["resolvedVersionHash"].is_null());
            assert_eq!(
                code_cells["ambiguity"]["versionHashes"]
                    .as_array()
                    .unwrap()
                    .len(),
                2
            );
        } else {
            assert_eq!(custody["class"], "mixed");
            assert_eq!(
                detail["references"][0]["currentVersionHash"],
                format!("0x{}", hex::encode(version))
            );
            assert_eq!(custody["owners"].as_array().unwrap().len(), 2);
            assert_eq!(
                detail["versions"][0]["deployments"]
                    .as_array()
                    .unwrap()
                    .len(),
                2
            );
        }
    }
}

/// A generic type reference of the family "Custody Read" whose live set holds
/// `code` code cells (the family's binary), the non-code cells of
/// `non_code_data` (one each, under the same type script, as a token's or a
/// state cell's) and `traps` live cells whose payload is withheld (any read
/// of one fails): the read the custody route makes (resync fix round 2, D).
fn seed_custody_reference(
    store: &CkbadgerStore,
    code: u8,
    non_code_data: &[[u8; 32]],
    traps: u8,
) -> (Vec<u8>, [u8; 32]) {
    let version = [0x87; 32];
    let reference = compute_script_hash(&[0x64; 32], 1, &[]);
    seed_block_headers_at(store, &[(10, 1_700_000_000_000)]);
    set_script_fixture_block_tx_count(store, 10, 64);
    let mut batch = StoreBatch::new(store);
    batch.put_script_family(
        "custody-read",
        &ScriptFamilyInfo {
            family_id: "custody-read".to_string(),
            name: "Custody Read".to_string(),
            versions_count: 1,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("Custody Read", "custody-read");
    batch.put_script_version_by_family("custody-read", &version);
    batch.put_script_version(
        &version,
        &ScriptVersionInfo {
            version_hash: version.to_vec(),
            family_id: Some("custody-read".to_string()),
            registered_references: vec![(reference.clone(), 1)],
            type_id_deployments: Vec::new(),
            canonical_reference_hash: Some(reference.clone()),
            canonical_hash_type: Some(1),
            ..Default::default()
        },
    );
    batch.put_script_reference_info(
        1,
        &reference,
        &ScriptReferenceInfo {
            reference_hash: reference.clone(),
            hash_type: 1,
            ..Default::default()
        },
    );
    batch.put_script_reference_to_version(1, &reference, &version);
    let cell = |args: u8, data_hash: [u8; 32]| LiveCellInfo {
        capacity: 100_00000000,
        lock_code_hash: hex::decode(TEST_SECP_LOCK_CODE_HASH.trim_start_matches("0x"))
            .unwrap()
            .try_into()
            .unwrap(),
        lock_hash_type: 1,
        lock_args: vec![args; 20],
        type_code_hash: Some([0x64; 32]),
        type_hash_type: Some(1),
        type_args: Some(vec![]),
        data_size: 32,
        udt_amount: None,
        data_hash: Some(data_hash),
    };
    for i in 0..code {
        let tx = vec![0x41 + i; 32];
        put_canonical_script_tx(&mut batch, &tx, 10, i32::from(i), 1);
        batch.put_cell(&tx, 0, &cell(0x51, version), 10);
        batch.put_cell_by_type(&reference, 10, &tx, 0);
        batch.put_cell_by_data_hash(
            &version,
            10,
            &tx,
            0,
            code_cell_place(u32::from(i), 1_700_000_000_000),
        );
        batch.put_live_code_cell(
            &reference,
            &tx,
            0,
            &code_cell_row(&version, false, &default_lock_code_hash(), 1, &[0x51; 20]),
        );
    }
    for (i, data_hash) in non_code_data.iter().enumerate() {
        let tx = vec![0x61 + i as u8; 32];
        put_canonical_script_tx(&mut batch, &tx, 10, 10 + i as i32, 1);
        batch.put_cell(&tx, 0, &cell(0x52 + i as u8, *data_hash), 10);
        batch.put_cell_by_type(&reference, 10, &tx, 0);
    }
    for trap in 0..traps {
        let tx = [0xa0u8.wrapping_add(trap); 32];
        batch.put_live_cell_marker(&ckbadger_store::keys::encode_outpoint(&tx, 0), 10);
        batch.put_cell_by_type(&reference, 10, &tx, 0);
    }
    batch.commit().unwrap();
    (reference, version)
}

/// resync fix round 2, D (tests SHOULD-2): the custody route reads a generic
/// type reference's live CODE cells only (`resolve_live_type_reference`,
/// one prefix seek of `live_code_cells_by_type`), never the type's whole
/// live set: fifty live cells whose payload is withheld (any read of one
/// fails) and a token cell sit beside the one code cell. And the answer that
/// read changed: a code cell beside a token cell under one type script names
/// the code cell's owner; it was `ambiguous` (two data hashes among the live
/// cells).
#[tokio::test]
async fn custody_reads_a_generic_references_code_cells_only_and_names_their_owner() {
    let store = test_store();
    let (reference, version) = seed_custody_reference(&store, 1, &[[0x84; 32]], 50);
    let app = create_router(test_config(store)).await;
    let (status, detail) = get_json(&app, "/scripts/Custody%20Read").await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    let listed = detail["references"]
        .as_array()
        .unwrap()
        .iter()
        .find(|listed| listed["referenceHash"] == format!("0x{}", hex::encode(&reference)))
        .unwrap_or_else(|| panic!("the reference is listed: {detail}"));
    assert_eq!(
        listed["currentVersionHash"],
        format!("0x{}", hex::encode(version))
    );
    let custody = &listed["custody"];
    // the class it is, not only the one it is not (resync fix round 3, tests NOTE-6): the code
    // cell's owner holds it by one key
    assert_eq!(custody["class"], "one_key", "{custody}");
    let owners = custody["owners"].as_array().unwrap();
    assert_eq!(owners.len(), 1, "{custody}");
    assert_eq!(
        owners[0]["lockArgs"],
        format!("0x{}", hex::encode([0x51; 20])),
        "{custody}"
    );
}

/// resync fix round 2, D: the other answer the code-cells-only read changed.
/// A generic type reference with no current code (no live code cell) whose
/// live cells hold several data hashes, none of them code, is `retired`: it
/// runs nothing now. It was `ambiguous` (several data hashes among the live
/// cells).
#[tokio::test]
async fn custody_of_a_generic_reference_with_no_live_code_is_retired() {
    let store = test_store();
    let (reference, _) = seed_custody_reference(&store, 0, &[[0x84; 32], [0x85; 32]], 0);
    let app = create_router(test_config(store)).await;
    let (status, detail) = get_json(&app, "/scripts/Custody%20Read").await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    let custodies: Vec<&serde_json::Value> = detail["references"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|listed| listed["referenceHash"] == format!("0x{}", hex::encode(&reference)))
        .map(|listed| &listed["custody"])
        .chain(
            detail["versions"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|version| version["deployments"].as_array().unwrap())
                .map(|deployment| &deployment["custody"]),
        )
        .collect();
    assert!(!custodies.is_empty(), "{detail}");
    for custody in custodies {
        assert_eq!(custody["class"], "retired", "{custody}");
    }
}

#[tokio::test]
async fn d6_secp_lock_with_all_zero_args_is_unspendable_code_custody() {
    let store = test_store();
    let family_id = "class-evidence";
    let version = [0x31; 32];
    // The type reference is the derived hash of the code cell's own type script.
    let type_ref = compute_script_hash(&[0x61; 32], 1, &[]);
    let outpoint = vec![0x53; 32];
    seed_block_headers_at(
        &store,
        &[
            (9, utc_ms("2024-01-02T00:00:01Z")),
            (10, utc_ms("2024-01-01T23:59:59Z")),
        ],
    );
    set_script_fixture_block_tx_count(&store, 10, 2);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        family_id,
        &ScriptFamilyInfo {
            family_id: family_id.to_string(),
            name: "Class Evidence".to_string(),
            versions_count: 1,
            lock_cells_count: 2,
            live_cells_count: 2,
            cells_count: 2,
            owned_capacity_sum: 900,
            owned_knowledge_sum: 100,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("Class Evidence", family_id);
    batch.put_script_version_by_family(family_id, &version);
    batch.put_script_version(
        &version,
        &ScriptVersionInfo {
            version_hash: version.to_vec(),
            family_id: Some(family_id.to_string()),
            registered_references: vec![(version.to_vec(), 2), (type_ref.clone(), 1)],
            type_id_deployments: vec![(type_ref.clone(), 10)],
            canonical_reference_hash: Some(type_ref.clone()),
            canonical_hash_type: Some(1),
            lock_cells_count: 2,
            lock_live_cells_count: 2,
            lock_owned_capacity_sum: 900,
            lock_owned_knowledge_sum: 100,
            ..Default::default()
        },
    );
    batch.put_script_reference_info(
        2,
        &version,
        &ScriptReferenceInfo {
            reference_hash: version.to_vec(),
            hash_type: 2,
            lock_cells_count: 1,
            lock_live_cells_count: 1,
            lock_owned_capacity_sum: 500,
            lock_owned_knowledge_sum: 50,
            ..Default::default()
        },
    );
    batch.put_script_reference_to_version(2, &version, &version);
    batch.put_script_reference_info(
        1,
        &type_ref,
        &ScriptReferenceInfo {
            reference_hash: type_ref.clone(),
            hash_type: 1,
            lock_cells_count: 1,
            lock_live_cells_count: 1,
            lock_owned_capacity_sum: 400,
            lock_owned_knowledge_sum: 50,
            ..Default::default()
        },
    );
    batch.put_script_reference_to_version(1, &type_ref, &version);
    batch.put_cell(
        &outpoint,
        0,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: hex::decode(TEST_SECP_LOCK_CODE_HASH.trim_start_matches("0x"))
                .unwrap()
                .try_into()
                .unwrap(),
            lock_hash_type: 1,
            lock_args: vec![0x00; 20],
            type_code_hash: Some([0x61; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            data_size: 32,
            udt_amount: None,
            data_hash: Some(version),
        },
        10,
    );
    batch.put_cell_by_type(&type_ref, 10, &outpoint, 0);
    put_canonical_script_tx(&mut batch, &outpoint, 10, 1, 1);
    batch.put_cell_by_data_hash(
        &version,
        10,
        &outpoint,
        0,
        code_cell_place(1, utc_ms("2024-01-01T23:59:59Z")),
    );
    batch.put_live_code_cell(
        &type_ref,
        &outpoint,
        0,
        &code_cell_row(&version, false, &default_lock_code_hash(), 1, &[0x00; 20]),
    );
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let list = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/scripts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list.status(), StatusCode::OK);
    let list: serde_json::Value =
        serde_json::from_slice(&list.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(
        list["data"][0]["codeClasses"],
        serde_json::json!([
            {"class":"fixed","lockCellsCount":1,"lockOwnedCapacitySum":"500","referenceCount":1},
            {"class":"unspendable","lockCellsCount":1,"lockOwnedCapacitySum":"400","referenceCount":1}
        ])
    );

    let (status, detail) = get_json(&app, "/scripts/Class%20Evidence").await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    let custody = &detail["versions"][0]["deployments"][0]["custody"];
    // D6 / SC-L9: secp256k1 with no known key (20 zero bytes, the multisig v2
    // Type ID code cell's lock) can never sign, so the code is effectively immutable.
    assert_eq!(custody["class"], "unspendable", "{custody}");
    assert_eq!(custody["witnessState"], "not_applicable", "{custody}");
}

#[tokio::test]
async fn script_list_rows_carry_first_deployment_family_counts_and_code_hash_search() {
    let store = test_store();
    let family_id = "class-evidence";
    let version = [0x31; 32];
    // The type reference is the derived hash of the code cell's own type script.
    let type_ref = compute_script_hash(&[0x61; 32], 1, &[]);
    let outpoint = vec![0x53; 32];
    seed_block_headers_at(
        &store,
        &[
            (9, utc_ms("2024-01-02T00:00:01Z")),
            (10, utc_ms("2024-01-01T23:59:59Z")),
        ],
    );
    set_script_fixture_block_tx_count(&store, 10, 2);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        family_id,
        &ScriptFamilyInfo {
            family_id: family_id.to_string(),
            name: "Class Evidence".to_string(),
            versions_count: 1,
            lock_cells_count: 2,
            live_cells_count: 2,
            cells_count: 2,
            owned_capacity_sum: 900,
            owned_knowledge_sum: 100,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("Class Evidence", family_id);
    batch.put_script_version_by_family(family_id, &version);
    batch.put_script_version(
        &version,
        &ScriptVersionInfo {
            version_hash: version.to_vec(),
            family_id: Some(family_id.to_string()),
            registered_references: vec![(version.to_vec(), 2), (type_ref.clone(), 1)],
            type_id_deployments: vec![(type_ref.clone(), 10)],
            canonical_reference_hash: Some(type_ref.clone()),
            canonical_hash_type: Some(1),
            lock_cells_count: 2,
            lock_live_cells_count: 2,
            lock_owned_capacity_sum: 900,
            lock_owned_knowledge_sum: 100,
            ..Default::default()
        },
    );
    batch.put_script_reference_info(
        2,
        &version,
        &ScriptReferenceInfo {
            reference_hash: version.to_vec(),
            hash_type: 2,
            lock_cells_count: 1,
            lock_live_cells_count: 1,
            lock_owned_capacity_sum: 500,
            lock_owned_knowledge_sum: 50,
            ..Default::default()
        },
    );
    batch.put_script_reference_to_version(2, &version, &version);
    batch.put_script_reference_info(
        1,
        &type_ref,
        &ScriptReferenceInfo {
            reference_hash: type_ref.clone(),
            hash_type: 1,
            lock_cells_count: 1,
            lock_live_cells_count: 1,
            lock_owned_capacity_sum: 400,
            lock_owned_knowledge_sum: 50,
            ..Default::default()
        },
    );
    batch.put_script_reference_to_version(1, &type_ref, &version);
    batch.put_cell(
        &outpoint,
        0,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: hex::decode(TEST_SECP_LOCK_CODE_HASH.trim_start_matches("0x"))
                .unwrap()
                .try_into()
                .unwrap(),
            lock_hash_type: 1,
            lock_args: vec![0x81; 20],
            type_code_hash: Some([0x61; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            data_size: 32,
            udt_amount: None,
            data_hash: Some(version),
        },
        10,
    );
    batch.put_cell_by_type(&type_ref, 10, &outpoint, 0);
    put_canonical_script_tx(&mut batch, &outpoint, 10, 1, 1);
    batch.put_cell_by_data_hash(
        &version,
        10,
        &outpoint,
        0,
        code_cell_place(1, utc_ms("2024-01-01T23:59:59Z")),
    );
    batch.put_live_code_cell(
        &type_ref,
        &outpoint,
        0,
        &code_cell_row(&version, false, &default_lock_code_hash(), 1, &[0x81; 20]),
    );
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let (status, list) = get_json(&app, "/scripts").await;
    assert_eq!(status, StatusCode::OK, "{list}");
    // SC-L4: the family's first code cell, on the list row.
    assert_eq!(
        list["data"][0]["firstDeployedAt"],
        serde_json::json!({ "blockNumber": 10, "timestampMs": utc_ms("2024-01-01T23:59:59Z"),
            "versionHash": format!("0x{}", hex::encode(version)) }),
        "{list}"
    );
    // SC-L3: each class says how many families it covers.
    assert_eq!(
        list["classSummary"],
        serde_json::json!([
            {"class":"fixed","lockCellsCount":1,"lockOwnedCapacitySum":"500","referenceCount":1,"familyCount":1},
            {"class":"one_key","lockCellsCount":1,"lockOwnedCapacitySum":"400","referenceCount":1,"familyCount":1}
        ])
    );
    // SC-L5: a code hash (version data hash or registered reference) finds its family.
    for (query, total) in [
        ("0x3131", 1),
        (&*format!("0x{}", hex::encode(&type_ref)), 1),
        // A prefix of the registered reference.
        (&*format!("0x{}", hex::encode(&type_ref[..2])), 1),
        ("0xdead", 0),
        ("class", 1),
    ] {
        let (status, found) = get_json(&app, &format!("/scripts?search={query}")).await;
        assert_eq!(status, StatusCode::OK, "{query}: {found}");
        assert_eq!(found["total"], total, "{query}: {found}");
    }
}

#[tokio::test]
async fn test_script_family_exposes_exact_reference_classes_and_chain_history() {
    let store = test_store();
    let family_id = "class-evidence";
    let version = [0x31; 32];
    // The type reference is the derived hash of the code cell's type script.
    let type_ref = compute_script_hash(&[0x61; 32], 1, &[]);
    let outpoint = vec![0x53; 32];
    seed_block_headers_at(
        &store,
        &[
            (9, utc_ms("2024-01-02T00:00:01Z")),
            (10, utc_ms("2024-01-01T23:59:59Z")),
        ],
    );
    set_script_fixture_block_tx_count(&store, 10, 2);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        family_id,
        &ScriptFamilyInfo {
            family_id: family_id.to_string(),
            name: "Class Evidence".to_string(),
            versions_count: 1,
            lock_cells_count: 2,
            live_cells_count: 2,
            cells_count: 2,
            owned_capacity_sum: 900,
            owned_knowledge_sum: 100,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("Class Evidence", family_id);
    batch.put_script_version_by_family(family_id, &version);
    batch.put_script_version(
        &version,
        &ScriptVersionInfo {
            version_hash: version.to_vec(),
            family_id: Some(family_id.to_string()),
            registered_references: vec![(version.to_vec(), 2), (type_ref.clone(), 1)],
            type_id_deployments: vec![(type_ref.clone(), 10)],
            canonical_reference_hash: Some(type_ref.clone()),
            canonical_hash_type: Some(1),
            lock_cells_count: 2,
            lock_live_cells_count: 2,
            lock_owned_capacity_sum: 900,
            lock_owned_knowledge_sum: 100,
            ..Default::default()
        },
    );
    batch.put_script_reference_info(
        2,
        &version,
        &ScriptReferenceInfo {
            reference_hash: version.to_vec(),
            hash_type: 2,
            lock_cells_count: 1,
            lock_live_cells_count: 1,
            lock_owned_capacity_sum: 500,
            lock_owned_knowledge_sum: 50,
            ..Default::default()
        },
    );
    batch.put_script_reference_to_version(2, &version, &version);
    batch.put_script_reference_info(
        1,
        &type_ref,
        &ScriptReferenceInfo {
            reference_hash: type_ref.clone(),
            hash_type: 1,
            lock_cells_count: 1,
            lock_live_cells_count: 1,
            lock_owned_capacity_sum: 400,
            lock_owned_knowledge_sum: 50,
            ..Default::default()
        },
    );
    batch.put_script_reference_to_version(1, &type_ref, &version);
    batch.put_cell(
        &outpoint,
        0,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: hex::decode(TEST_SECP_LOCK_CODE_HASH.trim_start_matches("0x"))
                .unwrap()
                .try_into()
                .unwrap(),
            lock_hash_type: 1,
            lock_args: vec![0x81; 20],
            type_code_hash: Some([0x61; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            data_size: 32,
            udt_amount: None,
            data_hash: Some(version),
        },
        10,
    );
    batch.put_cell_by_type(&type_ref, 10, &outpoint, 0);
    put_canonical_script_tx(&mut batch, &outpoint, 10, 1, 1);
    batch.put_cell_by_data_hash(
        &version,
        10,
        &outpoint,
        0,
        code_cell_place(1, utc_ms("2024-01-01T23:59:59Z")),
    );
    batch.put_live_code_cell(&type_ref, &outpoint, 0, &generic_code_cell_row(&version));
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let list = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/scripts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list.status(), StatusCode::OK);
    let list: serde_json::Value =
        serde_json::from_slice(&list.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(
        list["data"][0]["codeClasses"],
        serde_json::json!([
            {"class":"fixed","lockCellsCount":1,"lockOwnedCapacitySum":"500","referenceCount":1},
            {"class":"one_key","lockCellsCount":1,"lockOwnedCapacitySum":"400","referenceCount":1}
        ])
    );

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/scripts/Class%20Evidence")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let detail: serde_json::Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(detail["references"].as_array().unwrap().len(), 2);
    assert_eq!(
        detail["versions"][0]["deployments"][0]["custody"]["class"],
        "one_key"
    );
    assert_eq!(detail["versions"][0]["deployments"][0]["hashType"], "type");
    assert_eq!(detail["history"].as_array().unwrap().len(), 2);
    assert_eq!(detail["history"][0]["blockNumber"], 10);
    assert_eq!(
        detail["history"][0]["timestamp"],
        utc_ms("2024-01-01T23:59:59Z")
    );
    assert_eq!(detail["history"][0]["indexedDay"], "2024-01-02");
    assert_eq!(
        detail["history"][0]["chainTimeMs"],
        utc_ms("2024-01-02T00:00:01Z")
    );
    if let Ok(dir) = std::env::var("CKBADGER_SCRIPT_FIXTURE_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            format!("{dir}/class-evidence-list.json"),
            serde_json::to_vec_pretty(&list).unwrap(),
        )
        .unwrap();
        std::fs::write(
            format!("{dir}/class-evidence-detail.json"),
            serde_json::to_vec_pretty(&detail).unwrap(),
        )
        .unwrap();
    }
}

#[tokio::test]
async fn test_scripts_list_empty_db() {
    let store = test_store();
    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/scripts")
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_scripts_list_returns_warmup_pending_when_script_cache_missing() {
    let store = test_store();
    let config = test_config(store);
    let app = create_router_without_warmup(config);

    let request = Request::builder()
        .uri("/api/v1/scripts")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["error"], "warmup_pending");
    assert_eq!(
        json["message"],
        "script cache unavailable; warmup in progress"
    );
}

#[tokio::test]
async fn test_scripts_list_returns_default_lock_family_for_data1_reference() {
    let store = test_store();

    let family_id = "default-lock";
    let version_hash =
        hex::decode("709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649").unwrap();
    let canonical_type_reference =
        hex::decode("9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8").unwrap();
    let observed_data1_reference = version_hash.clone();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        family_id,
        &ScriptFamilyInfo {
            family_id: family_id.to_string(),
            name: "Default Lock".to_string(),
            description: Some("Default lock family".to_string()),
            versions_count: 1,
            live_cells_count: 10,
            cells_count: 14,
            owned_capacity_sum: 1_500,
            owned_knowledge_sum: 900,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("Default Lock", family_id);
    batch.put_script_version_by_family(family_id, &version_hash);
    batch.put_script_version(
        &version_hash,
        &ScriptVersionInfo {
            version_hash: version_hash.clone(),
            family_id: Some(family_id.to_string()),
            name: Some("Default Lock".to_string()),
            description: Some("Default lock family".to_string()),
            canonical_reference_hash: Some(canonical_type_reference.clone()),
            canonical_hash_type: Some(1),
            lock_live_cells_count: 10,
            lock_cells_count: 14,
            lock_owned_capacity_sum: 1_500,
            lock_owned_knowledge_sum: 900,
            ..Default::default()
        },
    );
    batch.put_script_reference_info(
        1,
        &canonical_type_reference,
        &ScriptReferenceInfo {
            reference_hash: canonical_type_reference.clone(),
            hash_type: 1,
            lock_live_cells_count: 4,
            lock_cells_count: 6,
            lock_owned_capacity_sum: 700,
            lock_owned_knowledge_sum: 400,
            ..Default::default()
        },
    );
    batch.put_script_reference_to_version(1, &canonical_type_reference, &version_hash);
    batch.put_script_reference_info(
        2,
        &observed_data1_reference,
        &ScriptReferenceInfo {
            reference_hash: observed_data1_reference.clone(),
            hash_type: 2,
            lock_live_cells_count: 6,
            lock_cells_count: 8,
            lock_owned_capacity_sum: 800,
            lock_owned_knowledge_sum: 500,
            ..Default::default()
        },
    );
    batch.put_script_reference_to_version(2, &observed_data1_reference, &version_hash);
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;

    let request = Request::builder()
        .uri("/api/v1/scripts?limit=20")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();

    assert_eq!(json["total"], 1);
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["familyId"], "default-lock");
    assert_eq!(data[0]["name"], "Default Lock");
    assert_eq!(data[0]["liveCellsCount"], 10);
    assert_eq!(data[0]["cellsCount"], 14);
    assert_eq!(data[0]["ownedCapacitySum"], "1500");
    assert_eq!(data[0]["ownedKnowledgeSum"], "900");
    assert_eq!(data[0]["versionsCount"], 1);
}

#[tokio::test]
async fn test_scripts_list_supports_cursor_pagination() {
    let store = test_store();

    let mut batch = StoreBatch::new(store.as_ref());
    for (i, (family_id, name)) in [
        ("a-script", "A_SCRIPT"),
        ("b-script", "B_SCRIPT"),
        ("c-script", "C_SCRIPT"),
    ]
    .into_iter()
    .enumerate()
    {
        let version = vec![i as u8 + 1; 32];
        batch.put_script_family(
            family_id,
            &ScriptFamilyInfo {
                family_id: family_id.to_string(),
                name: name.to_string(),
                versions_count: 1,
                lock_cells_count: if i < 2 { 1 } else { 0 },
                type_cells_count: if i == 2 { 1 } else { 0 },
                ..Default::default()
            },
        );
        batch.put_script_family_by_name(name, family_id);
        batch.put_script_version_by_family(family_id, &version);
        batch.put_script_version(
            &version,
            &ScriptVersionInfo {
                version_hash: version.clone(),
                family_id: Some(family_id.to_string()),
                registered_references: vec![(version.clone(), 2)],
                canonical_reference_hash: Some(version.clone()),
                canonical_hash_type: Some(2),
                ..Default::default()
            },
        );
        batch.put_script_reference_info(
            2,
            &version,
            &ScriptReferenceInfo {
                reference_hash: version.clone(),
                hash_type: 2,
                lock_cells_count: 1,
                lock_live_cells_count: 1,
                lock_owned_capacity_sum: 100,
                ..Default::default()
            },
        );
        batch.put_script_reference_to_version(2, &version, &version);
    }
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/scripts?limit=2")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let page1 = json["data"].as_array().unwrap();
    assert_eq!(page1.len(), 2);
    assert_eq!(page1[0]["name"], "A_SCRIPT");
    assert_eq!(page1[1]["name"], "B_SCRIPT");
    assert_eq!(page1[0]["ownedCapacitySum"], "0");
    assert_eq!(page1[0]["ownedKnowledgeSum"], "0");
    assert_eq!(json["total"], 3);
    assert_eq!(json["limit"], 2);
    assert_eq!(json["hasMore"], true);
    assert_eq!(json["nextCursor"], "2");
    assert_eq!(
        json["classSummary"],
        serde_json::json!([{
            "class":"fixed", "lockCellsCount":3, "lockOwnedCapacitySum":"300", "referenceCount":3,
            "familyCount":3
        }])
    );
    let page_one_summary = json["classSummary"].clone();
    // re-pinned on purpose (the page-phase review's SHOULD 3): the role counts say how locks and
    // types overlap (`both`) and what has neither role, so the parts make the whole
    assert_eq!(
        json["roleCounts"],
        serde_json::json!({"all":3,"locks":2,"types":1,"both":0,"neither":0})
    );

    let request = Request::builder()
        .uri("/api/v1/scripts?limit=2&cursor=2")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let page2 = json["data"].as_array().unwrap();
    assert_eq!(page2.len(), 1);
    assert_eq!(page2[0]["name"], "C_SCRIPT");
    assert_eq!(json["total"], 3);
    assert_eq!(json["limit"], 2);
    assert_eq!(json["hasMore"], false);
    assert!(json["nextCursor"].is_null());
    assert_eq!(json["classSummary"], page_one_summary);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/scripts?role=type&limit=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let filtered: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(filtered["total"], 1);
    assert_eq!(filtered["data"][0]["name"], "C_SCRIPT");
    assert_eq!(filtered["classSummary"][0]["referenceCount"], 1);
    assert_eq!(
        filtered["roleCounts"],
        serde_json::json!({"all":3,"locks":2,"types":1,"both":0,"neither":0})
    );
}

/// The page-phase review's SHOULD 3 (the P3 follow-up): the scripts list wrote "70 scripts: 41 locks
/// and 34 types", a breakdown whose parts (75) do not make its whole, as a family used as both a
/// lock and a type counts in both and one with no role in neither. The route states those two, so
/// the sentence says what is counted and does no arithmetic.
#[tokio::test]
async fn test_scripts_role_counts_state_the_overlap_and_the_rest() {
    let store = test_store();
    let mut batch = StoreBatch::new(store.as_ref());
    // (family, lock cells, type cells): two locks, a type, one used as both, two with no role, so
    // no two of the four counts are equal (the third read's T NOTE-2: with one of each, swapping
    // `both` and `neither`, or `locks` and `types`, passed)
    for (i, (family_id, lock_cells, type_cells)) in [
        ("only-lock", 2, 0),
        ("only-lock-too", 5, 0),
        ("only-type", 0, 3),
        ("lock-and-type", 1, 1),
        ("no-role", 0, 0),
        ("no-role-too", 0, 0),
    ]
    .into_iter()
    .enumerate()
    {
        let version = vec![i as u8 + 0x31; 32];
        let name = family_id.to_uppercase();
        batch.put_script_family(
            family_id,
            &ScriptFamilyInfo {
                family_id: family_id.to_string(),
                name: name.clone(),
                versions_count: 1,
                lock_cells_count: lock_cells,
                type_cells_count: type_cells,
                ..Default::default()
            },
        );
        batch.put_script_family_by_name(&name, family_id);
        batch.put_script_version_by_family(family_id, &version);
        batch.put_script_version(
            &version,
            &ScriptVersionInfo {
                version_hash: version.clone(),
                family_id: Some(family_id.to_string()),
                registered_references: vec![(version.clone(), 2)],
                canonical_reference_hash: Some(version.clone()),
                canonical_hash_type: Some(2),
                ..Default::default()
            },
        );
        batch.put_script_reference_info(
            2,
            &version,
            &ScriptReferenceInfo {
                reference_hash: version.clone(),
                hash_type: 2,
                lock_cells_count: lock_cells,
                type_cells_count: type_cells,
                ..Default::default()
            },
        );
        batch.put_script_reference_to_version(2, &version, &version);
    }
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(&app, "/scripts?limit=10").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["roleCounts"],
        serde_json::json!({"all":6,"locks":3,"types":2,"both":1,"neither":2}),
        "{json}"
    );
}

#[tokio::test]
async fn test_scripts_list_sorts_before_cursor_pagination() {
    let store = test_store();

    let mut batch = StoreBatch::new(store.as_ref());
    for (family_id, name, owned_capacity_sum) in [
        ("a-script", "A_SCRIPT", 10i128),
        ("b-script", "B_SCRIPT", 30i128),
        ("c-script", "C_SCRIPT", 20i128),
    ] {
        batch.put_script_family(
            family_id,
            &ScriptFamilyInfo {
                family_id: family_id.to_string(),
                name: name.to_string(),
                owned_capacity_sum,
                versions_count: 1,
                ..Default::default()
            },
        );
        batch.put_script_family_by_name(name, family_id);
    }
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/scripts?limit=2&sort_key=capacity&sort_direction=desc")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let page1 = json["data"].as_array().unwrap();
    assert_eq!(page1.len(), 2);
    assert_eq!(page1[0]["name"], "B_SCRIPT");
    assert_eq!(page1[1]["name"], "C_SCRIPT");
    assert_eq!(page1[0]["ownedCapacitySum"], "30");
    assert_eq!(page1[1]["ownedCapacitySum"], "20");
    assert_eq!(json["nextCursor"], "2");
    assert_eq!(json["hasMore"], true);

    let request = Request::builder()
        .uri("/api/v1/scripts?limit=2&cursor=2&sort_key=capacity&sort_direction=desc")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let page2 = json["data"].as_array().unwrap();
    assert_eq!(page2.len(), 1);
    assert_eq!(page2[0]["name"], "A_SCRIPT");
    assert_eq!(page2[0]["ownedCapacitySum"], "10");
    assert_eq!(json["hasMore"], false);
    assert!(json["nextCursor"].is_null());
}

#[tokio::test]
async fn test_scripts_list_ignores_unlabeled_references_without_family_metadata() {
    let store = test_store();

    // Two references the chain has used (their pairs' usage rows), which the
    // registry does not label and no family claims.
    for code_byte in [0x11u8, 0x22u8] {
        let code_hash = vec![code_byte; 32];
        store
            .put_script_reference_info_direct(
                1,
                &code_hash,
                &ckbadger_store::ScriptReferenceInfo {
                    reference_hash: code_hash.clone(),
                    hash_type: 1,
                    lock_cells_count: 1,
                    lock_live_cells_count: 1,
                    ..Default::default()
                },
            )
            .unwrap();
    }

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/scripts?limit=20")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();
    assert_eq!(json["total"], 0);
    assert_eq!(data.len(), 0);
}

#[tokio::test]
async fn test_script_lookup_and_code_cell_resolve_data_reference() {
    let store = test_store();

    let version_hash = [0x70; 32];
    let code_cell_tx_hash = vec![0xe2; 32];
    let code_cell_output_index = 1i16;

    store
        .put_script_info_direct(
            &version_hash,
            0,
            &ckbadger_store::ScriptInfo {
                name: "Default Lock".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_reference_info_direct(
            0,
            &version_hash,
            &ckbadger_store::ScriptReferenceInfo {
                reference_hash: version_hash.to_vec(),
                hash_type: 0,
                lock_cells_count: 10,
                lock_live_cells_count: 10,
                lock_capacity_sum: 1_000_000_000,
                lock_owned_capacity_sum: 1_000_000_000,
                lock_used_capacity_sum: 600_000_000,
                lock_owned_knowledge_sum: 600_000_000,
                ..Default::default()
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_version(
        &version_hash,
        // Re-pinned (lane I6B): the row held a name and category with no
        // family, a state no writer makes (a version's words are its family's,
        // `utils::version_words`, which refuses it); the name asserted below is
        // the pair's label row's.
        &ScriptVersionInfo {
            version_hash: version_hash.to_vec(),
            lock_cells_count: 10,
            lock_live_cells_count: 10,
            lock_capacity_sum: 1_000_000_000,
            lock_owned_capacity_sum: 1_000_000_000,
            lock_used_capacity_sum: 600_000_000,
            lock_owned_knowledge_sum: 600_000_000,
            ..Default::default()
        },
    );
    batch.put_cell(
        &code_cell_tx_hash,
        code_cell_output_index,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 32,
            udt_amount: None,
            data_hash: Some(version_hash),
        },
        123,
    );
    batch.put_cell_by_data_hash(
        &version_hash,
        123,
        &code_cell_tx_hash,
        code_cell_output_index,
        ckbadger_store::CodeCellPlace {
            tx_index: 0,
            timestamp_ms: 0,
        },
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let version_hash_hex = format!("0x{}", hex::encode(version_hash));
    let code_cell_tx_hash_hex = format!("0x{}", hex::encode(&code_cell_tx_hash));

    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(format!(
            r#"{{"scripts":[{{"codeHash":"{}","hashType":"data"}}]}}"#,
            version_hash_hex
        )))
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(
        json[&format!("{version_hash_hex}:data")]["name"],
        "Default Lock"
    );
    assert_eq!(
        json[&format!("{version_hash_hex}:data")]["codeHash"],
        version_hash_hex
    );
    assert_eq!(
        json[&format!("{version_hash_hex}:data")]["hashType"],
        "data"
    );
    assert_eq!(
        json[&format!("{version_hash_hex}:data")]["codeCellTxHash"],
        code_cell_tx_hash_hex
    );
    assert_eq!(
        json[&format!("{version_hash_hex}:data")]["codeCellOutputIndex"],
        1
    );

    let request = Request::builder()
        .uri(format!(
            "/api/v1/scripts/code-cell?code_hash={}&hash_type=data",
            version_hash_hex
        ))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["txHash"], code_cell_tx_hash_hex);
    assert_eq!(json["outputIndex"], 1);
}

#[tokio::test]
async fn test_script_code_cells_resolve_unique_type_reference() {
    let store = test_store();

    let version_hash = [0x70; 32];
    // The type reference is the derived hash of the code cell's own type script.
    let type_hash = compute_script_hash(&[0x33; 32], 1, &[]);
    let code_cell_tx_hash = vec![0xe2; 32];
    let code_cell_output_index = 1i16;

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_version(
        &version_hash,
        &ScriptVersionInfo {
            version_hash: version_hash.to_vec(),
            name: Some("Default Lock".to_string()),
            ..Default::default()
        },
    );
    batch.put_cell(
        &code_cell_tx_hash,
        code_cell_output_index,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some([0x33; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            data_size: 32,
            udt_amount: None,
            data_hash: Some(version_hash),
        },
        123,
    );
    batch.put_cell_by_type(&type_hash, 123, &code_cell_tx_hash, code_cell_output_index);
    batch.put_cell_by_data_hash(
        &version_hash,
        123,
        &code_cell_tx_hash,
        code_cell_output_index,
        ckbadger_store::CodeCellPlace {
            tx_index: 0,
            timestamp_ms: 0,
        },
    );
    batch.put_live_code_cell(
        &type_hash,
        &code_cell_tx_hash,
        code_cell_output_index,
        &generic_code_cell_row(&version_hash),
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let version_hash_hex = format!("0x{}", hex::encode(version_hash));
    let type_hash_hex = format!("0x{}", hex::encode(&type_hash));
    let code_cell_tx_hash_hex = format!("0x{}", hex::encode(&code_cell_tx_hash));

    let request = Request::builder()
        .uri(format!(
            "/api/v1/scripts/code-cells?code_hash={}&hash_type=type",
            type_hash_hex
        ))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(json["resolvedVersionHash"], version_hash_hex);
    assert_eq!(json["liveCount"], 1);
    assert_eq!(json["totalCount"], 1);
    assert_eq!(json["codeCells"][0]["txHash"], code_cell_tx_hash_hex);
    assert_eq!(json["codeCells"][0]["outputIndex"], 1);
    assert_eq!(json["codeCells"][0]["status"], "live");
    assert_eq!(json["codeCells"][0]["createdAtBlock"], 123);
}

#[tokio::test]
async fn test_script_lookup_and_code_cells_allow_unlabeled_resolved_type_reference() {
    let store = test_store();

    let version_hash = [0x51; 32];
    // The type reference is the derived hash of the code cell's type script.
    let type_hash = compute_script_hash(&[0x33; 32], 1, &[]);
    let code_cell_tx_hash = vec![0x71; 32];
    let code_cell_output_index = 2i16;

    store
        .put_script_reference_info_direct(
            1,
            &type_hash,
            &ckbadger_store::ScriptReferenceInfo {
                reference_hash: type_hash.to_vec(),
                hash_type: 1,
                lock_cells_count: 4,
                lock_live_cells_count: 2,
                lock_capacity_sum: 900,
                lock_owned_capacity_sum: 500,
                lock_used_capacity_sum: 700,
                lock_owned_knowledge_sum: 350,
                ..Default::default()
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(
        &code_cell_tx_hash,
        code_cell_output_index,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some([0x33; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            data_size: 32,
            udt_amount: None,
            data_hash: Some(version_hash),
        },
        234,
    );
    batch.put_cell_by_type(&type_hash, 234, &code_cell_tx_hash, code_cell_output_index);
    batch.put_cell_by_data_hash(
        &version_hash,
        234,
        &code_cell_tx_hash,
        code_cell_output_index,
        ckbadger_store::CodeCellPlace {
            tx_index: 0,
            timestamp_ms: 0,
        },
    );
    batch.put_live_code_cell(
        &type_hash,
        &code_cell_tx_hash,
        code_cell_output_index,
        &generic_code_cell_row(&version_hash),
    );
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let type_hash_hex = format!("0x{}", hex::encode(&type_hash));
    let version_hash_hex = format!("0x{}", hex::encode(version_hash));
    let code_cell_tx_hash_hex = format!("0x{}", hex::encode(&code_cell_tx_hash));

    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(format!(
            r#"{{"scripts":[{{"codeHash":"{}","hashType":"type"}}]}}"#,
            type_hash_hex
        )))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(
        json[&format!("{type_hash_hex}:type")]["resolutionState"],
        "resolved"
    );
    assert_eq!(json[&format!("{type_hash_hex}:type")]["name"], "Unknown");
    assert_eq!(
        json[&format!("{type_hash_hex}:type")]["codeHash"],
        version_hash_hex
    );
    assert_eq!(json[&format!("{type_hash_hex}:type")]["hashType"], "type");
    assert_eq!(
        json[&format!("{type_hash_hex}:type")]["deploymentTypeHash"],
        type_hash_hex
    );
    assert_eq!(
        json[&format!("{type_hash_hex}:type")]["deploymentDataHash"],
        version_hash_hex
    );
    assert_eq!(json[&format!("{type_hash_hex}:type")]["scriptKind"], "lock");
    assert_eq!(json[&format!("{type_hash_hex}:type")]["liveCellsCount"], 2);
    assert_eq!(
        json[&format!("{type_hash_hex}:type")]["ownedCapacitySum"],
        "500"
    );
    assert_eq!(
        json[&format!("{type_hash_hex}:type")]["ownedKnowledgeSum"],
        "350"
    );
    assert_eq!(
        json[&format!("{type_hash_hex}:type")]["codeCellTxHash"],
        code_cell_tx_hash_hex
    );
    assert_eq!(
        json[&format!("{type_hash_hex}:type")]["codeCellOutputIndex"],
        2
    );

    let request = Request::builder()
        .uri(format!(
            "/api/v1/scripts/code-cells?code_hash={}&hash_type=type",
            type_hash_hex
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(json["resolvedVersionHash"], version_hash_hex);
    assert_eq!(json["liveCount"], 1);
    assert_eq!(json["totalCount"], 1);
    assert_eq!(json["codeCells"][0]["txHash"], code_cell_tx_hash_hex);
    assert_eq!(json["codeCells"][0]["outputIndex"], 2);
    assert_eq!(json["codeCells"][0]["status"], "live");
}

#[tokio::test]
async fn test_code_cell_endpoints_resolve_exact_form_when_hash_type_given() {
    // Mainnet secp scenario: the type form (0x9b..) maps to the real bytecode
    // version (0x70..) whose code cell exists, while a junk data-form
    // self-mapping exists for the same reference bytes with no code cell
    // carrying that data hash. With an explicit hash_type the endpoints must
    // resolve exactly that one form instead of the whole family.
    let store = test_store();

    let version_hash = [0x70; 32];
    // The type reference is the derived hash of the code cell's own type script.
    let type_hash = compute_script_hash(&[0x33; 32], 1, &[]);
    let code_cell_tx_hash = vec![0xe2; 32];
    let code_cell_output_index = 1i16;

    store
        .put_script_reference_to_version_direct(1, &type_hash, &version_hash)
        .unwrap();
    // Garbage data-form self-mapping written from junk usage of the same bytes.
    store
        .put_script_reference_to_version_direct(0, &type_hash, &type_hash)
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_version(
        &version_hash,
        &ScriptVersionInfo {
            version_hash: version_hash.to_vec(),
            name: Some("SECP256K1_BLAKE160".to_string()),
            ..Default::default()
        },
    );
    batch.put_cell(
        &code_cell_tx_hash,
        code_cell_output_index,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some([0x33; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            data_size: 32,
            udt_amount: None,
            data_hash: Some(version_hash),
        },
        123,
    );
    batch.put_cell_by_type(&type_hash, 123, &code_cell_tx_hash, code_cell_output_index);
    batch.put_cell_by_data_hash(
        &version_hash,
        123,
        &code_cell_tx_hash,
        code_cell_output_index,
        ckbadger_store::CodeCellPlace {
            tx_index: 0,
            timestamp_ms: 0,
        },
    );
    batch.put_live_code_cell(
        &type_hash,
        &code_cell_tx_hash,
        code_cell_output_index,
        &generic_code_cell_row(&version_hash),
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let type_hash_hex = format!("0x{}", hex::encode(&type_hash));
    let version_hash_hex = format!("0x{}", hex::encode(version_hash));
    let code_cell_tx_hash_hex = format!("0x{}", hex::encode(&code_cell_tx_hash));

    // hash_type=type resolves through the persisted type mapping to the real
    // code cell.
    let request = Request::builder()
        .uri(format!(
            "/api/v1/scripts/code-cell?code_hash={}&hash_type=type",
            type_hash_hex
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["txHash"], code_cell_tx_hash_hex);
    assert_eq!(json["outputIndex"], 1);

    // hash_type=data asks for the binary whose data hash IS 0x9b.. -- no such
    // code cell exists, so the exact form must NOT fall back to the family.
    let request = Request::builder()
        .uri(format!(
            "/api/v1/scripts/code-cell?code_hash={}&hash_type=data",
            type_hash_hex
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["txHash"], serde_json::Value::Null);
    assert_eq!(json["outputIndex"], serde_json::Value::Null);

    let request = Request::builder()
        .uri(format!(
            "/api/v1/scripts/code-cells?code_hash={}&hash_type=data",
            type_hash_hex
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["codeCells"], serde_json::json!([]));
    assert_eq!(json["totalCount"], 0);
    assert_eq!(json["resolvedVersionHash"], serde_json::Value::Null);

    // The bytecode hash queried as its own data form still resolves.
    let request = Request::builder()
        .uri(format!(
            "/api/v1/scripts/code-cells?code_hash={}&hash_type=data",
            version_hash_hex
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["resolvedVersionHash"], version_hash_hex);
    assert_eq!(json["codeCells"][0]["txHash"], code_cell_tx_hash_hex);

    // Without hash_type the whole-reference family resolution is unchanged.
    let request = Request::builder()
        .uri(format!(
            "/api/v1/scripts/code-cell?code_hash={}",
            type_hash_hex
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["txHash"], code_cell_tx_hash_hex);

    // Invalid hash_type values are a bad request on both endpoints.
    for uri in [
        format!(
            "/api/v1/scripts/code-cell?code_hash={}&hash_type=bogus",
            type_hash_hex
        ),
        format!(
            "/api/v1/scripts/code-cells?code_hash={}&hash_type=bogus",
            type_hash_hex
        ),
    ] {
        let request = Request::builder().uri(&uri).body(Body::empty()).unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "uri={uri} must reject invalid hash_type"
        );
    }
}

#[tokio::test]
async fn test_scripts_list_merges_unknown_reference_into_known_deployment() {
    let store = test_store();

    let data_hash = [0x70; 32];
    let type_hash = vec![0x9b; 32];
    let family_id = "default-lock";

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        family_id,
        &ScriptFamilyInfo {
            family_id: family_id.to_string(),
            name: "Default Lock".to_string(),
            versions_count: 1,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("Default Lock", family_id);
    batch.commit().unwrap();

    // An unknown reference the chain has used (its pair's usage row, no
    // registry label).
    store
        .put_script_reference_info_direct(
            0,
            &data_hash,
            &ckbadger_store::ScriptReferenceInfo {
                reference_hash: data_hash.to_vec(),
                hash_type: 0,
                lock_cells_count: 1,
                lock_live_cells_count: 1,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_info_direct(
            &type_hash,
            1,
            &ckbadger_store::ScriptInfo {
                name: "Default Lock".to_string(),
                ..Default::default()
            },
        )
        .unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/scripts?limit=20")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();

    assert_eq!(json["total"], 1);
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["familyId"], family_id);
    assert_eq!(data[0]["name"], "Default Lock");
}

#[tokio::test]
async fn test_unknown_data_hash_script_resolves_code_cell_via_data_hash_index() {
    let store = test_store();

    let code_bytes = b"unknown-script-code-cell";
    let data_hash = compute_blake2b_data_hash(code_bytes);
    let code_cell_tx_hash = vec![0xcd; 32];
    let code_cell_output_index = 2i16;

    store
        .put_script_reference_info_direct(
            0,
            &data_hash,
            &ckbadger_store::ScriptReferenceInfo {
                reference_hash: data_hash.to_vec(),
                hash_type: 0,
                lock_live_cells_count: 3,
                ..Default::default()
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_version(
        &data_hash,
        &ScriptVersionInfo {
            version_hash: data_hash.clone(),
            lock_live_cells_count: 3,
            ..Default::default()
        },
    );
    batch.put_cell(
        &code_cell_tx_hash,
        code_cell_output_index,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: code_bytes.len() as i32,
            udt_amount: None,
            data_hash: Some(data_hash.clone().try_into().unwrap()),
        },
        123,
    );
    batch.put_cell_by_data_hash(
        &data_hash,
        123,
        &code_cell_tx_hash,
        code_cell_output_index,
        ckbadger_store::CodeCellPlace {
            tx_index: 0,
            timestamp_ms: 0,
        },
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let data_hash_hex = format!("0x{}", hex::encode(&data_hash));
    let code_cell_tx_hash_hex = format!("0x{}", hex::encode(&code_cell_tx_hash));

    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(format!(
            r#"{{"scripts":[{{"codeHash":"{}","hashType":"data"}}]}}"#,
            data_hash_hex
        )))
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(json[&format!("{data_hash_hex}:data")]["name"], "Unknown");
    assert_eq!(json[&format!("{data_hash_hex}:data")]["hashType"], "data");
    assert_eq!(
        json[&format!("{data_hash_hex}:data")]["codeCellTxHash"],
        code_cell_tx_hash_hex
    );
    assert_eq!(
        json[&format!("{data_hash_hex}:data")]["codeCellOutputIndex"],
        2
    );

    let request = Request::builder()
        .uri(format!(
            "/api/v1/scripts/code-cell?code_hash={}&hash_type=data",
            data_hash_hex
        ))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["txHash"], code_cell_tx_hash_hex);
    assert_eq!(json["outputIndex"], 2);
}

#[tokio::test]
async fn test_script_lookup_and_code_cells_resolve_unique_reference_without_hash_type() {
    let store = test_store();
    let reference_hash = [0x77; 32];
    let code_cell_tx_hash = vec![0xce; 32];

    // The original input (lane rd/api-lock-names, fix round, T MUST-1): no
    // label row; the binary is a version of the family "UniqueScript", as
    // label import records every registered version. The pair (binary, data)
    // runs that code, so it is named by the family; it is no registered
    // reference of it (the registry registers none here), so the hash type
    // stands beside the name.
    store
        .put_script_family_direct(
            "unique-script",
            &ScriptFamilyInfo {
                family_id: "unique-script".to_string(),
                name: "UniqueScript".to_string(),
                versions_count: 1,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_reference_info_direct(
            0,
            &reference_hash,
            &ckbadger_store::ScriptReferenceInfo {
                reference_hash: reference_hash.to_vec(),
                hash_type: 0,
                lock_cells_count: 3,
                lock_live_cells_count: 1,
                lock_capacity_sum: 500,
                lock_owned_capacity_sum: 200,
                lock_used_capacity_sum: 500,
                lock_owned_knowledge_sum: 200,
                ..Default::default()
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_version(
        &reference_hash,
        &ScriptVersionInfo {
            version_hash: reference_hash.to_vec(),
            name: Some("UniqueScript".to_string()),
            family_id: Some("unique-script".to_string()),
            category: Some("lock".to_string()),
            lock_cells_count: 3,
            lock_live_cells_count: 1,
            lock_capacity_sum: 500,
            lock_owned_capacity_sum: 200,
            lock_used_capacity_sum: 500,
            lock_owned_knowledge_sum: 200,
            ..Default::default()
        },
    );
    batch.put_cell(
        &code_cell_tx_hash,
        1,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 32,
            udt_amount: None,
            data_hash: Some(reference_hash),
        },
        123,
    );
    batch.put_cell_by_data_hash(
        &reference_hash,
        123,
        &code_cell_tx_hash,
        1,
        ckbadger_store::CodeCellPlace {
            tx_index: 0,
            timestamp_ms: 0,
        },
    );
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let reference_hash_hex = format!("0x{}", hex::encode(reference_hash));
    let code_cell_tx_hash_hex = format!("0x{}", hex::encode(&code_cell_tx_hash));

    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(format!(
            r#"{{"scripts":[{{"codeHash":"{}","hashType":"data"}}]}}"#,
            reference_hash_hex
        )))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        json[&format!("{reference_hash_hex}:data")]["resolutionState"],
        "resolved"
    );
    assert_eq!(
        json[&format!("{reference_hash_hex}:data")]["name"],
        "UniqueScript"
    );
    assert_eq!(
        json[&format!("{reference_hash_hex}:data")]["nameBy"],
        "data",
        "the binary by data is no reference the registry registers"
    );
    assert_eq!(
        json[&format!("{reference_hash_hex}:data")]["codeHash"],
        reference_hash_hex
    );
    assert_eq!(
        json[&format!("{reference_hash_hex}:data")]["hashType"],
        "data"
    );
    assert_eq!(
        json[&format!("{reference_hash_hex}:data")]["codeCellTxHash"],
        code_cell_tx_hash_hex
    );

    let request = Request::builder()
        .uri(format!(
            "/api/v1/scripts/code-cells?code_hash={}",
            reference_hash_hex
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["resolvedVersionHash"], reference_hash_hex);
    assert_eq!(json["liveCount"], 1);
    assert_eq!(json["totalCount"], 1);
    assert_eq!(json["codeCells"][0]["txHash"], code_cell_tx_hash_hex);
}

#[tokio::test]
async fn test_script_lookup_and_code_cells_surface_type_reference_ambiguity() {
    let store = test_store();
    // Two live code cells of one type script (so one type reference), with
    // different binaries.
    let reference_hash = compute_script_hash(&[0x33; 32], 1, &[]);
    let version_hash_a = [0xa1; 32];
    let version_hash_b = [0xb2; 32];

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(
        &[0xd1; 32],
        0,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some([0x33; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            data_size: 32,
            udt_amount: None,
            data_hash: Some(version_hash_a),
        },
        100,
    );
    batch.put_cell_by_type(&reference_hash, 100, &[0xd1; 32], 0);
    // a code cell: filed in the code-cell index (only code is a binary; lane
    // rd/api-lock-names, the lead's ruling)
    batch.put_cell_by_data_hash(
        &version_hash_a,
        100,
        &[0xd1; 32],
        0,
        ckbadger_store::CodeCellPlace {
            tx_index: 0,
            timestamp_ms: 0,
        },
    );
    batch.put_live_code_cell(
        &reference_hash,
        &[0xd1; 32],
        0,
        &generic_code_cell_row(&version_hash_a),
    );
    batch.put_cell(
        &[0xd2; 32],
        0,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x55; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some([0x33; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            data_size: 32,
            udt_amount: None,
            data_hash: Some(version_hash_b),
        },
        101,
    );
    batch.put_cell_by_type(&reference_hash, 101, &[0xd2; 32], 0);
    batch.put_cell_by_data_hash(
        &version_hash_b,
        101,
        &[0xd2; 32],
        0,
        ckbadger_store::CodeCellPlace {
            tx_index: 0,
            timestamp_ms: 0,
        },
    );
    batch.put_live_code_cell(
        &reference_hash,
        &[0xd2; 32],
        0,
        &generic_code_cell_row(&version_hash_b),
    );
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let reference_hash_hex = format!("0x{}", hex::encode(&reference_hash));
    let version_hash_a_hex = format!("0x{}", hex::encode(version_hash_a));
    let version_hash_b_hex = format!("0x{}", hex::encode(version_hash_b));

    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(format!(
            r#"{{"scripts":[{{"codeHash":"{}","hashType":"type"}}]}}"#,
            reference_hash_hex
        )))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        json[&format!("{reference_hash_hex}:type")]["resolutionState"],
        "ambiguous"
    );
    assert_eq!(
        json[&format!("{reference_hash_hex}:type")]["ambiguity"]["versionHashes"],
        serde_json::json!([version_hash_a_hex, version_hash_b_hex])
    );

    let request = Request::builder()
        .uri(format!(
            "/api/v1/scripts/code-cells?code_hash={}",
            reference_hash_hex
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["codeCells"], serde_json::json!([]));
    assert_eq!(
        json["ambiguity"]["versionHashes"],
        serde_json::json!([version_hash_a_hex, version_hash_b_hex])
    );
}

#[tokio::test]
async fn test_cells_by_script_uses_exact_reference_form_without_alias() {
    let store = test_store();
    // The cells-by-script listing reads the genesis baseline once per request
    // (fail-fast if absent) for burn-cell tagging.
    seed_genesis_baseline(&store);

    let data_hash = vec![0x70; 32];
    let type_hash = [0x9b; 32];
    let tx_hash = vec![0xab; 32];

    store
        .put_script_info_direct(
            &type_hash,
            1,
            &ckbadger_store::ScriptInfo {
                name: "Default Lock".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_reference_info_direct(
            1,
            &type_hash,
            &ckbadger_store::ScriptReferenceInfo {
                reference_hash: type_hash.to_vec(),
                hash_type: 1,
                lock_live_cells_count: 1,
                ..Default::default()
            },
        )
        .unwrap();
    // Per-form reference counters (production invariant: written for every
    // observed reference form; the endpoint total reads them).
    store
        .put_script_reference_info_direct(
            1,
            &type_hash,
            &ScriptReferenceInfo {
                reference_hash: type_hash.to_vec(),
                hash_type: 1,
                lock_cells_count: 1,
                lock_live_cells_count: 1,
                lock_capacity_sum: 100_00000000,
                lock_owned_capacity_sum: 100_00000000,
                lock_used_capacity_sum: 61_00000000,
                lock_owned_knowledge_sum: 61_00000000,
                ..Default::default()
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(
        &tx_hash,
        0,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: type_hash,
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        },
        123,
    );
    batch.put_cell_by_lock_code(&type_hash, 1, 123, &tx_hash, 0);
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!(
            "/api/v1/cells/by-script?code_hash=0x{}&hash_type=type&script_kind=lock&limit=20",
            hex::encode(&data_hash)
        ))
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();

    assert_eq!(json["total"], 0);
    assert_eq!(data.len(), 0);

    let (status, exact) = get_json(
        &app,
        &format!(
            "/cells/by-script?code_hash=0x{}&hash_type=type&script_kind=lock&limit=20",
            hex::encode(type_hash)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{exact}");
    assert_eq!(exact["total"], 1);
    assert_eq!(
        exact["data"][0]["txHash"],
        format!("0x{}", hex::encode(&tx_hash))
    );
}

#[tokio::test]
async fn test_cells_by_script_type_request_returns_empty_for_data_only_deployment() {
    let store = test_store();
    // The cells-by-script listing reads the genesis baseline once per request
    // (fail-fast if absent) for burn-cell tagging.
    seed_genesis_baseline(&store);

    let data_hash = [0x70; 32];
    let tx_hash = vec![0xab; 32];

    store
        .put_script_reference_info_direct(
            0,
            &data_hash,
            &ckbadger_store::ScriptReferenceInfo {
                reference_hash: data_hash.to_vec(),
                hash_type: 0,
                lock_live_cells_count: 1,
                ..Default::default()
            },
        )
        .unwrap();
    // Per-form reference counters (production invariant: written for every
    // observed reference form; the endpoint total reads them).
    store
        .put_script_reference_info_direct(
            0,
            &data_hash,
            &ScriptReferenceInfo {
                reference_hash: data_hash.to_vec(),
                hash_type: 0,
                lock_cells_count: 1,
                lock_live_cells_count: 1,
                lock_capacity_sum: 100_00000000,
                lock_owned_capacity_sum: 100_00000000,
                lock_used_capacity_sum: 61_00000000,
                lock_owned_knowledge_sum: 61_00000000,
                ..Default::default()
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(
        &tx_hash,
        0,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: data_hash,
            lock_hash_type: 0,
            lock_args: vec![],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        },
        123,
    );
    batch.put_cell_by_lock_code(&data_hash, 0, 123, &tx_hash, 0);
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let data_hash_hex = format!("0x{}", hex::encode(data_hash));

    let request = Request::builder()
        .uri(format!(
            "/api/v1/cells/by-script?code_hash={}&hash_type=data&script_kind=lock&limit=20",
            data_hash_hex
        ))
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["total"], 1);
    assert_eq!(json["data"].as_array().unwrap().len(), 1);

    let request = Request::builder()
        .uri(format!(
            "/api/v1/cells/by-script?code_hash={}&hash_type=type&script_kind=lock&limit=20",
            data_hash_hex
        ))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["total"], 0);
    assert_eq!(json["data"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn test_cells_by_script_hash_type_filters_rows_strictly() {
    // Mixed-form fixture: two live cells share the same lock code_hash bytes
    // but use different hash_types (type vs data). The hash_type query
    // parameter must strictly filter rows, and total must match the filtered
    // row universe (per-form reference counters), not the cross-form counters.
    let store = test_store();
    seed_genesis_baseline(&store);

    let code_hash = [0x9b; 32];
    let tx_type_form = vec![0xa1; 32];
    let tx_data_form = vec![0xa2; 32];

    store
        .put_script_info_direct(
            &code_hash,
            1,
            &ckbadger_store::ScriptInfo {
                name: "Default Lock".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_reference_info_direct(
            1,
            &code_hash,
            &ckbadger_store::ScriptReferenceInfo {
                reference_hash: code_hash.to_vec(),
                hash_type: 1,
                lock_cells_count: 2,
                lock_live_cells_count: 2,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_reference_info_direct(
            1,
            &code_hash,
            &ScriptReferenceInfo {
                reference_hash: code_hash.to_vec(),
                hash_type: 1,
                lock_cells_count: 1,
                lock_live_cells_count: 1,
                lock_capacity_sum: 100_00000000,
                lock_owned_capacity_sum: 100_00000000,
                lock_used_capacity_sum: 61_00000000,
                lock_owned_knowledge_sum: 61_00000000,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_reference_info_direct(
            0,
            &code_hash,
            &ScriptReferenceInfo {
                reference_hash: code_hash.to_vec(),
                hash_type: 0,
                lock_cells_count: 1,
                lock_live_cells_count: 1,
                lock_capacity_sum: 61_00000000,
                lock_owned_capacity_sum: 61_00000000,
                lock_used_capacity_sum: 61_00000000,
                lock_owned_knowledge_sum: 61_00000000,
                ..Default::default()
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(
        &tx_type_form,
        0,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: code_hash,
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        },
        10,
    );
    batch.put_cell_by_lock_code(&code_hash, 1, 10, &tx_type_form, 0);
    batch.put_cell(
        &tx_data_form,
        0,
        &LiveCellInfo {
            capacity: 61_00000000,
            lock_code_hash: code_hash,
            lock_hash_type: 0,
            lock_args: vec![],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        },
        11,
    );
    batch.put_cell_by_lock_code(&code_hash, 0, 11, &tx_data_form, 0);
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;
    let code_hash_hex = format!("0x{}", hex::encode(code_hash));

    let request = Request::builder()
        .uri(format!(
            "/api/v1/cells/by-script?code_hash={}&hash_type=type&script_kind=lock&limit=20",
            code_hash_hex
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();
    assert_eq!(
        data.len(),
        1,
        "hash_type=type must exclude the data-form cell"
    );
    assert_eq!(
        data[0]["txHash"],
        format!("0x{}", hex::encode(&tx_type_form))
    );
    assert_eq!(
        json["total"], 1,
        "total must match the filtered row universe"
    );

    let request = Request::builder()
        .uri(format!(
            "/api/v1/cells/by-script?code_hash={}&hash_type=data&script_kind=lock&limit=20",
            code_hash_hex
        ))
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
        "hash_type=data must exclude the type-form cell"
    );
    assert_eq!(
        data[0]["txHash"],
        format!("0x{}", hex::encode(&tx_data_form))
    );
    assert_eq!(
        json["total"], 1,
        "total must match the filtered row universe"
    );
}

#[tokio::test]
async fn test_get_script_returns_versions_sorted_by_deployed_at() {
    let store = test_store();
    let name = "SECP256K1_BLAKE160".to_string();
    let family_id = "secp256k1-blake160";

    // Type references are the derived hashes of the code cells' type scripts;
    // both newer code cells carry the same one.
    let older_type_hash = compute_script_hash(&[0x30; 32], 1, &[]);
    let newer_type_hash = compute_script_hash(&[0x31; 32], 1, &[]);
    let older_version_hash = [0x33; 32];
    let newer_version_hash = [0x44; 32];
    let older_tx_hash = vec![0xaa; 32];
    let newer_earliest_tx_hash = vec![0xab; 32];
    let newer_tx_hash = vec![0xbb; 32];

    let older_block = 100i64;
    let newer_earliest_block = 150i64;
    let newer_block = 200i64;
    let older_timestamp = 1_700_000_000_000i64;
    let newer_earliest_timestamp = 1_700_050_000_000i64;
    let newer_timestamp = 1_700_100_000_000i64;

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        older_block,
        &CachedBlockHeader {
            hash: vec![0x01; 32],
            timestamp: older_timestamp,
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
            chain_time_ms: older_timestamp,
        },
    );
    batch.put_block_header(
        newer_earliest_block,
        &CachedBlockHeader {
            hash: vec![0x03; 32],
            timestamp: newer_earliest_timestamp,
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
            chain_time_ms: newer_earliest_timestamp,
        },
    );
    batch.put_block_header(
        newer_block,
        &CachedBlockHeader {
            hash: vec![0x04; 32],
            timestamp: newer_timestamp,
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
            chain_time_ms: newer_timestamp,
        },
    );
    batch.put_script_family(
        family_id,
        &ScriptFamilyInfo {
            family_id: family_id.to_string(),
            name: name.clone(),
            versions_count: 2,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name(&name, family_id);
    batch.put_script_version_by_family(family_id, &older_version_hash);
    batch.put_script_version_by_family(family_id, &newer_version_hash);
    batch.put_script_version(
        &older_version_hash,
        &ScriptVersionInfo {
            version_hash: older_version_hash.to_vec(),
            family_id: Some(family_id.to_string()),
            name: Some(name.clone()),
            canonical_reference_hash: Some(older_type_hash.clone()),
            canonical_hash_type: Some(1),
            ..Default::default()
        },
    );
    batch.put_script_version(
        &newer_version_hash,
        &ScriptVersionInfo {
            version_hash: newer_version_hash.to_vec(),
            family_id: Some(family_id.to_string()),
            name: Some(name.clone()),
            canonical_reference_hash: Some(newer_type_hash.clone()),
            canonical_hash_type: Some(1),
            ..Default::default()
        },
    );
    batch.commit().unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(
        &older_tx_hash,
        0,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x20; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some([0x30; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            data_size: 32,
            udt_amount: None,
            data_hash: Some(older_version_hash),
        },
        older_block,
    );
    batch.put_cell_by_type(&older_type_hash, older_block, &older_tx_hash, 0);
    batch.put_cell_by_data_hash(
        &older_version_hash,
        older_block,
        &older_tx_hash,
        0,
        code_cell_place(0, older_timestamp),
    );
    batch.put_live_code_cell(
        &older_type_hash,
        &older_tx_hash,
        0,
        &code_cell_row(&older_version_hash, false, &[0x20; 32], 1, &[]),
    );
    batch.put_cell(
        &newer_earliest_tx_hash,
        0,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some([0x31; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            data_size: 32,
            udt_amount: None,
            data_hash: Some(newer_version_hash),
        },
        newer_earliest_block,
    );
    batch.put_cell_by_type(
        &newer_type_hash,
        newer_earliest_block,
        &newer_earliest_tx_hash,
        0,
    );
    batch.put_cell_by_data_hash(
        &newer_version_hash,
        newer_earliest_block,
        &newer_earliest_tx_hash,
        0,
        code_cell_place(0, newer_earliest_timestamp),
    );
    batch.put_live_code_cell(
        &newer_type_hash,
        &newer_earliest_tx_hash,
        0,
        &code_cell_row(&newer_version_hash, false, &[0x22; 32], 1, &[]),
    );
    batch.put_cell(
        &newer_tx_hash,
        1,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x21; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some([0x31; 32]),
            type_hash_type: Some(1),
            type_args: Some(vec![]),
            data_size: 32,
            udt_amount: None,
            data_hash: Some(newer_version_hash),
        },
        newer_block,
    );
    batch.put_cell_by_type(&newer_type_hash, newer_block, &newer_tx_hash, 1);
    batch.put_cell_by_data_hash(
        &newer_version_hash,
        newer_block,
        &newer_tx_hash,
        1,
        code_cell_place(0, newer_timestamp),
    );
    batch.put_live_code_cell(
        &newer_type_hash,
        &newer_tx_hash,
        1,
        &code_cell_row(&newer_version_hash, false, &[0x21; 32], 1, &[]),
    );
    put_canonical_script_tx(&mut batch, &older_tx_hash, older_block, 0, 3);
    put_canonical_script_tx(
        &mut batch,
        &newer_earliest_tx_hash,
        newer_earliest_block,
        0,
        3,
    );
    put_canonical_script_tx(&mut batch, &newer_tx_hash, newer_block, 0, 3);
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/scripts/SECP256K1_BLAKE160")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let items = json["versions"].as_array().unwrap();

    assert_eq!(items.len(), 2);
    assert_eq!(json["familyId"], family_id);
    assert_eq!(json["name"], name);
    assert_eq!(
        items[0]["versionHash"],
        serde_json::Value::String(format!("0x{}", hex::encode(newer_version_hash)))
    );
    assert_eq!(
        items[0]["canonicalReferenceHash"],
        format!("0x{}", hex::encode(&newer_type_hash))
    );
    assert_eq!(items[0]["canonicalHashType"], "type");
    assert_eq!(items[0]["deployedAt"], newer_earliest_timestamp);
    let newer_deployments = items[0]["deployments"].as_array().unwrap();
    assert_eq!(newer_deployments.len(), 2);
    assert_eq!(
        newer_deployments[0]["codeCellTxHash"],
        format!("0x{}", hex::encode(&newer_earliest_tx_hash))
    );
    assert_eq!(newer_deployments[0]["codeCellOutputIndex"], 0);
    assert_eq!(newer_deployments[0]["deployedAt"], newer_earliest_timestamp);
    assert_eq!(
        newer_deployments[0]["typeReferenceHash"],
        format!("0x{}", hex::encode(&newer_type_hash))
    );
    assert_eq!(
        newer_deployments[0]["dataReferenceHash"],
        format!("0x{}", hex::encode(newer_version_hash))
    );
    assert_eq!(
        items[1]["versionHash"],
        serde_json::Value::String(format!("0x{}", hex::encode(older_version_hash)))
    );
    assert_eq!(
        items[1]["canonicalReferenceHash"],
        format!("0x{}", hex::encode(&older_type_hash))
    );
    assert_eq!(items[1]["canonicalHashType"], "type");
    assert_eq!(items[1]["deployedAt"], older_timestamp);
}

#[tokio::test]
async fn test_get_script_includes_direct_version_hash_reference_without_mapping() {
    let store = test_store();
    let family_id = "default-lock";
    let version_hash = vec![0x70; 32];
    let canonical_type_hash = vec![0x9b; 32];

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        family_id,
        &ScriptFamilyInfo {
            family_id: family_id.to_string(),
            name: "Default Lock".to_string(),
            versions_count: 1,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("Default Lock", family_id);
    batch.put_script_version_by_family(family_id, &version_hash);
    batch.put_script_version(
        &version_hash,
        &ScriptVersionInfo {
            version_hash: version_hash.clone(),
            family_id: Some(family_id.to_string()),
            name: Some("Default Lock".to_string()),
            canonical_reference_hash: Some(canonical_type_hash.clone()),
            canonical_hash_type: Some(1),
            ..Default::default()
        },
    );
    batch.put_script_reference_info(
        2,
        &version_hash,
        &ScriptReferenceInfo {
            reference_hash: version_hash.clone(),
            hash_type: 2,
            lock_live_cells_count: 6,
            lock_cells_count: 8,
            lock_owned_capacity_sum: 800,
            lock_owned_knowledge_sum: 500,
            ..Default::default()
        },
    );
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let request = Request::builder()
        .uri("/api/v1/scripts/Default%20Lock")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let references = json["versions"][0]["references"].as_array().unwrap();

    assert_eq!(references.len(), 1);
    assert_eq!(
        references[0]["referenceHash"],
        format!("0x{}", hex::encode(&version_hash))
    );
    assert_eq!(references[0]["hashType"], "data1");
}

/// Lane "compatible token pages", round 2 (ruling 1): the family detail
/// serves the family's category as the store holds it, the label label
/// import wrote (the bundled registry's, `udt` for its token families, or
/// the operator's overlay's), so a page reads a family's label from it and
/// names no deployment. Another family answers its own, and one without a
/// category an explicit `null`: no default, no mapping, never an omitted
/// field.
#[tokio::test]
async fn script_family_detail_serves_the_stored_category() {
    let store = test_store();
    let families = [
        ("category-token", "Category Token", Some("udt")),
        ("category-lock", "Category Lock", Some("lock")),
        ("category-none", "Category None", None),
    ];
    let mut batch = StoreBatch::new(store.as_ref());
    for (family_id, name, category) in families {
        batch.put_script_family(
            family_id,
            &ScriptFamilyInfo {
                family_id: family_id.to_string(),
                name: name.to_string(),
                category: category.map(str::to_string),
                ..Default::default()
            },
        );
        batch.put_script_family_by_name(name, family_id);
    }
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    for (family_id, name, category) in families {
        let (status, detail) =
            get_json(&app, &format!("/scripts/{}", name.replace(' ', "%20"))).await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        assert_eq!(detail["familyId"], family_id, "{detail}");
        // The key is always sent: `null` is the answer for a family with no
        // category, and an absent key would read the same through an index.
        let expected = category.map_or(serde_json::Value::Null, |category| {
            serde_json::Value::String(category.to_string())
        });
        assert_eq!(
            detail.as_object().unwrap().get("category"),
            Some(&expected),
            "family {family_id}: {detail}"
        );
    }
}

async fn assert_registered_reference_missing_mapping(second_anchor: bool) {
    let store = test_store();
    let family_id = "default-lock";
    let version_hash = vec![0x70; 32];
    let canonical_type_hash = vec![0x9b; 32];

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        family_id,
        &ScriptFamilyInfo {
            family_id: family_id.to_string(),
            name: "Default Lock".to_string(),
            versions_count: 1,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("Default Lock", family_id);
    batch.put_script_version_by_family(family_id, &version_hash);
    batch.put_script_version(
        &version_hash,
        &ScriptVersionInfo {
            version_hash: version_hash.clone(),
            family_id: Some(family_id.to_string()),
            name: Some("Default Lock".to_string()),
            canonical_reference_hash: Some(if second_anchor {
                vec![0x9a; 32]
            } else {
                canonical_type_hash.clone()
            }),
            canonical_hash_type: Some(1),
            registered_references: if second_anchor {
                vec![(vec![0x9a; 32], 1), (canonical_type_hash.clone(), 1)]
            } else {
                vec![(canonical_type_hash.clone(), 1)]
            },
            ..Default::default()
        },
    );
    batch.put_script_reference_info(
        1,
        &canonical_type_hash,
        &ScriptReferenceInfo {
            reference_hash: canonical_type_hash.clone(),
            hash_type: 1,
            lock_live_cells_count: 6,
            lock_cells_count: 8,
            lock_owned_capacity_sum: 800,
            lock_owned_knowledge_sum: 500,
            ..Default::default()
        },
    );
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let request = Request::builder()
        .uri("/api/v1/scripts/Default%20Lock")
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
        .contains("missing reference->version mapping"));
}

#[tokio::test]
async fn test_get_script_fails_when_relevant_canonical_reference_mapping_missing() {
    assert_registered_reference_missing_mapping(false).await;
}

#[tokio::test]
async fn test_get_script_fails_when_second_registered_reference_mapping_missing() {
    assert_registered_reference_missing_mapping(true).await;
}

async fn assert_retired_family_usage_and_utilization(app: &axum::Router, active: bool) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/scripts/Retired%20family/usage")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let usage: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(usage["cellsCount"], 8);
    assert_eq!(usage["liveCellsCount"], 6);
    assert_eq!(usage["capacitySum"], "1000");
    assert_eq!(usage["commonKnowledgeSizeSum"], "600");
    assert_eq!(usage["ownedCapacitySum"], "800");
    assert_eq!(usage["ownedKnowledgeSum"], "500");
    let version_live: i64 = usage["byDeployment"]
        .as_array()
        .unwrap()
        .iter()
        .map(|version| version["liveCellsCount"].as_i64().unwrap())
        .sum();
    assert_eq!(version_live, if active { 6 } else { 0 });

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/charts/most-utilized-scripts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let chart: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(chart["capacityShare"]["data"].as_array().unwrap().len(), 2);
    assert_eq!(chart["capacityShare"]["data"][0]["date"], "2024-01-15");
    assert_eq!(chart["capacityShare"]["data"][1]["date"], "2024-01-16");
    for (name, expected) in [
        ("capacityShare", ["1000", "800"]),
        ("usedShare", ["600", "500"]),
    ] {
        let share = &chart[name];
        let series = share["series"].as_array().unwrap();
        assert_eq!(
            series
                .iter()
                .filter(|s| s["label"] == "Retired family")
                .count(),
            1,
            "{chart}"
        );
        let family = series
            .iter()
            .find(|s| s["label"] == "Retired family")
            .unwrap();
        let key = family["key"].as_str().unwrap();
        assert_eq!(share["data"][0]["values"][key], expected[0]);
        assert_eq!(share["data"][1]["values"][key], expected[1]);
    }
}

async fn assert_type_id_history_without_current_binding(retired_payload: bool) {
    let store = test_store();
    // The complete-day chart walks the canonical height index to certify its
    // calendar boundary. A sparse header fixture is not an indexed chain.
    seed_block_headers_at(
        &store,
        &(0..=40)
            .map(|number| {
                let timestamp = if number == 40 {
                    utc_ms("2024-01-17T02:00:00Z")
                } else if number >= 31 {
                    utc_ms("2024-01-16T02:00:00Z") + (number - 31) * 1000
                } else {
                    utc_ms("2024-01-15T02:00:00Z") + number * 1000
                };
                (number, timestamp)
            })
            .collect::<Vec<_>>(),
    );
    set_script_fixture_block_tx_count(&store, 30, 2);
    set_script_fixture_block_tx_count(&store, 40, 2);
    // The type-id reference is the derived hash of the code cells' TYPE_ID script.
    let reference = compute_script_hash(&ckbadger_store::keys::TYPE_ID_CODE_HASH, 1, &[0x13; 32]);
    let binary = [0x41; 32];
    let history = ScriptVersionInfo {
        version_hash: binary.to_vec(),
        family_id: Some("retired-family".to_string()),
        name: Some("Retired family".to_string()),
        canonical_reference_hash: Some(reference.clone()),
        canonical_hash_type: Some(1),
        type_id_deployments: vec![(reference.clone(), 10)],
        registered_references: vec![(reference.clone(), 1)],
        ..Default::default()
    };
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        "retired-family",
        &ScriptFamilyInfo {
            family_id: "retired-family".to_string(),
            name: "Retired family".to_string(),
            versions_count: 1,
            live_cells_count: 6,
            cells_count: 8,
            lock_cells_count: 8,
            owned_capacity_sum: 800,
            owned_knowledge_sum: 500,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("Retired family", "retired-family");
    batch.put_script_version(&binary, &history);
    batch.put_script_version_by_family("retired-family", &binary);
    batch.put_script_reference_info(
        1,
        &reference,
        &ScriptReferenceInfo {
            reference_hash: reference.clone(),
            hash_type: 1,
            // Cells using the retired code can remain live; these are not code cells.
            lock_live_cells_count: 6,
            lock_cells_count: 8,
            lock_capacity_sum: 1000,
            lock_owned_capacity_sum: 800,
            lock_used_capacity_sum: 600,
            lock_owned_knowledge_sum: 500,
            ..Default::default()
        },
    );
    if retired_payload {
        batch.put_cell(
            &[0x61; 32],
            0,
            &LiveCellInfo {
                data_hash: Some([0x51; 32]),
                data_size: 31_560,
                capacity: 3_200_000_000_000,
                lock_code_hash: [0x12; 32],
                lock_hash_type: 1,
                lock_args: vec![],
                type_code_hash: Some(ckbadger_store::keys::TYPE_ID_CODE_HASH),
                type_hash_type: Some(1),
                type_args: Some(vec![0x13; 32]),
                udt_amount: None,
            },
            20,
        );
        batch.put_cell_by_type(&reference, 20, &[0x61; 32], 0);
    }
    batch.commit().unwrap();
    store
        .put_script_daily_delta(
            &reference,
            1,
            false,
            20240115,
            &ScriptDailyDelta {
                owned_capacity_delta: 1000,
                owned_knowledge_delta: 600,
            },
        )
        .unwrap();
    store
        .put_script_daily_delta(
            &reference,
            1,
            false,
            20240116,
            &ScriptDailyDelta {
                owned_capacity_delta: -200,
                owned_knowledge_delta: -100,
            },
        )
        .unwrap();
    let app = create_router(test_config(store.clone())).await;
    for uri in [
        "/api/v1/scripts/Retired%20family".to_string(),
        "/api/v1/scripts/Retired%20family/charts/capacity-history?from=2024-01-15&to=2024-01-16"
            .to_string(),
    ] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            status,
            StatusCode::OK,
            "{uri}: {}",
            String::from_utf8_lossy(&body)
        );
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        if json.get("versions").is_some() {
            assert_eq!(
                json["versions"][0]["versionHash"],
                format!("0x{}", hex::encode(binary))
            );
            assert_eq!(json["versions"][0]["references"], serde_json::json!([]));
            assert_eq!(json["liveCellsCount"], 6);
            assert_eq!(json["ownedCapacitySum"], "800");
            assert_eq!(json["ownedKnowledgeSum"], "500");
            assert_eq!(json["versions"][0]["liveCellsCount"], 0);
            assert_eq!(json["references"].as_array().unwrap().len(), 1);
            assert_eq!(
                json["references"][0]["currentVersionHash"],
                serde_json::Value::Null
            );
            assert_eq!(json["references"][0]["custody"]["class"], "retired");
        } else {
            assert_eq!(
                json["data"],
                serde_json::json!([
                    // re-pinned on purpose (lane p-assets): each day states the whole its cells
                    // hold, `capacity`, beside its parts, so a page sums nothing
                    {"date": "2024-01-15", "values": {"occupiedCapacity": "600", "freeCapacity": "400", "capacity": "1000"}},
                    {"date": "2024-01-16", "values": {"occupiedCapacity": "500", "freeCapacity": "300", "capacity": "800"}},
                ])
            );
        }
    }
    assert_retired_family_usage_and_utilization(&app, false).await;
    for suffix in ["", "&hash_type=type"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/scripts/code-cells?code_hash=0x{}{suffix}",
                        hex::encode(&reference)
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["resolvedVersionHash"].is_null(), "{json}");
        assert_eq!(json["codeCells"], serde_json::json!([]));
    }
    assert_eq!(
        store
            .get_script_reference_version_hash(1, &reference)
            .unwrap(),
        None
    );
    assert_eq!(
        store.get_script_version(&binary).unwrap(),
        Some(history.clone())
    );

    // Reactivation adds a new observed binary and publishes its exact binding.
    // Historical provenance stays intact and only the new version owns usage.
    let active_binary = [0x71; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_version(
        &active_binary,
        &ScriptVersionInfo {
            version_hash: active_binary.to_vec(),
            type_id_deployments: vec![(reference.clone(), 30)],
            registered_references: Vec::new(),
            lock_live_cells_count: 6,
            lock_cells_count: 8,
            lock_capacity_sum: 1000,
            lock_owned_capacity_sum: 800,
            lock_used_capacity_sum: 600,
            lock_owned_knowledge_sum: 500,
            ..history.clone()
        },
    );
    batch.put_script_version_by_family("retired-family", &active_binary);
    batch.put_script_reference_to_version(1, &reference, &active_binary);
    // Consumed as the live writer consumes: marker and cell_by_type row together.
    batch.delete_cell(&[0x61; 32], 0);
    batch.delete_cell_by_type(&reference, 20, &[0x61; 32], 0);
    let active_tx = vec![0x72; 32];
    batch.put_cell(
        &active_tx,
        0,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x12; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some(ckbadger_store::keys::TYPE_ID_CODE_HASH),
            type_hash_type: Some(1),
            type_args: Some(vec![0x13; 32]),
            data_size: 32,
            data_hash: Some(active_binary),
            udt_amount: None,
        },
        30,
    );
    batch.put_cell_by_type(&reference, 30, &active_tx, 0);
    batch.put_cell_by_data_hash(
        &active_binary,
        30,
        &active_tx,
        0,
        code_cell_place(1, utc_ms("2024-01-15T02:00:00Z") + 30 * 1000),
    );
    batch.put_live_code_cell(
        &reference,
        &active_tx,
        0,
        &code_cell_row(&active_binary, true, &[0x12; 32], 1, &[]),
    );
    put_canonical_script_tx(&mut batch, &active_tx, 30, 1, 1);
    batch.put_script_family(
        "retired-family",
        &ScriptFamilyInfo {
            family_id: "retired-family".to_string(),
            name: "Retired family".to_string(),
            versions_count: 2,
            live_cells_count: 6,
            cells_count: 8,
            lock_cells_count: 8,
            owned_capacity_sum: 800,
            owned_knowledge_sum: 500,
            ..Default::default()
        },
    );
    batch.commit().unwrap();
    // Keep the pre-upgrade warmup cache: membership must use the same pinned
    // canonical metadata view as the newly published current binding.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/scripts/Retired%20family")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let versions = json["versions"].as_array().unwrap();
    assert_eq!(versions.len(), 2);
    let active = versions
        .iter()
        .find(|version| version["versionHash"] == format!("0x{}", hex::encode(active_binary)))
        .unwrap();
    assert_eq!(
        active["references"][0]["referenceHash"],
        format!("0x{}", hex::encode(&reference))
    );
    assert_eq!(active["liveCellsCount"], 6);
    assert_retired_family_usage_and_utilization(&app, true).await;
    let response = app.clone().oneshot(Request::builder().uri(
        "/api/v1/scripts/Retired%20family/charts/capacity-history?from=2024-01-15&to=2024-01-16"
    ).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let chart: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        chart["data"],
        serde_json::json!([
            // re-pinned on purpose (lane p-assets): `capacity` beside the parts
            {"date": "2024-01-15", "values": {"occupiedCapacity": "600", "freeCapacity": "400", "capacity": "1000"}},
            {"date": "2024-01-16", "values": {"occupiedCapacity": "500", "freeCapacity": "300", "capacity": "800"}},
        ])
    );
    for suffix in ["", "&hash_type=type"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/scripts/code-cells?code_hash=0x{}{suffix}",
                        hex::encode(&reference)
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            json["resolvedVersionHash"],
            format!("0x{}", hex::encode(active_binary))
        );
    }
    assert_eq!(
        store.get_script_version(&binary).unwrap(),
        Some(history.clone())
    );

    // Reusing an earlier binary updates a row already present in the warmup
    // cache. The family response must read its current counters, not that cache.
    let mut old_reactivated = store.get_script_version(&active_binary).unwrap().unwrap();
    old_reactivated.version_hash = binary.to_vec();
    old_reactivated.type_id_deployments = vec![(reference.clone(), 10), (reference.clone(), 40)];
    old_reactivated.registered_references = history.registered_references.clone();
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_version(&binary, &old_reactivated);
    batch.put_script_version(
        &active_binary,
        &ScriptVersionInfo {
            version_hash: active_binary.to_vec(),
            type_id_deployments: vec![(reference.clone(), 30)],
            registered_references: Vec::new(),
            ..history
        },
    );
    batch.put_script_reference_to_version(1, &reference, &binary);
    batch.delete_cell(&[0x72; 32], 0);
    batch.delete_cell_by_type(&reference, 30, &[0x72; 32], 0);
    batch.delete_live_code_cell(&reference, &[0x72; 32], 0);
    let consuming_tx = vec![0x74; 32];
    // Consumed by `consuming_tx`, indexed at (40, 0) below.
    batch.put_consumed_cell_meta(&[0x72; 32], 0, 30, 40, 0);
    put_canonical_script_tx(&mut batch, &consuming_tx, 40, 0, 1);
    let reactivated_tx = vec![0x75; 32];
    batch.put_cell(
        &reactivated_tx,
        0,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x12; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some(ckbadger_store::keys::TYPE_ID_CODE_HASH),
            type_hash_type: Some(1),
            type_args: Some(vec![0x13; 32]),
            data_size: 32,
            data_hash: Some(binary),
            udt_amount: None,
        },
        40,
    );
    batch.put_cell_by_type(&reference, 40, &reactivated_tx, 0);
    batch.put_cell_by_data_hash(
        &binary,
        40,
        &reactivated_tx,
        0,
        code_cell_place(1, utc_ms("2024-01-17T02:00:00Z")),
    );
    batch.put_live_code_cell(
        &reference,
        &reactivated_tx,
        0,
        &code_cell_row(&binary, true, &[0x12; 32], 1, &[]),
    );
    put_canonical_script_tx(&mut batch, &reactivated_tx, 40, 1, 1);
    batch.commit().unwrap();
    assert_retired_family_usage_and_utilization(&app, true).await;
    let mut inconsistent_family = store.get_script_family("retired-family").unwrap().unwrap();
    inconsistent_family.owned_capacity_sum += 1;
    store
        .put_script_family_direct("retired-family", &inconsistent_family)
        .unwrap();
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/scripts/Retired%20family/usage")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let error: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("retired-family"),
        "{error}"
    );
}

#[tokio::test]
async fn test_type_id_retirement_family_and_current_code_endpoints() {
    assert_type_id_history_without_current_binding(true).await;
}

#[tokio::test]
async fn test_type_id_burn_family_and_current_code_endpoints() {
    assert_type_id_history_without_current_binding(false).await;
}

#[tokio::test]
async fn test_get_script_ignores_unrelated_unresolved_reference_info() {
    let store = test_store();
    let family_id = "default-lock";
    let version_hash = vec![0x70; 32];
    let canonical_type_hash = vec![0x9b; 32];
    let unrelated_reference = vec![0xaa; 32];

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        family_id,
        &ScriptFamilyInfo {
            family_id: family_id.to_string(),
            name: "Default Lock".to_string(),
            versions_count: 1,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("Default Lock", family_id);
    batch.put_script_version_by_family(family_id, &version_hash);
    batch.put_script_version(
        &version_hash,
        &ScriptVersionInfo {
            version_hash: version_hash.clone(),
            family_id: Some(family_id.to_string()),
            name: Some("Default Lock".to_string()),
            canonical_reference_hash: Some(canonical_type_hash.clone()),
            canonical_hash_type: Some(1),
            ..Default::default()
        },
    );
    batch.put_script_reference_info(
        1,
        &unrelated_reference,
        &ScriptReferenceInfo {
            reference_hash: unrelated_reference.clone(),
            hash_type: 1,
            lock_live_cells_count: 6,
            lock_cells_count: 8,
            lock_owned_capacity_sum: 800,
            lock_owned_knowledge_sum: 500,
            ..Default::default()
        },
    );
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let request = Request::builder()
        .uri("/api/v1/scripts/Default%20Lock")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let references = json["versions"][0]["references"].as_array().unwrap();
    assert_eq!(references.len(), 0);
}

#[tokio::test]
async fn test_get_script_usage_aggregates_family_references() {
    let store = test_store();
    let family_id = "default-lock";
    let version_a = vec![0x11; 32];
    let version_b = vec![0x22; 32];

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        family_id,
        &ScriptFamilyInfo {
            family_id: family_id.to_string(),
            name: "Default Lock".to_string(),
            versions_count: 2,
            cells_count: 9,
            live_cells_count: 5,
            lock_cells_count: 4,
            type_cells_count: 5,
            owned_capacity_sum: 700,
            owned_knowledge_sum: 400,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("Default Lock", family_id);
    batch.put_script_version_by_family(family_id, &version_a);
    batch.put_script_version_by_family(family_id, &version_b);
    batch.put_script_version(
        &version_a,
        &ScriptVersionInfo {
            version_hash: version_a.clone(),
            family_id: Some(family_id.to_string()),
            name: Some("Default Lock".to_string()),
            category: Some("lock".to_string()),
            lock_cells_count: 4,
            lock_live_cells_count: 3,
            lock_capacity_sum: 500,
            lock_owned_capacity_sum: 300,
            lock_used_capacity_sum: 260,
            lock_owned_knowledge_sum: 180,
            ..Default::default()
        },
    );
    batch.put_script_version(
        &version_b,
        &ScriptVersionInfo {
            version_hash: version_b.clone(),
            family_id: Some(family_id.to_string()),
            name: Some("Default Lock".to_string()),
            category: Some("type".to_string()),
            type_cells_count: 5,
            type_live_cells_count: 2,
            type_capacity_sum: 700,
            type_owned_capacity_sum: 400,
            type_used_capacity_sum: 500,
            type_owned_knowledge_sum: 220,
            ..Default::default()
        },
    );
    // Match the canonical reference facts from which the writer materializes
    // these version/family totals; unrelated ScriptInfo labels are not members.
    batch.put_script_reference_to_version(0, &version_a, &version_a);
    batch.put_script_reference_to_version(0, &version_b, &version_b);
    batch.put_script_reference_info(
        0,
        &version_a,
        &ScriptReferenceInfo {
            reference_hash: version_a.clone(),
            hash_type: 0,
            lock_cells_count: 4,
            lock_live_cells_count: 3,
            lock_capacity_sum: 500,
            lock_owned_capacity_sum: 300,
            lock_used_capacity_sum: 260,
            lock_owned_knowledge_sum: 180,
            ..Default::default()
        },
    );
    batch.put_script_reference_info(
        0,
        &version_b,
        &ScriptReferenceInfo {
            reference_hash: version_b.clone(),
            hash_type: 0,
            type_cells_count: 5,
            type_live_cells_count: 2,
            type_capacity_sum: 700,
            type_owned_capacity_sum: 400,
            type_used_capacity_sum: 500,
            type_owned_knowledge_sum: 220,
            ..Default::default()
        },
    );
    batch.commit().unwrap();

    store
        .put_script_info_direct(
            &[0xaa; 32],
            1,
            &ckbadger_store::ScriptInfo {
                name: "Default Lock".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_reference_info_direct(
            1,
            &[0xaa; 32],
            &ckbadger_store::ScriptReferenceInfo {
                reference_hash: [0xaa; 32].to_vec(),
                hash_type: 1,
                lock_cells_count: 999,
                lock_live_cells_count: 999,
                lock_capacity_sum: 999_999,
                lock_owned_capacity_sum: 999_999,
                lock_used_capacity_sum: 999_999,
                lock_owned_knowledge_sum: 999_999,
                ..Default::default()
            },
        )
        .unwrap();

    let app = create_router(test_config(store)).await;
    let request = Request::builder()
        .uri("/api/v1/scripts/Default%20Lock/usage")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(json["name"], "Default Lock");
    assert_eq!(json["cellsCount"], 9);
    assert_eq!(json["liveCellsCount"], 5);
    assert_eq!(json["capacitySum"], "1200");
    assert_eq!(json["ownedCapacitySum"], "700");
    assert_eq!(json["commonKnowledgeSizeSum"], "760");
    assert_eq!(json["ownedKnowledgeSum"], "400");
    assert_eq!(
        json["byDeployment"][0]["codeHash"],
        format!("0x{}", hex::encode(&version_a))
    );
    assert_eq!(
        json["byDeployment"][1]["codeHash"],
        format!("0x{}", hex::encode(&version_b))
    );
}

#[tokio::test]
async fn test_get_script_usage_returns_not_found_for_unknown_family() {
    let store = test_store();
    let app = create_router(test_config(store)).await;

    let request = Request::builder()
        .uri("/api/v1/scripts/Unknown%20Family/usage")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_script_capacity_chart_aggregates_deployments() {
    let store = test_store();

    let code_hash_a = vec![0x11; 32];
    let code_hash_b = vec![0x22; 32];
    let version_a = vec![0xA1; 32];
    let version_b = vec![0xB1; 32];
    let name = "SECP256K1_BLAKE160".to_string();
    let family_id = "family:secp";

    // Family-shaped fixture: the {name} chart aggregates the family's member
    // reference forms (same membership computation as the usage counters).
    store
        .put_script_family_direct(
            family_id,
            &ScriptFamilyInfo {
                family_id: family_id.to_string(),
                name: name.clone(),
                versions_count: 2,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_family_name_direct(&name, family_id)
        .unwrap();
    for (version_hash, reference_hash) in [(&version_a, &code_hash_a), (&version_b, &code_hash_b)] {
        store
            .put_script_version(
                version_hash,
                &ScriptVersionInfo {
                    version_hash: (*version_hash).clone(),
                    family_id: Some(family_id.to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_version_by_family_direct(family_id, version_hash)
            .unwrap();
        store
            .put_script_reference_to_version_direct(1, reference_hash, version_hash)
            .unwrap();
        store
            .put_script_reference_info_direct(
                1,
                reference_hash,
                &ScriptReferenceInfo {
                    reference_hash: (*reference_hash).clone(),
                    hash_type: 1,
                    ..Default::default()
                },
            )
            .unwrap();
    }

    store
        .put_script_daily_delta(
            &code_hash_a,
            1,
            false,
            20240115,
            &ScriptDailyDelta {
                owned_capacity_delta: 100,
                owned_knowledge_delta: 60,
            },
        )
        .unwrap();
    store
        .put_script_daily_delta(
            &code_hash_a,
            1,
            false,
            20240117,
            &ScriptDailyDelta {
                owned_capacity_delta: -20,
                owned_knowledge_delta: -10,
            },
        )
        .unwrap();
    store
        .put_script_daily_delta(
            &code_hash_b,
            1,
            false,
            20240115,
            &ScriptDailyDelta {
                owned_capacity_delta: 50,
                owned_knowledge_delta: 30,
            },
        )
        .unwrap();
    store
        .put_script_daily_delta(
            &code_hash_b,
            1,
            false,
            20240117,
            &ScriptDailyDelta {
                owned_capacity_delta: 10,
                owned_knowledge_delta: 5,
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        300,
        &CachedBlockHeader {
            hash: vec![0x03; 32],
            timestamp: 1_705_536_000_000,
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
            chain_time_ms: 1_705_536_000_000,
        },
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/scripts/SECP256K1_BLAKE160/charts/capacity-history")
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();
    assert_eq!(json["title"], "SECP256K1_BLAKE160 Capacity History");
    assert_eq!(data.len(), 3);
    assert_eq!(data[0]["date"], "2024-01-15");
    assert_eq!(data[0]["values"]["occupiedCapacity"], "90");
    assert_eq!(data[0]["values"]["freeCapacity"], "60");
    assert_eq!(data[1]["date"], "2024-01-16");
    assert_eq!(data[1]["values"]["occupiedCapacity"], "90");
    assert_eq!(data[1]["values"]["freeCapacity"], "60");
    assert_eq!(data[2]["date"], "2024-01-17");
    assert_eq!(data[2]["values"]["occupiedCapacity"], "85");
    assert_eq!(data[2]["values"]["freeCapacity"], "55");
    // SC-S8: the peak of total CKB held (used + unused), the first greatest day; re-pinned by
    // its name (code review 2026-12-04, S1: `totalPeak` became `historyPeak`, the history's)
    assert_eq!(
        json["historyPeak"],
        serde_json::json!({ "date": "2024-01-15", "value": "150" })
    );

    let request = Request::builder()
        .uri("/api/v1/scripts/SECP256K1_BLAKE160/charts/capacity-history?from=2024-01-16&to=2024-01-16")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["date"], "2024-01-16");
    assert_eq!(data[0]["values"]["occupiedCapacity"], "90");
    assert_eq!(data[0]["values"]["freeCapacity"], "60");
}

/// Lane L7 (board 18, ask 4): a script's capacity history over a window. Two families of one
/// reference each: "Old" holds CKB from 2024-01-05, long before a ten-day window; "Young" begins
/// on 2024-01-15, inside it. The sync tip's chain day is 2024-01-20 (UTC+8), so the last complete
/// day is 2024-01-19; both families move on 2024-01-20 too, a day not complete.
fn windowed_history_store() -> (Arc<CkbadgerStore>, Vec<u8>, Vec<u8>) {
    let store = test_store();
    let old_reference = vec![0x4a; 32];
    let young_reference = vec![0x4b; 32];
    seed_one_reference_family(
        &store,
        "family:old",
        "Old",
        &[0xA4; 32],
        &old_reference,
        &[
            (20240105, 1_000, 600),
            (20240110, 500, 100),
            (20240116, -300, -50),
            (20240120, 7, 0),
        ],
    );
    seed_one_reference_family(
        &store,
        "family:young",
        "Young",
        &[0xB4; 32],
        &young_reference,
        &[(20240115, 200, 120), (20240117, 40, 0), (20240120, 9, 9)],
    );
    seed_block_headers_at(
        &store,
        &[
            (0, utc_ms("2024-01-01T02:00:00Z")),
            (1, utc_ms("2024-01-20T02:00:00Z")),
        ],
    );
    (store, old_reference, young_reference)
}

/// A family of one version and one type reference, its owned capacity and knowledge moving by
/// `deltas` (`(YYYYMMDD, capacity, knowledge)`), as the script windows' tests read it.
fn seed_one_reference_family(
    store: &CkbadgerStore,
    family_id: &str,
    name: &str,
    version: &[u8],
    reference: &[u8],
    deltas: &[(u32, i128, i128)],
) {
    store
        .put_script_family_direct(
            family_id,
            &ScriptFamilyInfo {
                family_id: family_id.to_string(),
                name: name.to_string(),
                versions_count: 1,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_family_name_direct(name, family_id)
        .unwrap();
    store
        .put_script_version(
            version,
            &ScriptVersionInfo {
                version_hash: version.to_vec(),
                family_id: Some(family_id.to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_version_by_family_direct(family_id, version)
        .unwrap();
    store
        .put_script_reference_to_version_direct(1, reference, version)
        .unwrap();
    store
        .put_script_reference_info_direct(
            1,
            reference,
            &ScriptReferenceInfo {
                reference_hash: reference.to_vec(),
                hash_type: 1,
                ..Default::default()
            },
        )
        .unwrap();
    for &(date, capacity, knowledge) in deltas {
        store
            .put_script_daily_delta(
                reference,
                1,
                false,
                date,
                &ScriptDailyDelta {
                    owned_capacity_delta: capacity,
                    owned_knowledge_delta: knowledge,
                },
            )
            .unwrap();
    }
}

async fn get_status_json(app: &axum::Router, uri: &str) -> (StatusCode, serde_json::Value) {
    let response = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&body)
        .unwrap_or_else(|_| serde_json::Value::String(String::from_utf8_lossy(&body).into()));
    (status, json)
}

/// Lane L7: a window the route cannot answer truly is refused with a 400 that says why, never
/// clamped: a `to` on the tip's own day (not complete) or after it, a `from` after `to`, a `from`
/// alone after the last complete day, a `days` beside `from`/`to`, a `days` of none or not a
/// number, a malformed date. Both routes (by name, by code hash) take the same window.
#[tokio::test]
async fn script_capacity_history_refuses_a_window_it_cannot_answer_truly() {
    let (store, old_reference, _) = windowed_history_store();
    let app = create_router(test_config(store)).await;
    let by_code_hash = format!(
        "/api/v1/scripts/charts/capacity-history?code_hash=0x{}&hash_type=type&",
        hex::encode(&old_reference)
    );
    for base in [
        "/api/v1/scripts/Old/charts/capacity-history?",
        by_code_hash.as_str(),
    ] {
        for (query, says) in [
            // the tip's own chain day: begun, not complete
            ("from=2024-01-11&to=2024-01-20", "2024-01-19"),
            // a day not begun
            ("from=2024-01-12&to=2024-01-21", "2024-01-19"),
            ("to=2024-01-20", "2024-01-19"),
            ("from=2024-01-12&to=2024-01-11", "after"),
            ("from=2024-01-20", "2024-01-19"),
            ("days=0", "days"),
            ("days=ten", "days"),
            ("days=-3", "days"),
            ("days=10&from=2024-01-10", "days"),
            ("days=10&to=2024-01-19", "days"),
            ("from=2024-13-01&to=2024-01-19", "from"),
            ("from=2024-01-10&to=19-01-2024", "to"),
        ] {
            let uri = format!("{base}{query}");
            let (status, json) = get_status_json(&app, &uri).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {json}");
            assert_eq!(json["error"], "bad_request", "{uri}: {json}");
            let message = json["message"].as_str().unwrap_or_default();
            assert!(
                message.contains(says),
                "{uri}: the refusal must say why ({says}): {json}"
            );
        }
    }
}

/// Code review 2026-12-04, S3: a window is refused for what it asks, whatever the script resolves
/// to. A `code_hash` filter matching none of the family's references resolves to no reference;
/// the route answered such a request 200 with no day, the empty answer given before the window
/// was resolved, while the same window of a reference it has was a 400.
#[tokio::test]
async fn script_capacity_history_refuses_a_window_whatever_the_script_resolves_to() {
    let (store, old_reference, _) = windowed_history_store();
    let app = create_router(test_config(store)).await;
    let no_reference = format!("code_hash=0x{}", "cd".repeat(32));
    let its_reference = format!("code_hash=0x{}", hex::encode(&old_reference));
    for (query, says) in [
        // a day not begun, the tip's own day (begun, not complete), a `from` alone after the
        // last complete day 2024-01-19
        ("to=2999-01-01", "2024-01-19"),
        ("from=2024-01-12&to=2024-01-20", "2024-01-19"),
        ("from=2024-01-20", "2024-01-19"),
    ] {
        for filter in [&no_reference, &its_reference] {
            let uri = format!("/api/v1/scripts/Old/charts/capacity-history?{filter}&{query}");
            let (status, json) = get_status_json(&app, &uri).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {json}");
            assert_eq!(json["error"], "bad_request", "{uri}: {json}");
            let message = json["message"].as_str().unwrap_or_default();
            assert!(
                message.contains(says),
                "{uri}: the refusal must say why ({says}): {json}"
            );
        }
    }
    // a window the route can answer, of no reference: no day
    let none = get_ok(
        &app,
        &format!("/api/v1/scripts/Old/charts/capacity-history?{no_reference}&days=10"),
    )
    .await;
    assert_eq!(none["data"], serde_json::json!([]), "{none}");
    assert_eq!(none["firstDay"], serde_json::Value::Null, "{none}");
}

/// Code review 2026-12-04, S3: with no block indexed no chain day is complete, so a window is a
/// 503 `initializing` whatever the script resolves to (a script of no reference answered 200 with
/// no day); the whole history, asked with no window, is empty.
#[tokio::test]
async fn script_capacity_history_window_before_any_block_is_initializing_whatever_the_script_resolves_to(
) {
    let store = test_store();
    let reference = vec![0x4c; 32];
    seed_one_reference_family(
        &store,
        "family:unsynced",
        "Unsynced",
        &[0xC4; 32],
        &reference,
        &[],
    );
    let app = create_router(test_config(store)).await;
    let no_reference = format!("code_hash=0x{}&", "cd".repeat(32));
    let its_reference = format!("code_hash=0x{}&", hex::encode(&reference));
    for filter in ["", its_reference.as_str(), no_reference.as_str()] {
        for window in ["days=10", "to=2024-01-19", "from=2024-01-01"] {
            let uri = format!("/api/v1/scripts/Unsynced/charts/capacity-history?{filter}{window}");
            let (status, json) = get_status_json(&app, &uri).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{uri}: {json}");
            assert_eq!(json["error"], "initializing", "{uri}: {json}");
        }
        let uri = format!("/api/v1/scripts/Unsynced/charts/capacity-history?{filter}");
        let whole = get_ok(&app, &uri).await;
        assert_eq!(whole["data"], serde_json::json!([]), "{uri}: {whole}");
    }
}

/// Lane L7: every day a window answers is the unranged history's same day, exactly; a window
/// asked by `days` ends at the last complete day (the unranged history's last day), never on the
/// tip's own day; and no window answers a day the unranged history does not.
#[tokio::test]
async fn script_capacity_history_window_is_the_whole_history_day_for_day() {
    let (store, old_reference, young_reference) = windowed_history_store();
    let app = create_router(test_config(store)).await;
    for (whole_uri, ranged_base) in [
        (
            "/api/v1/scripts/Old/charts/capacity-history".to_string(),
            "/api/v1/scripts/Old/charts/capacity-history?".to_string(),
        ),
        (
            "/api/v1/scripts/Young/charts/capacity-history".to_string(),
            "/api/v1/scripts/Young/charts/capacity-history?".to_string(),
        ),
        (
            format!(
                "/api/v1/scripts/charts/capacity-history?code_hash=0x{}&hash_type=type",
                hex::encode(&old_reference)
            ),
            format!(
                "/api/v1/scripts/charts/capacity-history?code_hash=0x{}&hash_type=type&",
                hex::encode(&old_reference)
            ),
        ),
        (
            format!(
                "/api/v1/scripts/charts/capacity-history?code_hash=0x{}&hash_type=type",
                hex::encode(&young_reference)
            ),
            format!(
                "/api/v1/scripts/charts/capacity-history?code_hash=0x{}&hash_type=type&",
                hex::encode(&young_reference)
            ),
        ),
    ] {
        let whole = get_ok(&app, &whole_uri).await;
        let whole_days = whole["data"].as_array().unwrap().clone();
        assert_eq!(
            whole_days.last().unwrap()["date"],
            "2024-01-19",
            "{whole_uri}: the whole history ends at the last complete day"
        );
        let mut compared = 0;
        for query in [
            "days=1",
            "days=3",
            "days=5",
            "days=10",
            "days=15",
            "days=30",
            "days=365",
            "from=2024-01-12&to=2024-01-19",
            "from=2024-01-01&to=2024-01-19",
            "from=2024-01-16&to=2024-01-17",
            "from=2024-01-10",
            // a window with no change inside it: every day the holding the days before it made
            "from=2024-01-17",
            "to=2024-01-16",
        ] {
            let uri = format!("{ranged_base}{query}");
            let ranged = get_ok(&app, &uri).await;
            let ranged_days = ranged["data"].as_array().unwrap();
            for day in ranged_days {
                let same = whole_days
                    .iter()
                    .find(|whole_day| whole_day["date"] == day["date"])
                    .unwrap_or_else(|| {
                        panic!("{uri}: {} is a day the whole history does not answer", day)
                    });
                assert_eq!(
                    day, same,
                    "{uri}: a ranged day differs from the whole history's"
                );
                compared += 1;
            }
            if query.starts_with("days=") {
                assert_eq!(
                    ranged_days.last().unwrap()["date"],
                    "2024-01-19",
                    "{uri}: a window by days ends at the last complete day"
                );
            }
            // the window's days are the whole history's days inside it: none missing
            let first = ranged_days.first().unwrap()["date"].as_str().unwrap();
            let last = ranged_days.last().unwrap()["date"].as_str().unwrap();
            let inside = whole_days
                .iter()
                .filter(|whole_day| {
                    let date = whole_day["date"].as_str().unwrap();
                    first <= date && date <= last
                })
                .count();
            assert_eq!(inside, ranged_days.len(), "{uri}");
            assert_eq!(ranged["firstDay"], whole["firstDay"], "{uri}");
        }
        assert!(compared > 0, "{whole_uri}");
        assert_eq!(whole["firstDay"], whole_days[0]["date"], "{whole_uri}");
    }
}

/// Lane L7 (READ-A7 A7: "rose from 0 CKB on 2025-12-02" of a family whose first day was
/// 2026-09-21): a window that opens before a family existed answers from the family's own first
/// day, never with rows of zero before it; `firstDay` names the history's first day, so a reader
/// knows whether the answer's first day is the history's or only the window's edge.
#[tokio::test]
async fn script_capacity_history_window_opening_before_the_family_starts_at_its_first_day() {
    let (store, _, _) = windowed_history_store();
    let app = create_router(test_config(store)).await;

    let young = get_ok(
        &app,
        "/api/v1/scripts/Young/charts/capacity-history?days=10",
    )
    .await;
    let days = young["data"].as_array().unwrap();
    assert_eq!(days.len(), 5, "{young}");
    assert_eq!(days[0]["date"], "2024-01-15", "{young}");
    assert_eq!(
        days[0]["values"],
        serde_json::json!({"occupiedCapacity": "120", "freeCapacity": "80", "capacity": "200"})
    );
    assert_eq!(days[4]["date"], "2024-01-19", "{young}");
    assert_eq!(
        days[4]["values"],
        serde_json::json!({"occupiedCapacity": "120", "freeCapacity": "120", "capacity": "240"})
    );
    assert_eq!(young["firstDay"], "2024-01-15", "{young}");

    let young = get_ok(
        &app,
        "/api/v1/scripts/Young/charts/capacity-history?from=2023-12-01&to=2024-01-16",
    )
    .await;
    let dates: Vec<&str> = young["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|day| day["date"].as_str().unwrap())
        .collect();
    assert_eq!(dates, ["2024-01-15", "2024-01-16"], "{young}");

    // a window wholly before the family: nothing to say of days before it existed
    let before = get_ok(
        &app,
        "/api/v1/scripts/Young/charts/capacity-history?from=2024-01-01&to=2024-01-14",
    )
    .await;
    assert_eq!(before["data"], serde_json::json!([]), "{before}");
    assert_eq!(before["firstDay"], serde_json::Value::Null, "{before}");

    // the old family's window opens at the window's edge: ten days, its first day's holding the
    // whole history's on that day (not zero), its `firstDay` before the window
    let old = get_ok(&app, "/api/v1/scripts/Old/charts/capacity-history?days=10").await;
    let days = old["data"].as_array().unwrap();
    assert_eq!(days.len(), 10, "{old}");
    assert_eq!(days[0]["date"], "2024-01-10", "{old}");
    assert_eq!(
        days[0]["values"],
        serde_json::json!({"occupiedCapacity": "700", "freeCapacity": "800", "capacity": "1500"})
    );
    assert_eq!(days[9]["date"], "2024-01-19", "{old}");
    assert_eq!(
        days[9]["values"],
        serde_json::json!({"occupiedCapacity": "650", "freeCapacity": "550", "capacity": "1200"})
    );
    assert_eq!(old["firstDay"], "2024-01-05", "{old}");
}

/// Code review 2026-12-04, S1: a script page's note "CKB held peaked at X on DATE" read the
/// answer's `totalPeak`, the window's first greatest day, as the script's: at 30 d it named a day
/// of the window, and each range named another. `historyPeak` is the history's: its first
/// greatest day of CKB held from its first day through the answer's last day, whatever day the
/// window opens. Every window ending at the last complete day (`days`, or no `to`: every window a
/// page asks) states the unranged answer's peak; no field states the window's.
#[tokio::test]
async fn script_capacity_history_states_the_history_peak_whatever_day_the_window_opens() {
    let (store, old_reference, young_reference) = windowed_history_store();
    let app = create_router(test_config(store)).await;
    // Old holds 1,000 from 2024-01-05, 1,500 from 2024-01-10, 1,200 from 2024-01-16; Young 200
    // from 2024-01-15, 240 from 2024-01-17; the last complete day is 2024-01-19
    for (whole_uri, ranged_base, peak) in [
        (
            "/api/v1/scripts/Old/charts/capacity-history".to_string(),
            "/api/v1/scripts/Old/charts/capacity-history?".to_string(),
            serde_json::json!({ "date": "2024-01-10", "value": "1500" }),
        ),
        (
            format!(
                "/api/v1/scripts/charts/capacity-history?code_hash=0x{}&hash_type=type",
                hex::encode(&old_reference)
            ),
            format!(
                "/api/v1/scripts/charts/capacity-history?code_hash=0x{}&hash_type=type&",
                hex::encode(&old_reference)
            ),
            serde_json::json!({ "date": "2024-01-10", "value": "1500" }),
        ),
        (
            "/api/v1/scripts/Young/charts/capacity-history".to_string(),
            "/api/v1/scripts/Young/charts/capacity-history?".to_string(),
            serde_json::json!({ "date": "2024-01-17", "value": "240" }),
        ),
        (
            format!(
                "/api/v1/scripts/charts/capacity-history?code_hash=0x{}&hash_type=type",
                hex::encode(&young_reference)
            ),
            format!(
                "/api/v1/scripts/charts/capacity-history?code_hash=0x{}&hash_type=type&",
                hex::encode(&young_reference)
            ),
            serde_json::json!({ "date": "2024-01-17", "value": "240" }),
        ),
    ] {
        let whole = get_ok(&app, &whole_uri).await;
        assert_eq!(whole["historyPeak"], peak, "{whole_uri}: {whole}");
        assert!(whole.get("totalPeak").is_none(), "{whole_uri}: {whole}");
        for query in [
            "days=1",
            "days=2",
            "days=3",
            "days=5",
            "days=10",
            "days=365",
            "from=2024-01-12",
            "from=2024-01-17",
        ] {
            let uri = format!("{ranged_base}{query}");
            let ranged = get_ok(&app, &uri).await;
            assert_eq!(
                ranged["historyPeak"], whole["historyPeak"],
                "{uri}: {ranged}"
            );
            assert!(ranged.get("totalPeak").is_none(), "{uri}: {ranged}");
        }
    }

    // at three days Old's window holds 1,200 on each of its days: the history's peak is a day
    // before it, never the window's first day
    let three = get_ok(&app, "/api/v1/scripts/Old/charts/capacity-history?days=3").await;
    assert_eq!(three["data"][0]["date"], "2024-01-17", "{three}");
    assert_eq!(three["data"][0]["values"]["capacity"], "1200", "{three}");
    assert_eq!(
        three["historyPeak"],
        serde_json::json!({ "date": "2024-01-10", "value": "1500" })
    );

    // a window ending before the last complete day: the history through its last day, the days
    // after it unread
    for (query, peak) in [
        (
            "to=2024-01-09",
            serde_json::json!({ "date": "2024-01-05", "value": "1000" }),
        ),
        (
            "from=2024-01-12&to=2024-01-14",
            serde_json::json!({ "date": "2024-01-10", "value": "1500" }),
        ),
        (
            "from=2024-01-16&to=2024-01-17",
            serde_json::json!({ "date": "2024-01-10", "value": "1500" }),
        ),
    ] {
        let uri = format!("/api/v1/scripts/Old/charts/capacity-history?{query}");
        let ranged = get_ok(&app, &uri).await;
        assert_eq!(ranged["historyPeak"], peak, "{uri}: {ranged}");
    }

    // a window wholly before the history has no day of it, nor a peak
    let before = get_ok(
        &app,
        "/api/v1/scripts/Young/charts/capacity-history?from=2024-01-01&to=2024-01-14",
    )
    .await;
    assert_eq!(before["data"], serde_json::json!([]), "{before}");
    assert_eq!(before["historyPeak"], serde_json::Value::Null, "{before}");
}

#[tokio::test]
async fn test_script_capacity_history_chart_aggregates_family_member_references() {
    // The family capacity chart must aggregate the SAME reference set the
    // usage counters are built from: every observed reference form resolving
    // to a family version — including members whose ScriptInfo label differs
    // from the family name (the USDI-inside-xUDT case).
    let store = test_store();

    let version_hash = vec![0x1c; 32];
    let r_main = vec![0x2a; 32];
    let r_alt = vec![0x2b; 32];
    seed_two_reference_script_family(
        &store,
        "xUDT",
        "family:xudt",
        &version_hash,
        &r_main,
        &r_alt,
        "USDI",
    );

    store
        .put_script_daily_delta(
            &r_main,
            1,
            true,
            20240115,
            &ScriptDailyDelta {
                owned_capacity_delta: 200,
                owned_knowledge_delta: 120,
            },
        )
        .unwrap();
    store
        .put_script_daily_delta(
            &r_alt,
            1,
            true,
            20240115,
            &ScriptDailyDelta {
                owned_capacity_delta: 100,
                owned_knowledge_delta: 60,
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        300,
        &CachedBlockHeader {
            hash: vec![0x03; 32],
            timestamp: 1_705_536_000_000,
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
            chain_time_ms: 1_705_536_000_000,
        },
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri("/api/v1/scripts/xUDT/charts/capacity-history")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();
    assert!(!data.is_empty(), "family chart must have history");
    assert_eq!(data[0]["date"], "2024-01-15");
    let last = data.last().unwrap();
    // Family counters: owned 300 / knowledge 180 -> used 180, unused 120.
    // The chart end state must equal the family/usage counters exactly.
    assert_eq!(last["values"]["occupiedCapacity"], "180");
    assert_eq!(last["values"]["freeCapacity"], "120");

    // Same-source lock: the usage endpoint totals must match the chart end state.
    let request = Request::builder()
        .uri("/api/v1/scripts/xUDT/usage")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let usage: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(usage["ownedCapacitySum"], "300");
    assert_eq!(usage["ownedKnowledgeSum"], "180");
}

#[tokio::test]
async fn test_script_capacity_chart_by_code_hash_with_kind_filter() {
    let store = test_store();
    let code_hash = vec![0x33; 32];
    let code_hash_hex = format!("0x{}", hex::encode(&code_hash));

    store
        .put_script_daily_delta(
            &code_hash,
            1,
            false,
            20240115,
            &ScriptDailyDelta {
                owned_capacity_delta: 100,
                owned_knowledge_delta: 40,
            },
        )
        .unwrap();
    store
        .put_script_daily_delta(
            &code_hash,
            1,
            true,
            20240115,
            &ScriptDailyDelta {
                owned_capacity_delta: 80,
                owned_knowledge_delta: 60,
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        100,
        &CachedBlockHeader {
            hash: vec![0x04; 32],
            timestamp: 1_705_363_200_000,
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
            chain_time_ms: 1_705_363_200_000,
        },
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!(
            "/api/v1/scripts/charts/capacity-history?code_hash={}&script_kind=lock",
            code_hash_hex
        ))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["values"]["occupiedCapacity"], "40");
    assert_eq!(data[0]["values"]["freeCapacity"], "60");
}

#[tokio::test]
async fn test_script_capacity_chart_by_code_hash_extends_to_latest_complete_ckb_day() {
    let store = test_store();
    let code_hash = vec![0x44; 32];
    let code_hash_hex = format!("0x{}", hex::encode(&code_hash));

    store
        .put_script_daily_delta(
            &code_hash,
            1,
            false,
            20240115,
            &ScriptDailyDelta {
                owned_capacity_delta: 100,
                owned_knowledge_delta: 40,
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        200,
        &CachedBlockHeader {
            hash: vec![0x01; 32],
            // Raw tip time regressed, while its canonical chain day advanced.
            timestamp: 1_705_449_600_000,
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
            chain_time_ms: 1_705_536_000_000,
        },
    );
    batch.commit().unwrap();

    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .uri(format!(
            "/api/v1/scripts/charts/capacity-history?code_hash={}&script_kind=lock",
            code_hash_hex
        ))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 3);
    assert_eq!(data[0]["date"], "2024-01-15");
    assert_eq!(data[0]["values"]["occupiedCapacity"], "40");
    assert_eq!(data[0]["values"]["freeCapacity"], "60");
    assert_eq!(data[1]["date"], "2024-01-16");
    assert_eq!(data[1]["values"]["occupiedCapacity"], "40");
    assert_eq!(data[1]["values"]["freeCapacity"], "60");
    assert_eq!(data[2]["date"], "2024-01-17");
    assert_eq!(data[2]["values"]["occupiedCapacity"], "40");
    assert_eq!(data[2]["values"]["freeCapacity"], "60");
}

#[tokio::test]
async fn test_scripts_list_reads_from_derived_store() {
    let core_store = test_store();
    let append_only_store = test_append_only_store();

    let family_id = "core-only-script";
    let mut core_batch = StoreBatch::new(core_store.as_ref());
    core_batch.put_script_family(
        family_id,
        &ScriptFamilyInfo {
            family_id: family_id.to_string(),
            name: "CoreOnlyScript".to_string(),
            versions_count: 1,
            ..Default::default()
        },
    );
    core_batch.put_script_family_by_name("CoreOnlyScript", family_id);
    core_batch.commit().unwrap();

    let config = test_config_with_append_only(core_store, append_only_store);
    let app = create_router(config).await;
    let request = Request::builder()
        .uri("/api/v1/scripts?limit=20")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["familyId"], family_id);
    assert_eq!(data[0]["name"], "CoreOnlyScript");
}

#[tokio::test]
async fn test_deprecated_script_labels_resolve_by_name_and_api_flag() {
    let store = test_store();
    run_label_import_bundled(store.as_ref(), "mainnet").unwrap();
    // the genesis default lock's Type ID bound to its binary, as the indexer records it
    observe_default_lock_deployment(store.as_ref());

    // The PW Lock binary's code cell on chain, and its Type ID bound to it, as
    // the indexer records them.
    let pw_lock = "0xbf43c3602455798c1a61a596e0d95278864c552fafe231c063b3fabf97a8febc";
    let pw_lock_data_hash = "0xd6a5a0edb152e88e8bbc702e164441cb3890fae35da672b408d28ca9a1bde3ee";
    let binary = hex::decode(&pw_lock_data_hash[2..]).unwrap();
    let code_cell_tx = vec![0xa7; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_cell(
        &code_cell_tx,
        0,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 32,
            udt_amount: None,
            data_hash: Some(binary.clone().try_into().unwrap()),
        },
        77,
    );
    batch.put_cell_by_data_hash(
        &binary,
        77,
        &code_cell_tx,
        0,
        ckbadger_store::CodeCellPlace {
            tx_index: 0,
            timestamp_ms: 0,
        },
    );
    seed_tx_at(&mut batch, &code_cell_tx, 77, 0);
    batch.commit().unwrap();
    seed_block_headers_at(&store, &[(77, 1_700_000_000_000)]);
    store
        .put_script_reference_to_version_direct(1, &hex::decode(&pw_lock[2..]).unwrap(), &binary)
        .unwrap();

    let app = create_router(test_config(store)).await;
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(format!(
            r#"{{"scripts":[{{"codeHash":"{pw_lock_data_hash}","hashType":"data"}},{{"codeHash":"{pw_lock}","hashType":"type"}},{{"codeHash":"{pw_lock}","hashType":"data"}}]}}"#
        )))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    // The original input (lane rd/api-lock-names, fix round, T MUST-1, the
    // lead's ruling): PW Lock's binary by its data hash runs PW Lock's code,
    // so it is named PW Lock, resolved, and it is not the reference the
    // registry registers (its Type ID): its hash type stands beside the name.
    let by_data = &json[&format!("{pw_lock_data_hash}:data")];
    assert_eq!(by_data["name"], "PW Lock", "{json}");
    assert_eq!(by_data["nameBy"], "data", "{json}");
    assert_eq!(by_data["deprecated"], true, "{json}");
    assert_eq!(by_data["resolutionState"], "resolved", "{json}");
    // its registered reference, the Type ID: named, nothing beside the name
    let by_type = &json[&format!("{pw_lock}:type")];
    assert_eq!(by_type["name"], "PW Lock", "{json}");
    assert!(by_type["nameBy"].is_null(), "{json}");
    assert_eq!(by_type["deprecated"], true, "{json}");
    // a Type ID hash by data names a cell whose data hashes to a type hash:
    // no code runs, no name, no answer
    assert!(json.get(format!("{pw_lock}:data")).is_none(), "{json}");

    let request = Request::builder()
        .uri("/api/v1/scripts/PW%20Lock")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(status, StatusCode::OK, "{json}");
    let items = json["versions"].as_array().unwrap();

    assert!(!items.is_empty());
    assert_eq!(json["name"], "PW Lock");
    assert_eq!(items[0]["name"], "PW Lock");
    assert_eq!(items[0]["deprecated"], true);
}

/// Registry 14, P1: PW Lock's mainnet build of block 20,961,351 (`0x48e13371…`, a maintenance
/// build) is a version of a deprecated script, so a PW Lock cell that runs it is named
/// deprecated. The namer reads the running version's flag: before the registry registered that
/// build, the version the Type ID lineage discovered carried `false`, and every PW Lock cell from
/// that block on was named not deprecated.
#[tokio::test]
async fn the_pw_lock_live_build_is_named_deprecated() {
    let store = test_store();
    run_label_import_bundled(store.as_ref(), "mainnet").unwrap();
    let pw_lock =
        hex::decode("bf43c3602455798c1a61a596e0d95278864c552fafe231c063b3fabf97a8febc").unwrap();
    let live =
        hex::decode("48e13371dada58b708d49334dc6418d7f371ded0b550e2c9c5e8aa0a45b63d84").unwrap();
    // The live code cell observed under PW Lock's Type ID, as the lineage records it: on the
    // version row label import left for the binary, else on the row the lineage discovers
    // (the registered family's identity, no flag of its own).
    let mut version =
        store
            .get_script_version(&live)
            .unwrap()
            .unwrap_or_else(|| ScriptVersionInfo {
                version_hash: live.clone(),
                name: Some("PW Lock".into()),
                family_id: Some("pw-lock".into()),
                canonical_reference_hash: Some(pw_lock.clone()),
                canonical_hash_type: Some(1),
                ..Default::default()
            });
    version
        .type_id_deployments
        .push((pw_lock.clone(), 20_961_351));
    store.put_script_version(&live, &version).unwrap();
    store
        .put_script_version_by_family_direct("pw-lock", &live)
        .unwrap();
    store
        .put_script_reference_to_version_direct(1, &pw_lock, &live)
        .unwrap();
    // Fix round, D1: an address under PW Lock, whose page's flag is the namer's alone (the lookup
    // ORs it with the version row's). The family row is as label import leaves it, before the
    // first block's rollup: its own flag is false, so only the running version's flag can say
    // deprecated.
    assert!(
        !store
            .get_script_family("pw-lock")
            .unwrap()
            .unwrap()
            .deprecated,
        "the family row's own flag is not the version's"
    );
    let args = vec![0x44; 20];
    let lock_hash = compute_script_hash(&pw_lock, 1, &args);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_lock_script(
        &lock_hash,
        &ckbadger_store::types::LockScriptEntry {
            code_hash: pw_lock.clone(),
            hash_type: 1,
            args,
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
            first_seen_block: 20_961_400,
            first_seen_tx_idx: 0,
            last_activity_block: 20_961_400,
            last_activity_tx_idx: 0,
        },
    );
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let (status, address) =
        get_json(&app, &format!("/addresses/0x{}", hex::encode(&lock_hash))).await;
    assert_eq!(status, StatusCode::OK, "{address}");
    assert_eq!(address["lockScriptInfo"]["name"], "PW Lock", "{address}");
    assert_eq!(
        address["lockScriptInfo"]["deprecated"], true,
        "the namer names the running version deprecated: {address}"
    );
    let pair = format!("0x{}", hex::encode(&pw_lock));
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(format!(
            r#"{{"scripts":[{{"codeHash":"{pair}","hashType":"type"}}]}}"#
        )))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let by_type = &json[&format!("{pair}:type")];
    assert_eq!(by_type["name"], "PW Lock", "{json}");
    assert_eq!(
        by_type["codeHash"],
        format!("0x{}", hex::encode(&live)),
        "{json}"
    );
    assert_eq!(by_type["deprecated"], true, "{json}");
    // last round, Q5: a resolved pair states its family, the fact every script link's redirect
    // stands on
    assert_eq!(by_type["resolutionState"], "resolved", "{json}");
    assert_eq!(by_type["familyId"], "pw-lock", "{json}");
}

#[tokio::test]
async fn test_lookup_scripts_accepts_tx_hash_parameter() {
    let store = test_store();
    let config = test_config(store);
    let app = create_router(config).await;

    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(
            r#"{"scripts":[],"txHash":"0x0000000000000000000000000000000000000000000000000000000000000000"}"#,
        ))
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

/// Two type-id deployments sharing one bytecode version (the RGB++ testnet
/// signet/testnet3 shape). Each lookup must serve the QUERIED reference's own
/// usage stats and its own deployment code cell — never the sibling
/// deployment's. Regression for the associated_code_hash single-slot redirect
/// that served the signet deployment's numbers for the testnet3 reference.
#[tokio::test]
async fn test_script_lookup_serves_queried_references_own_stats_for_shared_bytecode() {
    let store = test_store();

    // Shared bytecode version (data hash of the code cells).
    let version_hash = [0x7e; 32];
    // Two independent type-id deployments of the same binary.
    // Each deployment's reference is the derived hash of its code cell's own
    // type script (same code, distinct args).
    let ref_signet = compute_script_hash(&[0x33; 32], 1, &[0xd0]);
    let ref_testnet3 = compute_script_hash(&[0x33; 32], 1, &[0x61]);
    let signet_code_cell_tx = vec![0xaa; 32];
    let testnet3_code_cell_tx = vec![0xbb; 32];

    // The shared version row. Re-pinned (lane I6B): it held a name and a
    // description with no family, a state no writer makes (a version's words
    // are its family's, `utils::version_words`, which refuses it); the pairs'
    // names asserted below are their label rows'.
    store
        .put_script_version(
            &version_hash,
            &ScriptVersionInfo {
                version_hash: version_hash.to_vec(),
                canonical_reference_hash: Some(ref_signet.clone()),
                canonical_hash_type: Some(1),
                ..Default::default()
            },
        )
        .unwrap();

    // Both references resolve to the shared version.
    store
        .put_script_reference_to_version_direct(1, &ref_signet, &version_hash)
        .unwrap();
    store
        .put_script_reference_to_version_direct(1, &ref_testnet3, &version_hash)
        .unwrap();

    // Per-reference usage truth (audit numbers from the live testnet capture).
    store
        .put_script_info_direct(
            &ref_signet,
            1,
            &ckbadger_store::ScriptInfo {
                name: "RGB++".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_reference_info_direct(
            1,
            &ref_signet,
            &ckbadger_store::ScriptReferenceInfo {
                reference_hash: ref_signet.to_vec(),
                hash_type: 1,
                lock_cells_count: 1337,
                lock_live_cells_count: 680,
                lock_capacity_sum: 20_000_000_000_000,
                lock_owned_capacity_sum: 17_587_097_961_011,
                lock_used_capacity_sum: 12_000_000_000_000,
                lock_owned_knowledge_sum: 11_771_100_000_000,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_info_direct(
            &ref_testnet3,
            1,
            &ckbadger_store::ScriptInfo {
                name: "RGB++".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_reference_info_direct(
            1,
            &ref_testnet3,
            &ckbadger_store::ScriptReferenceInfo {
                reference_hash: ref_testnet3.to_vec(),
                hash_type: 1,
                lock_cells_count: 21009,
                lock_live_cells_count: 12486,
                lock_capacity_sum: 480_000_000_000_000,
                lock_owned_capacity_sum: 475_592_296_325_729,
                lock_used_capacity_sum: 280_000_000_000_000,
                lock_owned_knowledge_sum: 279_292_400_000_000,
                ..Default::default()
            },
        )
        .unwrap();

    // Each deployment's own code cell carries the same bytecode.
    let mut batch = StoreBatch::new(store.as_ref());
    for (tx_hash, type_hash, type_args, block) in [
        (&signet_code_cell_tx, &ref_signet, 0xd0u8, 100i64),
        (&testnet3_code_cell_tx, &ref_testnet3, 0x61u8, 200i64),
    ] {
        batch.put_cell(
            tx_hash,
            0,
            &LiveCellInfo {
                capacity: 100_00000000,
                lock_code_hash: [0x22; 32],
                lock_hash_type: 1,
                lock_args: vec![],
                type_code_hash: Some([0x33; 32]),
                type_hash_type: Some(1),
                type_args: Some(vec![type_args]),
                data_size: 64,
                udt_amount: None,
                data_hash: Some(version_hash),
            },
            block,
        );
        batch.put_cell_by_type(type_hash, block, tx_hash, 0);
        batch.put_cell_by_data_hash(
            &version_hash,
            block,
            tx_hash,
            0,
            ckbadger_store::CodeCellPlace {
                tx_index: 0,
                timestamp_ms: 0,
            },
        );
        batch.put_live_code_cell(type_hash, tx_hash, 0, &generic_code_cell_row(&version_hash));
    }
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let ref_signet_hex = format!("0x{}", hex::encode(&ref_signet));
    let ref_testnet3_hex = format!("0x{}", hex::encode(&ref_testnet3));

    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(format!(
            r#"{{"scripts":[{{"codeHash":"{}","hashType":"type"}},{{"codeHash":"{}","hashType":"type"}}]}}"#,
            ref_signet_hex, ref_testnet3_hex
        )))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    // The testnet3 reference serves ITS OWN stats and ITS OWN code cell.
    assert_eq!(json[&format!("{ref_testnet3_hex}:type")]["name"], "RGB++");
    assert_eq!(
        json[&format!("{ref_testnet3_hex}:type")]["liveCellsCount"],
        12486
    );
    assert_eq!(
        json[&format!("{ref_testnet3_hex}:type")]["ownedCapacitySum"],
        "475592296325729"
    );
    assert_eq!(
        json[&format!("{ref_testnet3_hex}:type")]["ownedKnowledgeSum"],
        "279292400000000"
    );
    assert_eq!(
        json[&format!("{ref_testnet3_hex}:type")]["codeCellTxHash"],
        format!("0x{}", hex::encode(&testnet3_code_cell_tx))
    );
    assert_eq!(
        json[&format!("{ref_testnet3_hex}:type")]["codeCellsTotal"],
        1
    );
    assert_eq!(
        json[&format!("{ref_testnet3_hex}:type")]["codeCellsLiveCount"],
        1
    );

    // The signet reference likewise serves only its own deployment.
    assert_eq!(
        json[&format!("{ref_signet_hex}:type")]["liveCellsCount"],
        680
    );
    assert_eq!(
        json[&format!("{ref_signet_hex}:type")]["ownedCapacitySum"],
        "17587097961011"
    );
    assert_eq!(
        json[&format!("{ref_signet_hex}:type")]["ownedKnowledgeSum"],
        "11771100000000"
    );
    assert_eq!(
        json[&format!("{ref_signet_hex}:type")]["codeCellTxHash"],
        format!("0x{}", hex::encode(&signet_code_cell_tx))
    );
    assert_eq!(json[&format!("{ref_signet_hex}:type")]["codeCellsTotal"], 1);
}

/// An ambiguous type reference (two live bytecode versions) still describes
/// the queried reference itself: a deprecated flag recorded for the reference
/// must surface instead of a hardcoded `false`.
#[tokio::test]
async fn test_script_lookup_ambiguous_reference_reports_reference_deprecated() {
    let store = test_store();

    // The type reference is the derived hash of the code cell's own type script.
    let reference_hash = compute_script_hash(&[0x33; 32], 1, &[]);
    let version_a = vec![0x67; 32];
    let version_b = vec![0x68; 32];

    store
        .put_script_info_direct(
            &reference_hash,
            1,
            &ckbadger_store::ScriptInfo {
                name: "Old Deprecated Lock".to_string(),
                deprecated: true,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_reference_info_direct(
            1,
            &reference_hash,
            &ckbadger_store::ScriptReferenceInfo {
                reference_hash: reference_hash.to_vec(),
                hash_type: 1,
                lock_cells_count: 5,
                lock_live_cells_count: 2,
                lock_capacity_sum: 1_000,
                lock_owned_capacity_sum: 500,
                lock_used_capacity_sum: 800,
                lock_owned_knowledge_sum: 400,
                ..Default::default()
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    for (tx_hash, data_hash, block) in [
        (vec![0xa1; 32], &version_a, 10i64),
        (vec![0xa2; 32], &version_b, 11i64),
    ] {
        batch.put_cell(
            &tx_hash,
            0,
            &LiveCellInfo {
                capacity: 100_00000000,
                lock_code_hash: [0x22; 32],
                lock_hash_type: 1,
                lock_args: vec![],
                type_code_hash: Some([0x33; 32]),
                type_hash_type: Some(1),
                type_args: Some(vec![]),
                data_size: 64,
                udt_amount: None,
                data_hash: Some(data_hash.clone().try_into().unwrap()),
            },
            block,
        );
        batch.put_cell_by_type(&reference_hash, block, &tx_hash, 0);
        batch.put_cell_by_data_hash(
            data_hash,
            block,
            &tx_hash,
            0,
            ckbadger_store::CodeCellPlace {
                tx_index: 0,
                timestamp_ms: 0,
            },
        );
        batch.put_live_code_cell(
            &reference_hash,
            &tx_hash,
            0,
            &generic_code_cell_row(data_hash),
        );
    }
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let reference_hash_hex = format!("0x{}", hex::encode(&reference_hash));

    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(format!(
            r#"{{"scripts":[{{"codeHash":"{}","hashType":"type"}}]}}"#,
            reference_hash_hex
        )))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(
        json[&format!("{reference_hash_hex}:type")]["resolutionState"],
        "ambiguous"
    );
    assert_eq!(
        json[&format!("{reference_hash_hex}:type")]["name"],
        "Old Deprecated Lock"
    );
    assert_eq!(
        json[&format!("{reference_hash_hex}:type")]["deprecated"], true,
        "the queried reference is marked deprecated in the store; the ambiguous fallback record must not hardcode false"
    );
    assert_eq!(
        json[&format!("{reference_hash_hex}:type")]["ambiguity"]["versionHashes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

/// `POST /scripts/lookup` for each code hash by `type`, the form these
/// fixtures' references take.
async fn post_script_lookup(app: axum::Router, code_hashes: &[&str]) -> serde_json::Value {
    let scripts: Vec<serde_json::Value> = code_hashes
        .iter()
        .map(|code_hash| serde_json::json!({ "codeHash": code_hash, "hashType": "type" }))
        .collect();
    let body = serde_json::json!({ "scripts": scripts }).to_string();
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

/// The lookup carries the queried reference's own label description, so the
/// cell page can explain a protocol lock (e.g. the Cells Account Lock's empty
/// args) without a second request. A reference without one answers `null`,
/// present in the response, not an absent key.
#[tokio::test]
async fn test_script_lookup_serves_the_references_description() {
    let store = test_store();

    let version_hash = [0x7a; 32];
    // Each reference is the derived hash of its code cell's own type script
    // (same code, distinct args).
    let described = compute_script_hash(&[0x33; 32], 1, &[0x7b]);
    let undescribed = compute_script_hash(&[0x33; 32], 1, &[0x7c]);
    const DESCRIPTION: &str = "Lock a .cell name sits under. Always-success by design: \
        authority is decided by the Cells Account type script from the owner and manager \
        hashes in the cell.";

    store
        .put_script_version(
            &version_hash,
            // Re-pinned (lane I6B): the row held a name with no family, a
            // state no writer makes; the name and description asserted below
            // are the references' label rows'.
            &ScriptVersionInfo {
                version_hash: version_hash.to_vec(),
                canonical_reference_hash: Some(described.clone()),
                canonical_hash_type: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
    for reference in [&described, &undescribed] {
        store
            .put_script_reference_to_version_direct(1, reference, &version_hash)
            .unwrap();
    }
    store
        .put_script_info_direct(
            &described,
            1,
            &ckbadger_store::ScriptInfo {
                name: "Cells Account Lock".to_string(),
                description: Some(DESCRIPTION.to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_info_direct(
            &undescribed,
            1,
            &ckbadger_store::ScriptInfo {
                name: "Cells Account Lock".to_string(),
                description: None,
                ..Default::default()
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    for (tx_hash, type_hash, type_args, block) in [
        (vec![0xb1; 32], &described, 0x7bu8, 100i64),
        (vec![0xb2; 32], &undescribed, 0x7cu8, 200i64),
    ] {
        batch.put_cell(
            &tx_hash,
            0,
            &LiveCellInfo {
                capacity: 100_00000000,
                lock_code_hash: [0x22; 32],
                lock_hash_type: 1,
                lock_args: vec![],
                type_code_hash: Some([0x33; 32]),
                type_hash_type: Some(1),
                type_args: Some(vec![type_args]),
                data_size: 64,
                udt_amount: None,
                data_hash: Some(version_hash),
            },
            block,
        );
        batch.put_cell_by_type(type_hash, block, &tx_hash, 0);
        batch.put_cell_by_data_hash(
            &version_hash,
            block,
            &tx_hash,
            0,
            ckbadger_store::CodeCellPlace {
                tx_index: 0,
                timestamp_ms: 0,
            },
        );
        batch.put_live_code_cell(
            type_hash,
            &tx_hash,
            0,
            &generic_code_cell_row(&version_hash),
        );
    }
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let described_hex = format!("0x{}", hex::encode(&described));
    let undescribed_hex = format!("0x{}", hex::encode(&undescribed));
    let json = post_script_lookup(app, &[&described_hex, &undescribed_hex]).await;

    assert_eq!(
        json[&format!("{described_hex}:type")]["resolutionState"],
        "resolved"
    );
    assert_eq!(
        json[&format!("{described_hex}:type")]["description"],
        DESCRIPTION
    );
    let undescribed_entry = json[&format!("{undescribed_hex}:type")]
        .as_object()
        .unwrap_or_else(|| panic!("lookup entry missing: {json}"));
    assert_eq!(
        undescribed_entry.get("description"),
        Some(&serde_json::Value::Null),
        "a reference without a description answers null: {json}"
    );
}

/// The ambiguous branch describes the queried reference too.
#[tokio::test]
async fn test_script_lookup_ambiguous_reference_serves_reference_description() {
    let store = test_store();

    // The type reference is the derived hash of the code cell's own type script.
    let reference_hash = compute_script_hash(&[0x33; 32], 1, &[]);
    let version_a = vec![0x6b; 32];
    let version_b = vec![0x6c; 32];

    store
        .put_script_info_direct(
            &reference_hash,
            1,
            &ckbadger_store::ScriptInfo {
                name: "Described Lock".to_string(),
                description: Some("What this lock decides.".to_string()),
                ..Default::default()
            },
        )
        .unwrap();

    let mut batch = StoreBatch::new(store.as_ref());
    for (tx_hash, data_hash, block) in [
        (vec![0xc1; 32], &version_a, 10i64),
        (vec![0xc2; 32], &version_b, 11i64),
    ] {
        batch.put_cell(
            &tx_hash,
            0,
            &LiveCellInfo {
                capacity: 100_00000000,
                lock_code_hash: [0x22; 32],
                lock_hash_type: 1,
                lock_args: vec![],
                type_code_hash: Some([0x33; 32]),
                type_hash_type: Some(1),
                type_args: Some(vec![]),
                data_size: 64,
                udt_amount: None,
                data_hash: Some(data_hash.clone().try_into().unwrap()),
            },
            block,
        );
        batch.put_cell_by_type(&reference_hash, block, &tx_hash, 0);
        batch.put_cell_by_data_hash(
            data_hash,
            block,
            &tx_hash,
            0,
            ckbadger_store::CodeCellPlace {
                tx_index: 0,
                timestamp_ms: 0,
            },
        );
        batch.put_live_code_cell(
            &reference_hash,
            &tx_hash,
            0,
            &generic_code_cell_row(data_hash),
        );
    }
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let reference_hash_hex = format!("0x{}", hex::encode(&reference_hash));
    let json = post_script_lookup(app, &[&reference_hash_hex]).await;

    assert_eq!(
        json[&format!("{reference_hash_hex}:type")]["resolutionState"],
        "ambiguous"
    );
    assert_eq!(
        json[&format!("{reference_hash_hex}:type")]["description"],
        "What this lock decides."
    );
}

/// Lane rd/api-lock-names, fix round ruling 2 (L S2, T SHOULD-1): the xUDT
/// binary, registered by `data1`, run by `data2` (VM2) is the same code: it
/// is named xUDT with its hash type beside the name; by `data1` it is the
/// registered reference and nothing stands beside the name. The bundled
/// registry alone, no chain.
#[tokio::test]
async fn by_pair_xudt_binary_by_data2_is_xudt_by_another_reference() {
    let store = test_store();
    run_label_import_bundled(store.as_ref(), "mainnet").unwrap();
    let app = create_router(test_config(store)).await;
    let xudt = "0x50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95";
    let (status, json) =
        post_script_lookup_pairs(&app, &[(xudt, "data1"), (xudt, "data2"), (xudt, "type")]).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json[&format!("{xudt}:data1")]["name"], "xUDT", "{json}");
    assert!(json[&format!("{xudt}:data1")]["nameBy"].is_null(), "{json}");
    assert_eq!(json[&format!("{xudt}:data2")]["name"], "xUDT", "{json}");
    assert_eq!(json[&format!("{xudt}:data2")]["nameBy"], "data2", "{json}");
    // its data hash by type is no type script's hash: nothing runs, no answer
    assert!(json.get(format!("{xudt}:type")).is_none(), "{json}");
}

/// Lane I6 (wave C's board, ask 3; the owner's ruling): the registry writes `sUDT`, `m-NFT`,
/// `m-NFT Class` and `m-NFT Issuer`. A family page answers its registry name and no other, so the
/// old addresses (`/scripts/Simple UDT`, `/scripts/M-NFT…`) answer not found. The bundled
/// registry alone, no chain.
#[tokio::test]
async fn the_four_renamed_families_answer_their_registry_names_and_not_the_old_ones() {
    let store = test_store();
    let result = run_label_import_bundled(store.as_ref(), "mainnet").unwrap();
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let app = create_router(test_config(store)).await;
    let get = |path: String| {
        let app = app.clone();
        async move {
            app.oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap()
        }
    };
    for (path, name, family) in [
        ("sUDT", "sUDT", "simple-udt"),
        ("m-NFT", "m-NFT", "m-nft"),
        ("m-NFT%20Class", "m-NFT Class", "m-nft-class"),
        ("m-NFT%20Issuer", "m-NFT Issuer", "m-nft-issuer"),
    ] {
        let response = get(format!("/api/v1/scripts/{path}")).await;
        assert_eq!(response.status(), StatusCode::OK, "/scripts/{path}");
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["name"], name, "{json}");
        assert_eq!(json["familyId"], family, "{json}");
    }
    for old in ["Simple%20UDT", "M-NFT", "M-NFT%20Class", "M-NFT%20Issuer"] {
        let response = get(format!("/api/v1/scripts/{old}")).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "/scripts/{old}");
    }
}

#[tokio::test]
async fn test_bundled_mainnet_usdi_deployment_belongs_to_xudt_family() {
    let store = test_store();
    let result = run_label_import_bundled(store.as_ref(), "mainnet").unwrap();
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let reference =
        hex::decode("bfa35a9c38a676682b65ade8f02be164d48632281477e36f8dc2f41f79e56bfc").unwrap();
    let binary =
        hex::decode("50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95").unwrap();
    // a version's pair has no label row (lane rd/api-lock-names, fix round
    // ruling 2): it is named by the code it runs, the family below
    assert_eq!(store.get_script_info(&reference, 1).unwrap(), None);
    let version = store.get_script_version(&binary).unwrap().unwrap();
    assert_eq!(version.family_id.as_deref(), Some("xudt"));
    assert_eq!(version.canonical_reference_hash, Some(binary.clone()));
    assert_eq!(version.canonical_hash_type, Some(2));
    assert_eq!(
        version.registered_references,
        vec![(binary, 2), (reference, 1)]
    );
    assert!(store.get_script_family("usdi-asset").unwrap().is_none());
    let app = create_router(test_config(store)).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/scripts/USDI%20Asset")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_unregistered_type_id_copy_changes_current_family_without_permanent_membership() {
    let store = test_store();
    seed_block_headers_at(
        &store,
        &(0..=12)
            .map(|number| {
                let timestamp = if number == 12 {
                    utc_ms("2024-01-17T02:00:00Z")
                } else {
                    utc_ms("2024-01-15T02:00:00Z") + number * 1000
                };
                (number, timestamp)
            })
            .collect::<Vec<_>>(),
    );
    set_script_fixture_block_tx_count(&store, 10, 2);
    set_script_fixture_block_tx_count(&store, 11, 2);
    // The type-id reference is the derived hash of the code cells' TYPE_ID script.
    let reference = compute_script_hash(&ckbadger_store::keys::TYPE_ID_CODE_HASH, 1, &[0x13; 32]);
    let binaries = [vec![0x41; 32], vec![0x51; 32]];
    let anchors = [vec![0x61; 32], vec![0x71; 32]];
    let families = ["First", "Second"];
    store
        .put_script_reference_info_direct(
            1,
            &reference,
            &ScriptReferenceInfo {
                reference_hash: reference.clone(),
                hash_type: 1,
                lock_live_cells_count: 6,
                lock_cells_count: 8,
                lock_capacity_sum: 1000,
                lock_used_capacity_sum: 600,
                lock_owned_capacity_sum: 800,
                lock_owned_knowledge_sum: 500,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_daily_delta(
            &reference,
            1,
            false,
            20240115,
            &ScriptDailyDelta {
                owned_capacity_delta: 800,
                owned_knowledge_delta: 500,
            },
        )
        .unwrap();
    for active in [Some(0), Some(1), None] {
        if let Some(index) = active {
            store
                .put_script_reference_to_version_direct(1, &reference, &binaries[index])
                .unwrap();
        } else {
            store
                .delete_script_reference_to_version_direct(1, &reference)
                .unwrap();
        }
        let mut batch = StoreBatch::new(store.as_ref());
        if active != Some(0) {
            let previous = if active == Some(1) { 0 } else { 1 };
            let previous_tx = vec![0x81 + previous as u8; 32];
            let consuming_tx = vec![0x91 + previous as u8; 32];
            // Consumed as the live writer consumes: marker and cell_by_type
            // row together.
            batch.delete_cell(&previous_tx, 0);
            batch.delete_cell_by_type(&reference, 10 + previous as i64, &previous_tx, 0);
            batch.delete_live_code_cell(&reference, &previous_tx, 0);
            // Consumed by `consuming_tx`, indexed at (11 + previous, 0) below.
            batch.put_consumed_cell_meta(
                &previous_tx,
                0,
                10 + previous as i64,
                11 + previous as i64,
                0,
            );
            put_canonical_script_tx(&mut batch, &consuming_tx, 11 + previous as i64, 0, 1);
        }
        if let Some(index) = active {
            let tx = vec![0x81 + index as u8; 32];
            batch.put_cell(
                &tx,
                0,
                &LiveCellInfo {
                    capacity: 100_00000000,
                    lock_code_hash: [0x12; 32],
                    lock_hash_type: 1,
                    lock_args: vec![],
                    type_code_hash: Some(ckbadger_store::keys::TYPE_ID_CODE_HASH),
                    type_hash_type: Some(1),
                    type_args: Some(vec![0x13; 32]),
                    data_size: 32,
                    data_hash: Some(binaries[index].clone().try_into().unwrap()),
                    udt_amount: None,
                },
                10 + index as i64,
            );
            batch.put_cell_by_type(&reference, 10 + index as i64, &tx, 0);
            batch.put_cell_by_data_hash(
                &binaries[index],
                10 + index as i64,
                &tx,
                0,
                code_cell_place(
                    1,
                    utc_ms("2024-01-15T02:00:00Z") + (10 + index as i64) * 1000,
                ),
            );
            batch.put_live_code_cell(
                &reference,
                &tx,
                0,
                &code_cell_row(&binaries[index], true, &[0x12; 32], 1, &[]),
            );
            put_canonical_script_tx(&mut batch, &tx, 10 + index as i64, 1, 1);
        }
        for (index, family) in families.iter().enumerate() {
            let owns = active == Some(index);
            batch.put_script_family(
                family,
                &ScriptFamilyInfo {
                    family_id: family.to_string(),
                    name: family.to_string(),
                    versions_count: 1,
                    live_cells_count: if owns { 6 } else { 0 },
                    cells_count: if owns { 8 } else { 0 },
                    lock_cells_count: if owns { 8 } else { 0 },
                    owned_capacity_sum: if owns { 800 } else { 0 },
                    owned_knowledge_sum: if owns { 500 } else { 0 },
                    ..Default::default()
                },
            );
            batch.put_script_family_by_name(family, family);
            batch.put_script_version_by_family(family, &binaries[index]);
            batch.put_script_version(
                &binaries[index],
                &ScriptVersionInfo {
                    version_hash: binaries[index].clone(),
                    family_id: Some(family.to_string()),
                    name: Some(family.to_string()),
                    canonical_reference_hash: Some(anchors[index].clone()),
                    canonical_hash_type: Some(1),
                    registered_references: vec![(anchors[index].clone(), 1)],
                    // The copy is a real TypeID deployment, but not a registered family anchor.
                    type_id_deployments: vec![(reference.clone(), 10 + index as i64)],
                    lock_live_cells_count: if owns { 6 } else { 0 },
                    lock_cells_count: if owns { 8 } else { 0 },
                    lock_capacity_sum: if owns { 1000 } else { 0 },
                    lock_used_capacity_sum: if owns { 600 } else { 0 },
                    lock_owned_capacity_sum: if owns { 800 } else { 0 },
                    lock_owned_knowledge_sum: if owns { 500 } else { 0 },
                    ..Default::default()
                },
            );
        }
        batch.commit().unwrap();
        let app = create_router(test_config(store.clone())).await;
        for (index, family) in families.iter().enumerate() {
            let owns = active == Some(index);
            for suffix in [
                "",
                "/usage",
                "/charts/capacity-history?from=2024-01-15&to=2024-01-15",
            ] {
                let uri = format!("/api/v1/scripts/{family}{suffix}");
                let response = app
                    .clone()
                    .oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap())
                    .await
                    .unwrap();
                let status = response.status();
                let bytes = response.into_body().collect().await.unwrap().to_bytes();
                assert_eq!(
                    status,
                    StatusCode::OK,
                    "{uri}: {}",
                    String::from_utf8_lossy(&bytes)
                );
                let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                if suffix.starts_with("/charts") {
                    if owns {
                        // re-pinned on purpose (lane p-assets): `capacity` beside the parts
                        assert_eq!(
                            json["data"][0]["values"],
                            serde_json::json!({"occupiedCapacity":"500","freeCapacity":"300","capacity":"800"})
                        );
                    } else {
                        assert_eq!(json["data"], serde_json::json!([]));
                    }
                } else {
                    assert_eq!(json["liveCellsCount"], if owns { 6 } else { 0 });
                    assert_eq!(json["ownedCapacitySum"], if owns { "800" } else { "0" });
                    if suffix.is_empty() {
                        let refs = json["versions"][0]["references"].as_array().unwrap();
                        assert_eq!(refs.len(), usize::from(owns));
                        if owns {
                            assert_eq!(
                                refs[0]["referenceHash"],
                                format!("0x{}", hex::encode(&reference))
                            );
                        }
                    }
                }
            }
        }
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/charts/most-utilized-scripts")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            status,
            StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&bytes)
        );
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["capacityShare"]["data"].as_array().unwrap().len(), 2);
        assert_eq!(json["capacityShare"]["data"][0]["date"], "2024-01-15");
        assert_eq!(json["capacityShare"]["data"][1]["date"], "2024-01-16");
        for (chart, expected) in [("capacityShare", 800), ("usedShare", 500)] {
            // the series' values (re-pinned for the D1 hand-back: a point also states the day's
            // `total`, the whole the page divides by, which is not a series)
            let values = &json[chart]["data"][0]["values"];
            let total: i128 = json[chart]["series"]
                .as_array()
                .unwrap()
                .iter()
                .map(|series| {
                    values[series["key"].as_str().unwrap()]
                        .as_str()
                        .unwrap()
                        .parse::<i128>()
                        .unwrap()
                })
                .sum();
            assert_eq!(
                total, expected,
                "retirement must preserve loose reference history: {json}"
            );
            assert_eq!(values["total"], expected.to_string(), "{json}");
        }
        let series = json["capacityShare"]["series"].as_array().unwrap();
        for (index, family) in families.iter().enumerate() {
            assert_eq!(
                series.iter().filter(|row| row["label"] == *family).count(),
                usize::from(active == Some(index)),
                "{json}"
            );
        }
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/scripts/code-cells?code_hash=0x{}&hash_type=type",
                        hex::encode(&reference)
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            json["resolvedVersionHash"],
            serde_json::json!(active.map(|index| format!("0x{}", hex::encode(&binaries[index]))))
        );
    }
}

#[tokio::test]
async fn test_script_versions_order_same_block_by_canonical_tx_index() {
    let store = test_store();
    seed_block_headers_at(&store, &[(10, 1_704_153_601_000)]);
    set_script_fixture_block_tx_count(&store, 10, 2);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        "same-block-order",
        &ScriptFamilyInfo {
            family_id: "same-block-order".to_string(),
            name: "Same Block Order".to_string(),
            versions_count: 2,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("Same Block Order", "same-block-order");
    for (hash_byte, tx_byte, tx_index) in [(0xf1u8, 0x31u8, 0i32), (0x11, 0x32, 1)] {
        let version = [hash_byte; 32];
        let tx = vec![tx_byte; 32];
        batch.put_script_version_by_family("same-block-order", &version);
        batch.put_script_version(
            &version,
            &ScriptVersionInfo {
                version_hash: version.to_vec(),
                family_id: Some("same-block-order".to_string()),
                registered_references: vec![(version.to_vec(), 0)],
                canonical_reference_hash: Some(version.to_vec()),
                canonical_hash_type: Some(0),
                ..Default::default()
            },
        );
        batch.put_script_reference_info(
            0,
            &version,
            &ScriptReferenceInfo {
                reference_hash: version.to_vec(),
                hash_type: 0,
                ..Default::default()
            },
        );
        batch.put_script_reference_to_version(0, &version, &version);
        batch.put_cell(
            &tx,
            0,
            &LiveCellInfo {
                capacity: 100_00000000,
                lock_code_hash: [0x22; 32],
                lock_hash_type: 1,
                lock_args: vec![],
                type_code_hash: None,
                type_hash_type: None,
                type_args: None,
                data_size: 32,
                udt_amount: None,
                data_hash: Some(version),
            },
            10,
        );
        batch.put_cell_by_data_hash(
            &version,
            10,
            &tx,
            0,
            code_cell_place(tx_index as u32, 1_704_153_601_000),
        );
        put_canonical_script_tx(&mut batch, &tx, 10, tx_index, 1);
    }
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/scripts/Same%20Block%20Order")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let detail: serde_json::Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(
        detail["versions"][0]["versionHash"],
        format!("0x{}", hex::encode(vec![0x11; 32]))
    );
    assert_eq!(detail["versions"][0]["firstDeployedTxIndex"], 1);
    assert_eq!(detail["history"][0]["txIndex"], 0);
    assert_eq!(detail["history"][1]["txIndex"], 1);
}

async fn chronology_error_body_with_index(
    creation_location: Option<(i64, i32)>,
    consumption_location: Option<(i64, i32)>,
    consumed_at_block: i64,
    creation_indexed: bool,
    outputs_count: i16,
) -> (StatusCode, String) {
    let store = test_store();
    seed_block_headers_at(&store, &[(10, 1_704_153_601_000), (11, 1_704_153_602_000)]);
    set_script_fixture_block_tx_count(&store, 10, 2);
    let version = [0x71; 32];
    let tx = vec![0x72; 32];
    let consumer = vec![0x73; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        "chronology-error",
        &ScriptFamilyInfo {
            family_id: "chronology-error".to_string(),
            name: "Chronology Error".to_string(),
            versions_count: 1,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("Chronology Error", "chronology-error");
    batch.put_script_version_by_family("chronology-error", &version);
    batch.put_script_version(
        &version,
        &ScriptVersionInfo {
            version_hash: version.to_vec(),
            family_id: Some("chronology-error".to_string()),
            registered_references: vec![(version.to_vec(), 0)],
            canonical_reference_hash: Some(version.to_vec()),
            canonical_hash_type: Some(0),
            ..Default::default()
        },
    );
    batch.put_script_reference_info(
        0,
        &version,
        &ScriptReferenceInfo {
            reference_hash: version.to_vec(),
            hash_type: 0,
            ..Default::default()
        },
    );
    batch.put_script_reference_to_version(0, &version, &version);
    // Consumed at `consumption_location` (indexed below when given); without
    // one the consumed marker points at a position with no transaction.
    batch.put_consumed_cell(
        &tx,
        0,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            data_size: 32,
            udt_amount: None,
            data_hash: Some(version),
        },
        10,
        consumed_at_block,
        consumption_location.map_or(0, |(_, index)| index),
    );
    batch.put_cell_by_data_hash(
        &version,
        10,
        &tx,
        0,
        // the creation's place as the indexer files it: the transaction's
        // index (its location, when the fixture gives one)
        code_cell_place(
            creation_location.map_or(0, |(_, index)| u32::try_from(index).unwrap()),
            0,
        ),
    );
    if let Some((block, index)) = creation_location {
        if creation_indexed {
            put_canonical_script_tx(&mut batch, &tx, block, index, outputs_count);
        } else {
            batch.put_tx_hash_map(&tx, block, index);
        }
    }
    if let Some((block, index)) = consumption_location {
        put_canonical_script_tx(&mut batch, &consumer, block, index, 1);
    }
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/scripts/Chronology%20Error")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = String::from_utf8(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    (status, body)
}

async fn chronology_error_body(
    creation_location: Option<(i64, i32)>,
    consumption_location: Option<(i64, i32)>,
    consumed_at_block: i64,
) -> (StatusCode, String) {
    chronology_error_body_with_index(
        creation_location,
        consumption_location,
        consumed_at_block,
        true,
        1,
    )
    .await
}

/// The history refuses a consumption with no canonical location. A creation
/// with none is answered (lane "scripts list", round 2, item 6): its
/// transaction index is its code index row's, the one source of a code
/// cell's creation place (S44 holds the row to its block at the node; this
/// test pinned the request-time refusal it replaces).
#[tokio::test]
async fn test_script_history_requires_a_canonical_consumption_location_not_a_creation_one() {
    let (status, body) = chronology_error_body(None, Some((11, 0)), 11).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let detail: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(detail["history"][0]["event"], "deployed", "{body}");
    assert_eq!(detail["history"][0]["txIndex"], 0, "{body}");
    let (status, body) = chronology_error_body(Some((10, 0)), None, 11).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    // The consumed marker names its consumer by position; with no
    // transaction there, the position does not resolve.
    assert!(
        body.contains("consumed_cells points at block=11, tx_idx=0, which has no tx_index row"),
        "{body}"
    );
}

#[tokio::test]
async fn test_script_history_rejects_consumer_not_after_creator() {
    let (status, body) = chronology_error_body(Some((10, 1)), Some((10, 0)), 10).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(body.contains("does not follow creation"), "{body}");
}

/// A creation whose transaction has no `tx_index` row, or whose output lies
/// beyond the transaction's outputs, is no longer refused at the request
/// (lane "scripts list", round 2, item 6): the history's creation index is
/// the code index row's, and the row against the chain's block is S44's
/// (`code_index_values_match_chain`). This test pinned those request-time
/// refusals ("tx_hash_map points to missing tx_index", "output 0 is outside
/// canonical output count 0"); it now pins that the page answers with the
/// row's index.
#[tokio::test]
async fn test_script_history_answers_a_creation_without_its_tx_index_row_or_output_bound() {
    for (creation_indexed, outputs_count) in [(false, 1), (true, 0)] {
        let (status, body) = chronology_error_body_with_index(
            Some((10, 0)),
            Some((11, 0)),
            11,
            creation_indexed,
            outputs_count,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let detail: serde_json::Value = serde_json::from_str(&body).unwrap();
        let events: Vec<(&str, i64)> = detail["history"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| {
                (
                    event["event"].as_str().unwrap(),
                    event["txIndex"].as_i64().unwrap(),
                )
            })
            .collect();
        assert_eq!(events, [("deployed", 0), ("consumed", 0)], "{body}");
    }
}

#[tokio::test]
async fn test_native_type_id_rejects_persisted_binding_conflicting_with_live_code() {
    let store = test_store();
    // The type-id reference is the derived hash of the code cell's TYPE_ID script.
    let reference = compute_script_hash(&ckbadger_store::keys::TYPE_ID_CODE_HASH, 1, &[0x13; 32]);
    let mapped_binary = vec![0x41; 32];
    let actual_binary = [0x42; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        "binding-conflict",
        &ScriptFamilyInfo {
            family_id: "binding-conflict".to_string(),
            name: "Binding Conflict".to_string(),
            versions_count: 1,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("Binding Conflict", "binding-conflict");
    batch.put_script_version_by_family("binding-conflict", &mapped_binary);
    batch.put_script_version(
        &mapped_binary,
        &ScriptVersionInfo {
            version_hash: mapped_binary.clone(),
            family_id: Some("binding-conflict".to_string()),
            type_id_deployments: vec![(reference.clone(), 10)],
            registered_references: vec![(reference.clone(), 1)],
            canonical_reference_hash: Some(reference.clone()),
            canonical_hash_type: Some(1),
            ..Default::default()
        },
    );
    batch.put_script_reference_info(
        1,
        &reference,
        &ScriptReferenceInfo {
            reference_hash: reference.clone(),
            hash_type: 1,
            ..Default::default()
        },
    );
    batch.put_script_reference_to_version(1, &reference, &mapped_binary);
    batch.put_cell(
        &[0x61; 32],
        0,
        &LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: [0x12; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some(ckbadger_store::keys::TYPE_ID_CODE_HASH),
            type_hash_type: Some(1),
            type_args: Some(vec![0x13; 32]),
            data_size: 32,
            data_hash: Some(actual_binary),
            udt_amount: None,
        },
        10,
    );
    batch.put_cell_by_type(&reference, 10, &[0x61; 32], 0);
    batch.put_live_code_cell(
        &reference,
        &[0x61; 32],
        0,
        &code_cell_row(&actual_binary, true, &[0x12; 32], 1, &[]),
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store.clone())).await;
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/scripts/Binding%20Conflict")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = String::from_utf8(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(
        body.contains("conflicts with live native Type ID code"),
        "{body}"
    );
    let mut batch = StoreBatch::new(store.as_ref());
    // Consumed as the live writer consumes: marker and cell_by_type row together.
    batch.delete_cell(&[0x61; 32], 0);
    batch.delete_cell_by_type(&reference, 10, &[0x61; 32], 0);
    batch.delete_live_code_cell(&reference, &[0x61; 32], 0);
    batch.commit().unwrap();
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/scripts/Binding%20Conflict")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = String::from_utf8(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(body.contains("has no live code cell"), "{body}");
}

/// A chain whose tx `user` carries one `dep_type = dep_group` cell dep on
/// output `dep_index` of `deployment`, whose output 0 holds `dep_cell_data`.
/// Returns the router over it and the hex of the user tx hash and the
/// deployment tx hash.
async fn dep_group_lookup_fixture(
    dep_cell_data: Vec<u8>,
    dep_index: u32,
) -> (axum::Router, String, String) {
    dep_group_lookup_fixture_with_live_row(dep_cell_data, dep_index, None).await
}

/// [`dep_group_lookup_fixture`], plus an optional raw `COLUMN_CELL_DATA` row
/// (`"12"`) stored for the dep cell, as the node keeps one for a live cell.
async fn dep_group_lookup_fixture_with_live_row(
    dep_cell_data: Vec<u8>,
    dep_index: u32,
    live_cell_data_row: Option<Vec<u8>>,
) -> (axum::Router, String, String) {
    use ckb_types::{bytes::Bytes, core, packed, prelude::*};
    let deployment = core::TransactionBuilder::default()
        .output(packed::CellOutput::new_builder().build())
        .output_data(Bytes::from(dep_cell_data).pack())
        .build();
    let user = core::TransactionBuilder::default()
        .cell_dep(
            packed::CellDep::new_builder()
                .out_point(packed::OutPoint::new(deployment.hash(), dep_index))
                .dep_type(core::DepType::DepGroup.into())
                .build(),
        )
        .output(packed::CellOutput::new_builder().build())
        .output_data(Bytes::new().pack())
        .build();
    let user_hash = format!("0x{}", hex::encode(user.hash().as_slice()));
    let deployment_hash = format!("0x{}", hex::encode(deployment.hash().as_slice()));
    let deployment_tx_hash: [u8; 32] = deployment.hash().unpack();
    let chain = seed_ckb_chain(&[core::BlockBuilder::default()
        .number(1u64.pack())
        .epoch(core::EpochNumberWithFraction::new(0, 1, 1800).pack())
        .transaction(deployment)
        .transaction(user)
        .build()]);
    if let Some(row) = live_cell_data_row {
        let mut options = Options::default();
        options.create_missing_column_families(true);
        let descriptors: Vec<ColumnFamilyDescriptor> = (0..=18)
            .map(|index| ColumnFamilyDescriptor::new(index.to_string(), Options::default()))
            .collect();
        let db = DB::open_cf_descriptors(&options, &chain.path, descriptors).unwrap();
        let cf = db.cf_handle("12").unwrap();
        // The node's own key for a live cell's data row.
        let key =
            packed::OutPoint::new(packed::Byte32::new(deployment_tx_hash), dep_index).to_cell_key();
        db.put_cf(&cf, key, row).unwrap();
        db.flush_cf(&cf).unwrap();
    }
    let store = test_store();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path,
        Some(chain.cleanup),
    ))
    .await;
    (app, user_hash, deployment_hash)
}

async fn post_script_lookup_in_tx(
    app: &axum::Router,
    code_hash: &str,
    tx_hash: &str,
) -> (StatusCode, serde_json::Value) {
    let body = serde_json::json!({
        "scripts": [{ "codeHash": code_hash, "hashType": "type" }],
        "txHash": tx_hash
    })
    .to_string();
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap())
}

/// D-4a: the node accepted the transaction, so its `dep_group` cell dep
/// resolved by the consensus rule; a dep cell whose data is not a dep group is
/// a broken invariant, not an empty member list. The per-tx lookup fails
/// naming the tx and the dep out point instead of resolving as if the dep were
/// absent.
#[tokio::test]
async fn script_lookup_fails_on_a_dep_group_dep_whose_cell_is_not_a_dep_group() {
    let (app, user_hash, deployment_hash) =
        dep_group_lookup_fixture(b"not an OutPointVec".to_vec(), 0).await;
    let code_hash = format!("0x{}", "11".repeat(32));
    let (status, json) = post_script_lookup_in_tx(&app, &code_hash, &user_hash).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains(&user_hash), "{message}");
    assert!(
        message.contains(&format!("{deployment_hash}:0")),
        "{message}"
    );
    assert!(message.contains("dep_group"), "{message}");
}

/// D-4a: a well-formed dep group still resolves as before; a member the store
/// has not indexed is skipped (the node may be ahead of the store), so the
/// lookup answers 200.
#[tokio::test]
async fn script_lookup_expands_a_well_formed_dep_group_dep() {
    let mut data = 1u32.to_le_bytes().to_vec();
    data.extend_from_slice(&[0x5a; 32]);
    data.extend_from_slice(&3u32.to_le_bytes());
    let (app, user_hash, _) = dep_group_lookup_fixture(data, 0).await;
    let code_hash = format!("0x{}", "11".repeat(32));
    let (status, json) = post_script_lookup_in_tx(&app, &code_hash, &user_hash).await;
    assert_eq!(status, StatusCode::OK, "{json}");
}

/// D-4a: an on-chain `dep_group` dep whose cell the node has no data for is a
/// broken invariant too (`CkbChainReader::get_cell_data` answers `None` for a
/// cell the node does not store), not an empty member list.
#[tokio::test]
async fn script_lookup_fails_on_a_dep_group_dep_without_cell_data() {
    let mut data = 1u32.to_le_bytes().to_vec();
    data.extend_from_slice(&[0x5a; 32]);
    data.extend_from_slice(&3u32.to_le_bytes());
    let (app, user_hash, deployment_hash) = dep_group_lookup_fixture(data, 7).await;
    let code_hash = format!("0x{}", "11".repeat(32));
    let (status, json) = post_script_lookup_in_tx(&app, &code_hash, &user_hash).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains(&user_hash), "{message}");
    assert!(
        message.contains(&format!("{deployment_hash}:7")),
        "{message}"
    );
    assert!(message.contains("no data"), "{message}");
}

/// D-2b: a dep group dep whose live cell data row is stored but does not
/// decode is a node store error naming the row, the tx and the dep. Before,
/// the reader returned the row's raw bytes as the cell's data.
#[tokio::test]
async fn script_lookup_fails_on_a_dep_group_dep_with_an_undecodable_cell_data_row() {
    let mut data = 1u32.to_le_bytes().to_vec();
    data.extend_from_slice(&[0x5a; 32]);
    data.extend_from_slice(&3u32.to_le_bytes());
    let (app, user_hash, deployment_hash) =
        dep_group_lookup_fixture_with_live_row(data, 0, Some(vec![5, 5, 5])).await;
    let code_hash = format!("0x{}", "11".repeat(32));
    let (status, json) = post_script_lookup_in_tx(&app, &code_hash, &user_hash).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    assert!(
        message.contains("undecodable CKB cell data row"),
        "{message}"
    );
    assert!(message.contains(&user_hash), "{message}");
    assert!(
        message.contains(&format!("{deployment_hash}:0")),
        "{message}"
    );
}

/// Fix round, finding 3: an empty dep group (a valid `OutPointVec` with no
/// members, which consensus does not resolve) fails both API rules that
/// expand a declared `dep_group` cell dep: the per-tx script lookup and the
/// tx page's resolved cell deps. Before, the cell deps page decoded it with a
/// bare `OutPointVec` read and answered an empty dependency.
#[tokio::test]
async fn an_empty_dep_group_fails_both_dep_group_expansions() {
    let (app, user_hash, deployment_hash) =
        dep_group_lookup_fixture(0u32.to_le_bytes().to_vec(), 0).await;

    let code_hash = format!("0x{}", "11".repeat(32));
    let (status, json) = post_script_lookup_in_tx(&app, &code_hash, &user_hash).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("dep group has no members"), "{message}");
    assert!(
        message.contains(&format!("{deployment_hash}:0")),
        "{message}"
    );

    let (status, json) = get_json(&app, &format!("/transactions/{user_hash}/cell-deps")).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("dep group has no members"), "{message}");
    assert!(
        message.contains(&format!("malformed dep group {deployment_hash}:0")),
        "{message}"
    );
}

/// `POST /scripts/lookup` asked by pairs (code hash, hash type).
async fn post_script_lookup_pairs(
    app: &axum::Router,
    pairs: &[(&str, &str)],
) -> (StatusCode, serde_json::Value) {
    let scripts: Vec<serde_json::Value> = pairs
        .iter()
        .map(|(code_hash, hash_type)| {
            serde_json::json!({ "codeHash": code_hash, "hashType": hash_type })
        })
        .collect();
    let body = serde_json::json!({ "scripts": scripts }).to_string();
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap())
}

/// Lane rd/api-lock-names: the lookup is asked by the pair (code hash, hash
/// type) and answers each pair with its own name and its own figures. Under
/// the default lock's code hash, the pair by `type` is the default lock (7
/// live cells here); the pair by `data` is another script (2 live cells),
/// which the registry does not name: the default lock's name and figures do
/// not reach it, and its own figures are not summed into the default lock's.
#[tokio::test]
async fn by_pair_lookup_answers_each_pair_with_its_own_name_and_figures() {
    let store = test_store();
    run_label_import_bundled(store.as_ref(), "mainnet").unwrap();
    // the genesis default lock's Type ID bound to its binary, as the indexer records it
    observe_default_lock_deployment(store.as_ref());
    let secp = default_lock_code_hash();
    for (hash_type, live, capacity) in [(1u8, 7i64, 700_00000000i128), (0, 2, 200_00000000)] {
        store
            .put_script_reference_info_direct(
                hash_type,
                &secp,
                &ScriptReferenceInfo {
                    reference_hash: secp.clone(),
                    hash_type,
                    lock_cells_count: live,
                    lock_live_cells_count: live,
                    lock_capacity_sum: capacity,
                    lock_owned_capacity_sum: capacity,
                    lock_used_capacity_sum: i128::from(live) * 61_00000000,
                    lock_owned_knowledge_sum: i128::from(live) * 61_00000000,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let app = create_router(test_config(store)).await;

    let (status, json) = post_script_lookup_pairs(
        &app,
        &[
            (TEST_SECP_LOCK_CODE_HASH, "type"),
            (TEST_SECP_LOCK_CODE_HASH, "data"),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let by_type = &json[format!("{TEST_SECP_LOCK_CODE_HASH}:type")];
    assert_eq!(by_type["name"], "Default Lock", "{json}");
    assert_eq!(by_type["hashType"], "type", "{json}");
    assert_eq!(by_type["liveCellsCount"], 7, "{json}");
    assert_eq!(by_type["ownedCapacitySum"], "70000000000", "{json}");
    let by_data = &json[format!("{TEST_SECP_LOCK_CODE_HASH}:data")];
    assert_eq!(by_data["referenceHash"], TEST_SECP_LOCK_CODE_HASH, "{json}");
    assert_eq!(by_data["hashType"], "data", "{json}");
    // T N1: exactly "Unknown" (the pair runs no code the registry names),
    // not merely another name than the default lock's.
    assert_eq!(
        by_data["name"], "Unknown",
        "the default lock's name does not reach the script by data: {json}"
    );
    assert!(by_data["nameBy"].is_null(), "{json}");
    assert_eq!(by_data["liveCellsCount"], 2, "{json}");
    assert_eq!(by_data["ownedCapacitySum"], "20000000000", "{json}");
}

// ── The lead's ruling (lane rd/api-lock-names): a generic type reference whose
// live code cells hold several binaries ─────────────────────────────────────
//
// A type reference that is not a Type ID runs whichever of its live code cells
// a spender puts in the cell deps. It is a family's only where every binary its
// live code cells hold is a version of that one registered family: named (with
// its hash type beside the name, not being the registry's reference) and
// counted in the family. A second binary of another family, or outside the
// registry, gives it no family: not named, not counted in any family (its
// usage stays its own pair's). The lookup says `ambiguous` either way. Counting
// is held by the family usage route, whose sum must equal the family row the
// indexer persists (`validate_persisted`): the row is seeded as the indexer's
// rollup writes it under the same rule.

const GENERIC_FAMILY: &str = "Pair Family";

/// The generic type reference's deployment type script: a code hash that is
/// not Type ID, by `type`, with args of its own.
fn generic_deployment_script() -> ([u8; 32], Vec<u8>) {
    ([0x13; 32], vec![0x5e; 4])
}

/// Its reference: the hash of that type script, and a lock run by it.
fn generic_reference() -> Vec<u8> {
    let (code, args) = generic_deployment_script();
    compute_script_hash(&code, 1, &args)
}

/// Seed the family "Pair Family" with `versions` (each registered by its data
/// hash), one live code cell under the generic reference per binary in
/// `versions` and in `foreign` (binaries outside the registry), the
/// reference's own usage as a lock (4 cells, 3 live), one address locked by it,
/// and the family row as the indexer's rollup writes it: with the reference's
/// usage when `counted`, without it otherwise.
fn seed_generic_type_reference(
    store: &CkbadgerStore,
    versions: &[[u8; 32]],
    foreign: &[[u8; 32]],
    counted: bool,
) -> Vec<u8> {
    use ckbadger_store::types::{
        AddressBalance, LockScriptEntry, ScriptFamilyInfo, ScriptVersionInfo,
    };
    let family_id = "pair-family";
    let reference = generic_reference();
    let usage = ScriptReferenceInfo {
        reference_hash: reference.clone(),
        hash_type: 1,
        lock_cells_count: 4,
        lock_live_cells_count: 3,
        lock_capacity_sum: 400_00000000,
        lock_owned_capacity_sum: 400_00000000,
        ..Default::default()
    };
    let mut family = ScriptFamilyInfo {
        family_id: family_id.to_string(),
        name: GENERIC_FAMILY.to_string(),
        versions_count: versions.len() as i64,
        ..Default::default()
    };
    if counted {
        let mut sum = ckbadger_store::ScriptFamilyUsage::default();
        sum.add_reference(&usage).unwrap();
        sum.apply_to(&mut family);
    }
    store.put_script_family_direct(family_id, &family).unwrap();
    store
        .put_script_family_name_direct(GENERIC_FAMILY, family_id)
        .unwrap();
    for binary in versions {
        store
            .put_script_version(
                binary,
                &ScriptVersionInfo {
                    version_hash: binary.to_vec(),
                    name: Some(GENERIC_FAMILY.to_string()),
                    family_id: Some(family_id.to_string()),
                    registered_references: vec![(binary.to_vec(), 0)],
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_version_by_family_direct(family_id, binary)
            .unwrap();
    }
    let (code, args) = generic_deployment_script();
    let mut batch = StoreBatch::new(store);
    for (index, binary) in versions.iter().chain(foreign).enumerate() {
        let tx = [0xd0 + index as u8; 32];
        batch.put_cell(
            &tx,
            0,
            &LiveCellInfo {
                capacity: 100_00000000,
                lock_code_hash: [0x22; 32],
                lock_hash_type: 1,
                lock_args: vec![],
                type_code_hash: Some(code),
                type_hash_type: Some(1),
                type_args: Some(args.clone()),
                data_size: 64,
                udt_amount: None,
                data_hash: Some(*binary),
            },
            50,
        );
        batch.put_cell_by_type(&reference, 50, &tx, 0);
        // the code-cell index files code only: these cells hold code
        batch.put_cell_by_data_hash(
            binary,
            50,
            &tx,
            0,
            ckbadger_store::CodeCellPlace {
                tx_index: 0,
                timestamp_ms: 0,
            },
        );
        batch.put_live_code_cell(&reference, &tx, 0, &generic_code_cell_row(binary));
    }
    batch.put_script_reference_info(1, &reference, &usage);
    let lock_args = vec![0x44; 20];
    let lock_hash = compute_script_hash(&reference, 1, &lock_args);
    batch.put_lock_script(
        &lock_hash,
        &LockScriptEntry {
            code_hash: reference.clone(),
            hash_type: 1,
            args: lock_args,
        },
    );
    batch.put_addr_balance(
        &lock_hash,
        &AddressBalance {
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
    seed_block_headers_at(store, &[(50, 1_700_000_000_000)]);
    lock_hash
}

/// The lookup's answer, the address's lock info and the family usage route
/// for the generic reference.
async fn generic_reference_reads(
    store: Arc<CkbadgerStore>,
    lock_hash: &[u8],
) -> (
    serde_json::Value,
    serde_json::Value,
    StatusCode,
    serde_json::Value,
) {
    let app = create_router(test_config(store)).await;
    let reference = format!("0x{}", hex::encode(generic_reference()));
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::to_vec(&serde_json::json!({
                "scripts": [{ "codeHash": reference, "hashType": "type" }]
            }))
            .unwrap(),
        ))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let lookup: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let lookup = lookup[&format!("{reference}:type")].clone();
    let (status, address) =
        get_json(&app, &format!("/addresses/0x{}", hex::encode(lock_hash))).await;
    assert_eq!(status, StatusCode::OK, "{address}");
    let (usage_status, usage) = get_json(&app, "/scripts/Pair%20Family/usage").await;
    (
        lookup,
        address["lockScriptInfo"].clone(),
        usage_status,
        usage,
    )
}

/// Two live code cells holding two versions of one registered family: the
/// reference runs that family's code whichever cell a spender uses. Named
/// (by type: not the registry's reference), counted in the family, `ambiguous`
/// at the lookup.
#[tokio::test]
async fn a_generic_type_reference_running_two_versions_of_one_family_is_that_family() {
    let store = test_store();
    let lock_hash = seed_generic_type_reference(&store, &[[0x61; 32], [0x62; 32]], &[], true);
    let (lookup, lock_info, usage_status, usage) = generic_reference_reads(store, &lock_hash).await;
    assert_eq!(lookup["name"], GENERIC_FAMILY, "{lookup}");
    assert_eq!(lookup["nameBy"], "type", "{lookup}");
    assert_eq!(lookup["resolutionState"], "ambiguous", "{lookup}");
    // last round, Q5: ambiguous, and its live code one family's: the family it states, whose page
    // the reference page goes to
    assert_eq!(lookup["familyId"], "pair-family", "{lookup}");
    assert_eq!(lock_info["name"], GENERIC_FAMILY, "{lock_info}");
    assert_eq!(lock_info["nameBy"], "type", "{lock_info}");
    assert_eq!(usage_status, StatusCode::OK, "{usage}");
    assert_eq!(usage["cellsCount"], 4, "{usage}");
    assert_eq!(usage["liveCellsCount"], 3, "{usage}");
}

/// A registered binary and a binary outside the registry under the same
/// reference: anyone could stand the second one beside the first. No family:
/// unnamed, counted in no family (the family's totals without it, which the
/// usage route checks against the persisted row), `ambiguous` at the lookup.
#[tokio::test]
async fn a_generic_type_reference_running_a_registered_and_a_foreign_binary_has_no_family() {
    let store = test_store();
    let lock_hash = seed_generic_type_reference(&store, &[[0x61; 32]], &[[0x6f; 32]], false);
    let (lookup, lock_info, usage_status, usage) = generic_reference_reads(store, &lock_hash).await;
    assert!(
        lookup.is_null() || lookup["name"] == "Unknown",
        "named by no family: {lookup}"
    );
    if !lookup.is_null() {
        assert!(lookup["nameBy"].is_null(), "{lookup}");
        assert_eq!(lookup["resolutionState"], "ambiguous", "{lookup}");
        assert!(lookup["familyId"].is_null(), "no family: {lookup}");
    }
    assert!(lock_info.is_null(), "no name for the lock: {lock_info}");
    assert_eq!(usage_status, StatusCode::OK, "{usage}");
    assert_eq!(
        usage["cellsCount"], 0,
        "the family's totals without it: {usage}"
    );
}

/// The same, where the reference has a binding to the registered binary (the
/// function answered a form with several live binaries by its binding's
/// family): the binding earns no name while a foreign binary stands beside it.
#[tokio::test]
async fn a_bound_generic_type_reference_running_a_foreign_binary_too_has_no_family() {
    let store = test_store();
    let lock_hash = seed_generic_type_reference(&store, &[[0x61; 32]], &[[0x6f; 32]], false);
    store
        .put_script_reference_to_version_direct(1, &generic_reference(), &[0x61; 32])
        .unwrap();
    let (lookup, lock_info, usage_status, usage) = generic_reference_reads(store, &lock_hash).await;
    assert!(
        lookup.is_null() || lookup["name"] == "Unknown",
        "named by no family: {lookup}"
    );
    assert!(lock_info.is_null(), "no name for the lock: {lock_info}");
    assert_eq!(usage_status, StatusCode::OK, "{usage}");
    assert_eq!(
        usage["cellsCount"], 0,
        "the family's totals without it: {usage}"
    );
}

/// Two families' binaries under one reference: no family either.
#[tokio::test]
async fn a_generic_type_reference_running_two_families_binaries_has_no_family() {
    let store = test_store();
    // the foreign binary is another registered family's version
    seed_script_label(&store, &[0x6e; 32], 0, "Other Family");
    let lock_hash = seed_generic_type_reference(&store, &[[0x61; 32]], &[[0x6e; 32]], false);
    let (lookup, lock_info, usage_status, usage) = generic_reference_reads(store, &lock_hash).await;
    assert!(
        lookup.is_null() || lookup["name"] == "Unknown",
        "named by no family: {lookup}"
    );
    assert!(lock_info.is_null(), "no name for the lock: {lock_info}");
    assert_eq!(usage_status, StatusCode::OK, "{usage}");
    assert_eq!(usage["cellsCount"], 0, "{usage}");
}

/// A generic type reference with no live code cell and no chain-observed
/// binding (the indexer binds a type reference only through Type ID lineage):
/// it runs nothing, has no family, and is counted in none (unchanged).
#[tokio::test]
async fn a_retired_generic_type_reference_has_no_family() {
    let store = test_store();
    let lock_hash = seed_generic_type_reference(&store, &[], &[], false);
    // the family still needs a version for its page
    let (lookup, lock_info, usage_status, usage) = generic_reference_reads(store, &lock_hash).await;
    assert!(
        lookup.is_null() || lookup["name"] == "Unknown",
        "named by no family: {lookup}"
    );
    assert!(lock_info.is_null(), "{lock_info}");
    assert_eq!(usage_status, StatusCode::OK, "{usage}");
    assert_eq!(usage["cellsCount"], 0, "{usage}");
}

/// One family of the scripts-list fixture: its version (the binary), the
/// reference it is registered by, and that reference's lock usage.
struct ListedFamily {
    id: &'static str,
    name: &'static str,
    version: [u8; 32],
    reference: Vec<u8>,
    hash_type: u8,
    type_id: bool,
    lock_live_cells: i64,
    lock_capacity: i128,
}

/// Lane "scripts list", the regression test of the defect: `GET /scripts`
/// answers from the families, the versions, the reference rows, the bindings
/// and the two code-cell indexes alone. The store holds NO cell payload, live
/// marker, consumed marker, header or transaction for any code cell, so a
/// read of any of them (the list read every code cell's payload, its
/// transaction position and its block header on every request, 4.7 s at a 4
/// GB budget) fails here.
///
/// Four families: a Type ID reference with its one live code cell (one key);
/// a generic type reference whose two live code cells have two owners
/// (mixed); a data form (fixed); a Type ID reference retired (lineage
/// observed, no binding, no live code cell). Each family's first deployment
/// is its version's earliest code index row, by block then transaction index:
/// the generic version's rows are at blocks 20 and 21, the earlier one by a
/// later transaction of its block than the second's.
#[tokio::test]
async fn the_script_list_answers_from_the_code_cell_indexes_alone() {
    let store = test_store();
    let secp: [u8; 32] = default_lock_code_hash().try_into().unwrap();
    let one_key = |args: u8| ckbadger_store::CodeCellLock {
        code_hash: secp,
        hash_type: 1,
        args: vec![args; 20],
    };
    let type_id =
        |args: u8| compute_script_hash(&ckbadger_store::keys::TYPE_ID_CODE_HASH, 1, &[args; 32]);
    let generic_reference = compute_script_hash(&[0x61; 32], 1, &[0x07]);
    let families = [
        ListedFamily {
            id: "upgradable-one",
            name: "Upgradable One",
            version: [0xc1; 32],
            reference: type_id(0xa1),
            hash_type: 1,
            type_id: true,
            lock_live_cells: 2,
            lock_capacity: 700,
        },
        ListedFamily {
            id: "generic-pair",
            name: "Generic Pair",
            version: [0xc2; 32],
            reference: generic_reference.clone(),
            hash_type: 1,
            type_id: false,
            lock_live_cells: 3,
            lock_capacity: 900,
        },
        ListedFamily {
            id: "data-lock",
            name: "Data Lock",
            version: [0xc3; 32],
            reference: vec![0xc3; 32],
            hash_type: 2,
            type_id: false,
            lock_live_cells: 1,
            lock_capacity: 500,
        },
        ListedFamily {
            id: "retired-one",
            name: "Retired One",
            version: [0xc4; 32],
            reference: type_id(0xa4),
            hash_type: 1,
            type_id: true,
            lock_live_cells: 1,
            lock_capacity: 300,
        },
    ];
    let mut batch = StoreBatch::new(store.as_ref());
    for family in &families {
        batch.put_script_family(
            family.id,
            &ScriptFamilyInfo {
                family_id: family.id.to_string(),
                name: family.name.to_string(),
                versions_count: 1,
                lock_cells_count: family.lock_live_cells,
                live_cells_count: family.lock_live_cells,
                cells_count: family.lock_live_cells,
                owned_capacity_sum: family.lock_capacity,
                ..Default::default()
            },
        );
        batch.put_script_family_by_name(family.name, family.id);
        batch.put_script_version_by_family(family.id, &family.version);
        batch.put_script_version(
            &family.version,
            &ScriptVersionInfo {
                version_hash: family.version.to_vec(),
                family_id: Some(family.id.to_string()),
                name: Some(family.name.to_string()),
                registered_references: vec![(family.reference.clone(), family.hash_type)],
                type_id_deployments: if family.type_id {
                    vec![(family.reference.clone(), 5)]
                } else {
                    vec![]
                },
                canonical_reference_hash: Some(family.reference.clone()),
                canonical_hash_type: Some(family.hash_type),
                lock_cells_count: family.lock_live_cells,
                lock_live_cells_count: family.lock_live_cells,
                lock_owned_capacity_sum: family.lock_capacity,
                ..Default::default()
            },
        );
        batch.put_script_reference_info(
            family.hash_type,
            &family.reference,
            &ScriptReferenceInfo {
                reference_hash: family.reference.clone(),
                hash_type: family.hash_type,
                lock_cells_count: family.lock_live_cells,
                lock_live_cells_count: family.lock_live_cells,
                lock_owned_capacity_sum: family.lock_capacity,
                ..Default::default()
            },
        );
    }
    // The bindings: the live Type ID's, and the data form's own binary. The
    // retired Type ID has none; the generic reference is bound by nothing.
    batch.put_script_reference_to_version(1, &families[0].reference, &families[0].version);
    batch.put_script_reference_to_version(2, &families[2].reference, &families[2].version);
    // The live code cells by type: the Type ID's one, the generic
    // reference's two under two owners.
    let live_rows = [
        (&families[0], [0xd1; 32], true, one_key(0x11)),
        (&families[1], [0xd2; 32], false, one_key(0x21)),
        (&families[1], [0xd3; 32], false, one_key(0x22)),
    ];
    for (family, tx, native_type_id, lock) in &live_rows {
        batch.put_live_code_cell(
            &family.reference,
            tx,
            0,
            &ckbadger_store::LiveCodeCellValue {
                binary: family.version,
                native_type_id: *native_type_id,
                lock: lock.clone(),
            },
        );
    }
    // The code index: each code cell's binary, block, out point, and its
    // place and time.
    let code_rows = [
        (families[0].version, 10, [0xd1; 32], 1, 1_700_000_010_000),
        (families[1].version, 20, [0xd2; 32], 3, 1_700_000_020_000),
        (families[1].version, 21, [0xd3; 32], 0, 1_700_000_021_000),
        (families[2].version, 30, [0xe1; 32], 4, 1_700_000_030_000),
        (families[3].version, 5, [0xf1; 32], 2, 1_700_000_005_000),
    ];
    for (binary, block, tx, tx_index, timestamp_ms) in code_rows {
        batch.put_cell_by_data_hash(
            &binary,
            block,
            &tx,
            0,
            ckbadger_store::CodeCellPlace {
                tx_index,
                timestamp_ms,
            },
        );
    }
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let (status, list) = get_json(&app, "/scripts?limit=100").await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let item = |id: &str| {
        list["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["familyId"] == id)
            .unwrap_or_else(|| panic!("family {id} listed: {list}"))
            .clone()
    };
    let class = |class: &str, cells: i64, capacity: i128| {
        serde_json::json!([{
            "class": class,
            "lockCellsCount": cells,
            "lockOwnedCapacitySum": capacity.to_string(),
            "referenceCount": 1
        }])
    };
    let first = |block: i64, timestamp_ms: i64, version: [u8; 32]| {
        serde_json::json!({
            "blockNumber": block,
            "timestampMs": timestamp_ms,
            "versionHash": format!("0x{}", hex::encode(version))
        })
    };
    for (family, expected_class, expected_first) in [
        (
            &families[0],
            class("one_key", 2, 700),
            first(10, 1_700_000_010_000, families[0].version),
        ),
        (
            &families[1],
            class("mixed", 3, 900),
            first(20, 1_700_000_020_000, families[1].version),
        ),
        (
            &families[2],
            class("fixed", 1, 500),
            first(30, 1_700_000_030_000, families[2].version),
        ),
        (
            &families[3],
            class("retired", 1, 300),
            first(5, 1_700_000_005_000, families[3].version),
        ),
    ] {
        let listed = item(family.id);
        assert_eq!(
            listed["codeClasses"], expected_class,
            "{}: {listed}",
            family.id
        );
        assert_eq!(
            listed["firstDeployedAt"], expected_first,
            "{}: {listed}",
            family.id
        );
    }
    assert_eq!(
        list["classSummary"],
        serde_json::json!([
            {"class":"fixed","lockCellsCount":1,"lockOwnedCapacitySum":"500","referenceCount":1,"familyCount":1},
            {"class":"mixed","lockCellsCount":3,"lockOwnedCapacitySum":"900","referenceCount":1,"familyCount":1},
            {"class":"one_key","lockCellsCount":2,"lockOwnedCapacitySum":"700","referenceCount":1,"familyCount":1},
            {"class":"retired","lockCellsCount":1,"lockOwnedCapacitySum":"300","referenceCount":1,"familyCount":1}
        ]),
        "{list}"
    );
}

/// Lane "scripts list", the `native_type_id` change at the routes: a Type ID
/// reference whose live Type ID cell holds data that is not code, after its
/// code cell was consumed (lineage observed, binding retired). Custody, on
/// the family page and on the list, says `retired`, and the code-cell
/// endpoints resolve no binary: as when the reference's first live cell
/// decided.
#[tokio::test]
async fn a_live_type_id_cell_that_is_not_code_is_retired_custody_and_resolves_no_binary() {
    let store = test_store();
    let reference = compute_script_hash(&ckbadger_store::keys::TYPE_ID_CODE_HASH, 1, &[0x5a; 32]);
    let binary = [0x5b; 32];
    let tx = [0x5c; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        "state-held",
        &ScriptFamilyInfo {
            family_id: "state-held".to_string(),
            name: "State Held".to_string(),
            versions_count: 1,
            lock_cells_count: 1,
            live_cells_count: 1,
            cells_count: 1,
            owned_capacity_sum: 300,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name("State Held", "state-held");
    batch.put_script_version_by_family("state-held", &binary);
    batch.put_script_version(
        &binary,
        &ScriptVersionInfo {
            version_hash: binary.to_vec(),
            family_id: Some("state-held".to_string()),
            name: Some("State Held".to_string()),
            registered_references: vec![(reference.clone(), 1)],
            type_id_deployments: vec![(reference.clone(), 10)],
            canonical_reference_hash: Some(reference.clone()),
            canonical_hash_type: Some(1),
            lock_cells_count: 1,
            lock_live_cells_count: 1,
            lock_owned_capacity_sum: 300,
            ..Default::default()
        },
    );
    batch.put_script_reference_info(
        1,
        &reference,
        &ScriptReferenceInfo {
            reference_hash: reference.clone(),
            hash_type: 1,
            lock_cells_count: 1,
            lock_live_cells_count: 1,
            lock_owned_capacity_sum: 300,
            ..Default::default()
        },
    );
    // The reference's one live cell: Type ID, holding state, not code.
    batch.put_cell(
        &tx,
        0,
        &LiveCellInfo {
            capacity: 300_00000000,
            lock_code_hash: default_lock_code_hash().try_into().unwrap(),
            lock_hash_type: 1,
            lock_args: vec![0x01; 20],
            type_code_hash: Some(ckbadger_store::keys::TYPE_ID_CODE_HASH),
            type_hash_type: Some(1),
            type_args: Some(vec![0x5a; 32]),
            data_size: 9,
            udt_amount: None,
            data_hash: Some([0x5d; 32]),
        },
        20,
    );
    batch.put_cell_by_type(&reference, 20, &tx, 0);
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let (status, detail) = get_json(&app, "/scripts/State%20Held").await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(
        detail["references"][0]["custody"]["class"], "retired",
        "{detail}"
    );
    assert_eq!(
        detail["codeClasses"],
        serde_json::json!([{"class":"retired","lockCellsCount":1,"lockOwnedCapacitySum":"300","referenceCount":1}]),
        "{detail}"
    );
    let (status, list) = get_json(&app, "/scripts").await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(
        list["data"][0]["codeClasses"],
        serde_json::json!([{"class":"retired","lockCellsCount":1,"lockOwnedCapacitySum":"300","referenceCount":1}]),
        "{list}"
    );
    for query in [
        format!("code_hash=0x{}&hash_type=type", hex::encode(&reference)),
        format!("code_hash=0x{}", hex::encode(&reference)),
    ] {
        let (status, cells) = get_json(&app, &format!("/scripts/code-cells?{query}")).await;
        assert_eq!(status, StatusCode::OK, "{query}: {cells}");
        assert_eq!(cells["totalCount"], 0, "{query}: {cells}");
        assert!(cells["resolvedVersionHash"].is_null(), "{query}: {cells}");
    }
}

/// One code cell of the same-block Type ID fixtures: the version it holds,
/// its block and creating transaction's index, the byte its lock args repeat
/// (the holder), and the transaction that consumed it (block, index), if any.
struct SameBlockCell {
    version: [u8; 32],
    block: i64,
    tx_index: i32,
    holder: u8,
    consumed_by: Option<(i64, i32)>,
}

/// A family whose versions' code cells all stand under one Type ID, each
/// version with one `type_id_deployments` entry a block it created a cell in
/// (as the indexer writes them: one a version, Type ID and block). A cell
/// with no consumer is live and holds the Type ID's code; with none live the
/// reference is retired. Answers the family's detail.
async fn same_block_type_id_family(
    name: &str,
    versions: &[[u8; 32]],
    cells: &[SameBlockCell],
) -> serde_json::Value {
    let store = same_block_type_id_store(name, versions, &[], cells);
    let app = create_router(test_config(store)).await;
    let (status, detail) = get_json(&app, &format!("/scripts/{}", name.replace(' ', "%20"))).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    detail
}

/// The store of [`same_block_type_id_family`]: every version registered by the
/// Type ID (as label import writes the registry) but those in `unregistered`,
/// which hold the row the indexer's Type ID lineage writes for a binary the
/// chain delivered under the Type ID and the registry does not list: the
/// family, the deployment, no registered reference.
fn same_block_type_id_store(
    name: &str,
    versions: &[[u8; 32]],
    unregistered: &[[u8; 32]],
    cells: &[SameBlockCell],
) -> Arc<CkbadgerStore> {
    let store = test_store();
    let mut blocks: Vec<i64> = cells
        .iter()
        .flat_map(|cell| std::iter::once(cell.block).chain(cell.consumed_by.map(|(b, _)| b)))
        .collect();
    blocks.sort_unstable();
    blocks.dedup();
    seed_block_headers_at(
        &store,
        &blocks
            .iter()
            .map(|block| (*block, 1_700_000_000_000 + block * 1_000))
            .collect::<Vec<_>>(),
    );
    for block in &blocks {
        set_script_fixture_block_tx_count(&store, *block, 5);
    }
    let secp: [u8; 32] = default_lock_code_hash().try_into().unwrap();
    let args = [0x6a; 32];
    let reference = compute_script_hash(&ckbadger_store::keys::TYPE_ID_CODE_HASH, 1, &args);
    let id = name.to_lowercase().replace(' ', "-");
    let tx_of = |block: i64, index: i32| {
        let mut hash = [block as u8; 32];
        hash[0] = 0xb0 + index as u8;
        hash
    };
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_script_family(
        &id,
        &ScriptFamilyInfo {
            family_id: id.clone(),
            name: name.to_string(),
            versions_count: versions.len() as i64,
            ..Default::default()
        },
    );
    batch.put_script_family_by_name(name, &id);
    for version in versions {
        let mut entries: Vec<(Vec<u8>, i64)> = cells
            .iter()
            .filter(|cell| &cell.version == version)
            .map(|cell| (reference.clone(), cell.block))
            .collect();
        entries.dedup();
        batch.put_script_version_by_family(&id, version);
        batch.put_script_version(
            version,
            &ScriptVersionInfo {
                version_hash: version.to_vec(),
                family_id: Some(id.clone()),
                name: Some(name.to_string()),
                registered_references: if unregistered.contains(version) {
                    Vec::new()
                } else {
                    vec![(reference.clone(), 1)]
                },
                type_id_deployments: entries,
                canonical_reference_hash: Some(reference.clone()),
                canonical_hash_type: Some(1),
                ..Default::default()
            },
        );
    }
    batch.put_script_reference_info(
        1,
        &reference,
        &ScriptReferenceInfo {
            reference_hash: reference.clone(),
            hash_type: 1,
            ..Default::default()
        },
    );
    for cell in cells {
        let tx = tx_of(cell.block, cell.tx_index);
        let payload = LiveCellInfo {
            capacity: 100_00000000,
            lock_code_hash: secp,
            lock_hash_type: 1,
            lock_args: vec![cell.holder; 20],
            type_code_hash: Some(ckbadger_store::keys::TYPE_ID_CODE_HASH),
            type_hash_type: Some(1),
            type_args: Some(args.to_vec()),
            data_size: 32,
            udt_amount: None,
            data_hash: Some(cell.version),
        };
        match cell.consumed_by {
            Some((block, index)) => {
                batch.put_consumed_cell(&tx, 0, &payload, cell.block, block, index);
                if !cells
                    .iter()
                    .any(|other| (other.block, other.tx_index) == (block, index))
                {
                    // a consumer that leaves no code cell under the Type ID
                    put_canonical_script_tx(&mut batch, &tx_of(block, index), block, index, 1);
                }
            }
            None => {
                batch.put_cell(&tx, 0, &payload, cell.block);
                batch.put_cell_by_type(&reference, cell.block, &tx, 0);
                batch.put_live_code_cell(
                    &reference,
                    &tx,
                    0,
                    &code_cell_row(&cell.version, true, &secp, 1, &[cell.holder; 20]),
                );
                batch.put_script_reference_to_version(1, &reference, &cell.version);
            }
        }
        batch.put_cell_by_data_hash(
            &cell.version,
            cell.block,
            &tx,
            0,
            code_cell_place(
                u32::try_from(cell.tx_index).unwrap(),
                1_700_000_000_000 + cell.block * 1_000,
            ),
        );
        put_canonical_script_tx(&mut batch, &tx, cell.block, cell.tx_index, 1);
    }
    batch.commit().unwrap();
    store
}

/// A history's events as (event, block, transaction index, the code cell's
/// creating block and index, its holder's lock args byte), in the answer's
/// order.
fn same_block_events(detail: &serde_json::Value) -> Vec<(String, i64, i64, String, String)> {
    detail["history"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| {
            (
                event["event"].as_str().unwrap().to_string(),
                event["blockNumber"].as_i64().unwrap(),
                event["txIndex"].as_i64().unwrap(),
                event["codeCellTxHash"].as_str().unwrap()[2..6].to_string(),
                event["custody"]["lockArgs"].as_str().unwrap()[2..4].to_string(),
            )
        })
        .collect()
}

/// Polish lane H3, fix round 2 (READ-H3-2 R1): a script's history marks EVERY
/// code cell of its version under a Type ID "deployed" by `type`, with its
/// consumption, also a second cell of the same block (one entry stands for
/// both). Block 10: transaction 1 creates the code cell under holder 0x01,
/// transaction 2 spends it and re-creates the same code under holder 0x02 (a
/// new lock); block 12 spends that cell and leaves none (the reference is
/// retired). Holders 0x01 then 0x02, retired at block 12. Since the shared
/// pairing (`8e1d4b6b`) the history marked only the first cell: holder 0x01
/// alone, "retired" at block 10.
#[tokio::test]
async fn a_scripts_history_marks_a_same_block_re_creation_and_its_consumption() {
    let version = [0x6b; 32];
    let detail = same_block_type_id_family(
        "Entry Recreated",
        &[version],
        &[
            SameBlockCell {
                version,
                block: 10,
                tx_index: 1,
                holder: 0x01,
                consumed_by: Some((10, 2)),
            },
            SameBlockCell {
                version,
                block: 10,
                tx_index: 2,
                holder: 0x02,
                consumed_by: Some((12, 0)),
            },
        ],
    )
    .await;
    let event = |e: &str, block: i64, index: i64, cell: &str, holder: &str| {
        (
            e.to_string(),
            block,
            index,
            cell.to_string(),
            holder.to_string(),
        )
    };
    assert_eq!(
        same_block_events(&detail),
        vec![
            event("deployed", 10, 1, "b10a", "01"),
            event("consumed", 10, 2, "b10a", "01"),
            event("deployed", 10, 2, "b20a", "02"),
            event("consumed", 12, 0, "b20a", "02"),
        ],
        "{detail}"
    );
    assert_eq!(
        detail["references"][0]["custody"]["class"], "retired",
        "{detail}"
    );
}

/// Polish lane H3, fix round 2 (READ-H3-2 R1): a return to a version in the
/// same block. Block 20: v1 under holder 0x01 (transaction 1), v2 under 0x02
/// (transaction 2, spending it), v1 again under 0x03 (transaction 3, spending
/// that), live. Every cell is "deployed" by `type` and the two spent ones are
/// "consumed": holders 0x01, 0x02, 0x03, the last holding the code. Since the
/// shared pairing the history dropped the return (v1's entry stood for its
/// first cell only): 0x02 read as the holder.
#[tokio::test]
async fn a_scripts_history_marks_a_same_block_return_and_its_holder() {
    let (v1, v2) = ([0x7b; 32], [0x7c; 32]);
    let detail = same_block_type_id_family(
        "Entry Returned",
        &[v1, v2],
        &[
            SameBlockCell {
                version: v1,
                block: 20,
                tx_index: 1,
                holder: 0x01,
                consumed_by: Some((20, 2)),
            },
            SameBlockCell {
                version: v2,
                block: 20,
                tx_index: 2,
                holder: 0x02,
                consumed_by: Some((20, 3)),
            },
            SameBlockCell {
                version: v1,
                block: 20,
                tx_index: 3,
                holder: 0x03,
                consumed_by: None,
            },
        ],
    )
    .await;
    let event = |e: &str, block: i64, index: i64, cell: &str, holder: &str| {
        (
            e.to_string(),
            block,
            index,
            cell.to_string(),
            holder.to_string(),
        )
    };
    assert_eq!(
        same_block_events(&detail),
        vec![
            event("deployed", 20, 1, "b114", "01"),
            event("consumed", 20, 2, "b114", "01"),
            event("deployed", 20, 2, "b214", "02"),
            event("consumed", 20, 3, "b214", "02"),
            event("deployed", 20, 3, "b314", "03"),
        ],
        "{detail}"
    );
    assert_ne!(
        detail["references"][0]["custody"]["class"], "retired",
        "{detail}"
    );
}

/// Protocol drift round, lane W, step 1: a binary the chain delivered under a
/// family's Type ID that the registry does not list is a version of the family
/// (the indexer's Type ID lineage gives it the family, its code cell and its
/// block) and is not registered; the registered one is. The family's detail
/// says which (`registered`), and so does the lookup of the binary each pair
/// resolves to: the Type ID, which runs the delivered binary now, and the
/// registered binary by its data hash. Before the round the two versions read
/// alike, an ordinary "v2 current" beside "v1".
#[tokio::test]
async fn a_version_the_chain_delivered_and_the_registry_does_not_list_is_not_registered() {
    let (listed, delivered) = ([0x8a; 32], [0x8b; 32]);
    let store = same_block_type_id_store(
        "Drift Script",
        &[listed, delivered],
        &[delivered],
        &[
            SameBlockCell {
                version: listed,
                block: 30,
                tx_index: 1,
                holder: 0x01,
                consumed_by: Some((40, 1)),
            },
            SameBlockCell {
                version: delivered,
                block: 40,
                tx_index: 1,
                holder: 0x01,
                consumed_by: None,
            },
        ],
    );
    let app = create_router(test_config(store)).await;
    let (status, detail) = get_json(&app, "/scripts/Drift%20Script").await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    let hex = |hash: &[u8]| format!("0x{}", hex::encode(hash));
    let registered: Vec<(String, serde_json::Value)> = detail["versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|version| {
            (
                version["versionHash"].as_str().unwrap().to_string(),
                version["registered"].clone(),
            )
        })
        .collect();
    assert_eq!(registered.len(), 2, "{detail}");
    assert!(
        registered.contains(&(hex(&listed), serde_json::json!(true))),
        "{detail}"
    );
    assert!(
        registered.contains(&(hex(&delivered), serde_json::json!(false))),
        "{detail}"
    );

    let reference = compute_script_hash(&ckbadger_store::keys::TYPE_ID_CODE_HASH, 1, &[0x6a; 32]);
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(format!(
            r#"{{"scripts":[{{"codeHash":"{}","hashType":"type"}},{{"codeHash":"{}","hashType":"data1"}}]}}"#,
            hex(&reference),
            hex(&listed)
        )))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let by_type = &json[&format!("{}:type", hex(&reference))];
    assert_eq!(by_type["resolutionState"], "resolved", "{json}");
    assert_eq!(by_type["codeHash"], hex(&delivered), "{json}");
    assert_eq!(by_type["registered"], false, "{json}");
    let by_data1 = &json[&format!("{}:data1", hex(&listed))];
    assert_eq!(by_data1["resolutionState"], "resolved", "{json}");
    assert_eq!(by_data1["codeHash"], hex(&listed), "{json}");
    assert_eq!(by_data1["registered"], true, "{json}");
}

/// Lane "scripts list", round 2, item 6: a code cell's creation place and
/// time have one source in the API, its code index row. A family whose code
/// cell has its index row and NO header at its creating block answers its
/// deployment's time (Index Time: no history event, which would read the
/// block's chain time); a family whose code cell's creating transaction has
/// NO position (no `tx_hash_map` / `tx_index` row) answers its history's
/// creation index (Index Position).
#[tokio::test]
async fn a_code_cells_creation_place_and_time_are_its_code_index_rows() {
    let store = test_store();
    let secp: [u8; 32] = default_lock_code_hash().try_into().unwrap();
    let time_version = [0xd7; 32];
    let reference = compute_script_hash(&[0x61; 32], 1, &[0x09]);
    let position_version = [0xd8; 32];
    // block 20 has its header; block 10 has none
    seed_block_headers_at(&store, &[(20, 1_700_000_020_000)]);
    let mut batch = StoreBatch::new(store.as_ref());
    for (id, name, version, registered) in [
        (
            "index-time",
            "Index Time",
            time_version,
            (reference.clone(), 1u8),
        ),
        (
            "index-position",
            "Index Position",
            position_version,
            (position_version.to_vec(), 2u8),
        ),
    ] {
        batch.put_script_family(
            id,
            &ScriptFamilyInfo {
                family_id: id.to_string(),
                name: name.to_string(),
                versions_count: 1,
                ..Default::default()
            },
        );
        batch.put_script_family_by_name(name, id);
        batch.put_script_version_by_family(id, &version);
        batch.put_script_version(
            &version,
            &ScriptVersionInfo {
                version_hash: version.to_vec(),
                family_id: Some(id.to_string()),
                name: Some(name.to_string()),
                registered_references: vec![registered.clone()],
                canonical_reference_hash: Some(registered.0.clone()),
                canonical_hash_type: Some(registered.1),
                ..Default::default()
            },
        );
        batch.put_script_reference_info(
            registered.1,
            &registered.0,
            &ScriptReferenceInfo {
                reference_hash: registered.0.clone(),
                hash_type: registered.1,
                ..Default::default()
            },
        );
    }
    batch.put_script_reference_to_version(2, &position_version, &position_version);
    let cell = |version: [u8; 32], type_args: Option<Vec<u8>>| LiveCellInfo {
        capacity: 100_00000000,
        lock_code_hash: secp,
        lock_hash_type: 1,
        lock_args: vec![0x01; 20],
        type_code_hash: type_args.as_ref().map(|_| [0x61; 32]),
        type_hash_type: type_args.as_ref().map(|_| 1),
        type_args,
        data_size: 32,
        udt_amount: None,
        data_hash: Some(version),
    };
    // Index Time's code cell: live under the generic reference, block 10,
    // created by transaction 2 of a block with no header
    batch.put_cell(&[0xe7; 32], 0, &cell(time_version, Some(vec![0x09])), 10);
    batch.put_cell_by_type(&reference, 10, &[0xe7; 32], 0);
    batch.put_cell_by_data_hash(
        &time_version,
        10,
        &[0xe7; 32],
        0,
        code_cell_place(2, 1_700_000_010_000),
    );
    batch.put_live_code_cell(
        &reference,
        &[0xe7; 32],
        0,
        &code_cell_row(&time_version, false, &secp, 1, &[0x01; 20]),
    );
    // Index Position's code cell: block 20, created by transaction 3, whose
    // position no row states
    batch.put_cell(&[0xe8; 32], 1, &cell(position_version, None), 20);
    batch.put_cell_by_data_hash(
        &position_version,
        20,
        &[0xe8; 32],
        1,
        code_cell_place(3, 1_700_000_020_000),
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;

    let (status, detail) = get_json(&app, "/scripts/Index%20Time").await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(
        detail["versions"][0]["deployedAt"], 1_700_000_010_000i64,
        "{detail}"
    );
    assert_eq!(detail["versions"][0]["firstDeployedTxIndex"], 2, "{detail}");
    assert_eq!(
        detail["versions"][0]["deployments"][0]["deployedAt"], 1_700_000_010_000i64,
        "{detail}"
    );
    assert!(detail["history"].as_array().unwrap().is_empty(), "{detail}");

    let (status, detail) = get_json(&app, "/scripts/Index%20Position").await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    let history = detail["history"].as_array().unwrap();
    assert_eq!(history.len(), 1, "{detail}");
    assert_eq!(history[0]["event"], "deployed", "{detail}");
    assert_eq!(history[0]["txIndex"], 3, "{detail}");
    assert_eq!(history[0]["timestamp"], 1_700_000_020_000i64, "{detail}");
    assert_eq!(
        detail["versions"][0]["deployments"][0]["deployedAt"], 1_700_000_020_000i64,
        "{detail}"
    );
}

/// The first `.bit` account type deployment's Type ID (registry 14).
const FIRST_BIT_ACCOUNT: &str = "e305abb02155db4393497ac45377808b7210bee5a0fe9b28f3e793d35714fec2";

/// The first `.bit` account deployment's last binary, `.bit Account`'s (by the lineage of `.bit
/// Account`'s registered Type ID, which deployed it at block 4,872,287).
const BIT_ACCOUNT_BINARY: &str = "1c2884360ad0a0e25867c841985aa6761a6685c6a197f5195c4f2e1ab09cf083";
/// `.bit Account`'s registered Type ID reference.
const BIT_ACCOUNT_TYPE_ID: &str =
    "4f170a048198408f4f4d36bdbcddcebe7a0ae85244d3ab08fd40a80cbfc70918";
/// The declared block.
const FIRST_BIT_ACCOUNT_RETIRED_AT: i64 = 4_919_802;

/// A mainnet store as the indexer leaves it at `synced` for the first `.bit` account
/// deployment: the bundled registry imported; the version rows the Type ID lineage leaves for
/// the binaries its code cell held (`63fa1a6a…`, no family; `.bit Account`'s `1c288436…`, also
/// deployed under `.bit Account`'s own Type ID), so the reference is an observed native Type ID
/// as on mainnet; its 138 type cells (65 live). Past the declared block the reference is bound
/// to nothing and the declaring family's row holds what the rollup counts; below it, it is
/// bound to `.bit Account`'s binary and the declaring family holds nothing.
fn first_bit_account_store_at(synced: i64) -> Arc<CkbadgerStore> {
    let store = test_store();
    run_label_import_bundled(store.as_ref(), "mainnet").unwrap();
    let reference = hex::decode(FIRST_BIT_ACCOUNT).unwrap();
    let account_binary = hex::decode(BIT_ACCOUNT_BINARY).unwrap();
    let first_binary =
        hex::decode("63fa1a6a2c90f5ffd4557f4668b51acaebc86cefcc88ad1f105a5bdf7bcdd853").unwrap();
    store
        .put_script_version(
            &first_binary,
            &ScriptVersionInfo {
                version_hash: first_binary.clone(),
                type_id_deployments: vec![
                    (reference.clone(), 4_854_213),
                    (reference.clone(), 4_860_778),
                    (reference.clone(), 4_861_632),
                ],
                ..Default::default()
            },
        )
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
                    (hex::decode(BIT_ACCOUNT_TYPE_ID).unwrap(), 4_872_287),
                ],
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_version_by_family_direct("bit-account", &account_binary)
        .unwrap();
    let mut account = store.get_script_family("bit-account").unwrap().unwrap();
    account.versions_count += 1;
    store
        .put_script_family_direct("bit-account", &account)
        .unwrap();
    store
        .put_script_reference_info_direct(
            1,
            &reference,
            &ScriptReferenceInfo {
                reference_hash: reference.clone(),
                hash_type: 1,
                type_cells_count: 138,
                type_live_cells_count: 65,
                type_capacity_sum: 1_775_499_940_000,
                type_owned_capacity_sum: 1_775_499_940_000,
                type_used_capacity_sum: 1_702_100_000_000,
                type_owned_knowledge_sum: 1_702_100_000_000,
                ..Default::default()
            },
        )
        .unwrap();
    if synced >= FIRST_BIT_ACCOUNT_RETIRED_AT {
        let mut family = store
            .get_script_family("bit-account-first-deployment")
            .unwrap()
            .expect("the bundled registry declares the family");
        family.cells_count = 138;
        family.live_cells_count = 65;
        family.type_cells_count = 138;
        family.owned_capacity_sum = 1_775_499_940_000;
        family.owned_knowledge_sum = 1_702_100_000_000;
        store
            .put_script_family_direct("bit-account-first-deployment", &family)
            .unwrap();
    } else {
        // below the block its Type ID code cell is live, holding `.bit Account`'s binary (a
        // placeholder outpoint and lock), and the reference is bound to that binary
        store
            .put_script_reference_to_version_direct(1, &reference, &account_binary)
            .unwrap();
        let mut batch = StoreBatch::new(store.as_ref());
        batch.put_live_code_cell(
            &reference,
            &[0xe3; 32],
            0,
            &code_cell_row(
                &account_binary,
                true,
                &default_lock_code_hash(),
                1,
                &[0xe3; 20],
            ),
        );
        batch.commit().unwrap();
    }
    store.update_sync_tip(synced, &[0x5a; 32], 0).unwrap();
    store
}

/// [`first_bit_account_store_at`] at the node's tip when it was read, past the declared block.
fn first_bit_account_store() -> Arc<CkbadgerStore> {
    first_bit_account_store_at(21_107_598)
}

async fn get_ok(app: &axum::Router, uri: &str) -> serde_json::Value {
    let response = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(status, StatusCode::OK, "{uri}: {json}");
    json
}

/// Registry 14 (R17, D3): the first `.bit` account type deployment, a retired Type ID the
/// registry declares as a script of its own, is a script page and a row of the scripts list.
/// Its page answers with its reference (retired, its 65 live cells) and no version, its usage
/// with what the rollup counted; the list holds it (no version, a type script, its reference
/// retired) beside the families with versions, and still hides the two pseudo families, Type
/// ID and Zero Lock; a search by its reference's prefix finds it.
#[tokio::test]
async fn a_declared_retired_type_id_is_a_script_page_and_a_list_row() {
    let app = create_router(test_config(first_bit_account_store())).await;
    let page = get_ok(
        &app,
        "/api/v1/scripts/.bit%20Account%20(first%20deployment)",
    )
    .await;
    assert_eq!(page["familyId"], "bit-account-first-deployment", "{page}");
    assert_eq!(page["versionsCount"], 0, "{page}");
    assert_eq!(page["versions"], serde_json::json!([]), "{page}");
    assert_eq!(page["liveCellsCount"], 65, "{page}");
    assert_eq!(page["cellsCount"], 138, "{page}");
    assert_eq!(page["scriptKind"], "type", "{page}");
    let references = page["references"].as_array().unwrap();
    assert_eq!(references.len(), 1, "{page}");
    assert_eq!(
        references[0]["referenceHash"],
        format!("0x{FIRST_BIT_ACCOUNT}")
    );
    assert_eq!(references[0]["hashType"], "type");
    assert_eq!(references[0]["liveCellsCount"], 65);
    assert!(references[0]["currentVersionHash"].is_null(), "{page}");
    assert_eq!(references[0]["custody"]["class"], "retired", "{page}");
    let usage = get_ok(
        &app,
        "/api/v1/scripts/.bit%20Account%20(first%20deployment)/usage",
    )
    .await;
    assert_eq!(usage["liveCellsCount"], 65, "{usage}");
    assert_eq!(usage["byDeployment"], serde_json::json!([]), "{usage}");
    let list = get_ok(&app, "/api/v1/scripts?limit=100").await;
    let rows = list["data"].as_array().unwrap();
    let ids: Vec<&str> = rows
        .iter()
        .map(|row| row["familyId"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"bit-account-first-deployment"), "{ids:?}");
    assert!(ids.contains(&"bit-account"), "{ids:?}");
    assert!(
        !ids.contains(&"type-id") && !ids.contains(&"zero-lock"),
        "the pseudo families stay out: {ids:?}"
    );
    let row = rows
        .iter()
        .find(|row| row["familyId"] == "bit-account-first-deployment")
        .unwrap();
    assert_eq!(row["versionsCount"], 0, "{row}");
    assert_eq!(row["scriptKind"], "type", "{row}");
    assert_eq!(row["liveCellsCount"], 65, "{row}");
    let classes: Vec<&str> = row["codeClasses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|class| class["class"].as_str().unwrap())
        .collect();
    assert_eq!(classes, ["retired"], "{row}");
    let found = get_ok(
        &app,
        &format!("/api/v1/scripts?search=0x{}", &FIRST_BIT_ACCOUNT[..8]),
    )
    .await;
    let found: Vec<&str> = found["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["familyId"].as_str().unwrap())
        .collect();
    assert_eq!(found, ["bit-account-first-deployment"]);
}

/// Registry 14 (R17): from the declared block on, a declared retired Type ID's history is its
/// family's: the family's capacity chart, and its bucket of the most-utilized chart; family a,
/// whose binary the copy's code cell held, does not list the reference. Each reads the family
/// membership at the store's synced block.
#[tokio::test]
async fn a_declared_retired_type_ids_history_is_its_familys_chart() {
    let store = test_store();
    seed_block_headers_at(
        &store,
        &(0..=40)
            .map(|number| {
                let timestamp = if number == 40 {
                    utc_ms("2024-01-17T02:00:00Z")
                } else if number >= 31 {
                    utc_ms("2024-01-16T02:00:00Z") + (number - 31) * 1000
                } else {
                    utc_ms("2024-01-15T02:00:00Z") + number * 1000
                };
                (number, timestamp)
            })
            .collect::<Vec<_>>(),
    );
    let reference = compute_script_hash(&ckbadger_store::keys::TYPE_ID_CODE_HASH, 1, &[0x34; 32]);
    // family a: its binary, registered by a's own Type ID, once deployed under the copy too
    let binary = vec![0x81; 32];
    store
        .put_script_version(
            &binary,
            &ScriptVersionInfo {
                version_hash: binary.clone(),
                family_id: Some("a".into()),
                name: Some("A".into()),
                registered_references: vec![(vec![0x51; 32], 1)],
                canonical_reference_hash: Some(vec![0x51; 32]),
                canonical_hash_type: Some(1),
                type_id_deployments: vec![(vec![0x51; 32], 5), (reference.clone(), 10)],
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_version_by_family_direct("a", &binary)
        .unwrap();
    store
        .put_script_family_direct(
            "a",
            &ScriptFamilyInfo {
                family_id: "a".into(),
                name: "A".into(),
                versions_count: 1,
                ..Default::default()
            },
        )
        .unwrap();
    store.put_script_family_name_direct("A", "a").unwrap();
    store
        .put_script_family_direct(
            "first",
            &ScriptFamilyInfo {
                family_id: "first".into(),
                name: "First".into(),
                retired_type_id: Some(ckbadger_store::types::RetiredTypeId {
                    reference_hash: reference.clone(),
                    retired_at_block: 30,
                }),
                cells_count: 4,
                type_cells_count: 4,
                live_cells_count: 2,
                owned_capacity_sum: 800,
                owned_knowledge_sum: 500,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_family_name_direct("First", "first")
        .unwrap();
    store
        .put_script_reference_info_direct(
            1,
            &reference,
            &ScriptReferenceInfo {
                reference_hash: reference.clone(),
                hash_type: 1,
                type_cells_count: 4,
                type_live_cells_count: 2,
                type_capacity_sum: 1000,
                type_owned_capacity_sum: 800,
                type_used_capacity_sum: 600,
                type_owned_knowledge_sum: 500,
                ..Default::default()
            },
        )
        .unwrap();
    for (date, capacity, knowledge) in [(20240115, 1000, 600), (20240116, -200, -100)] {
        store
            .put_script_daily_delta(
                &reference,
                1,
                true,
                date,
                &ScriptDailyDelta {
                    owned_capacity_delta: capacity,
                    owned_knowledge_delta: knowledge,
                },
            )
            .unwrap();
    }
    store.update_sync_tip(40, &[0x5a; 32], 0).unwrap();
    let app = create_router(test_config(store)).await;
    let chart = get_ok(
        &app,
        "/api/v1/scripts/First/charts/capacity-history?from=2024-01-15&to=2024-01-16",
    )
    .await;
    assert_eq!(
        chart["data"],
        serde_json::json!([
            {"date": "2024-01-15", "values": {"occupiedCapacity": "600", "freeCapacity": "400", "capacity": "1000"}},
            {"date": "2024-01-16", "values": {"occupiedCapacity": "500", "freeCapacity": "300", "capacity": "800"}},
        ]),
        "{chart}"
    );
    let chart = get_ok(&app, "/api/v1/charts/most-utilized-scripts").await;
    for (name, expected) in [
        ("capacityShare", ["1000", "800"]),
        ("usedShare", ["600", "500"]),
    ] {
        let share = &chart[name];
        let series = share["series"].as_array().unwrap();
        let first = series
            .iter()
            .find(|series| series["label"] == "First")
            .unwrap_or_else(|| panic!("no bucket of the declared family: {chart}"));
        let key = first["key"].as_str().unwrap();
        assert_eq!(share["data"][0]["values"][key], expected[0], "{chart}");
        assert_eq!(share["data"][1]["values"][key], expected[1], "{chart}");
        assert!(
            series.iter().all(|series| series["label"] != "A"),
            "{chart}"
        );
    }
    let a = get_ok(&app, "/api/v1/scripts/A").await;
    let hash = format!("0x{}", hex::encode(&reference));
    assert!(
        a["references"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["referenceHash"] != hash),
        "{a}"
    );
}

/// Fix round, S3 and S5 (read A, findings 4 and 7): on a store synced below the declared block
/// the declaring family exists (the list's rule, D3: a family with a declaration is listed) and
/// holds none of the reference's cells: no code class, no role, no cells. A search by the
/// reference's hash does not find it: the one membership gives the reference no declared family
/// below its block (it runs `.bit Account`'s binary there). A search by its name finds it.
#[tokio::test]
async fn below_its_block_a_declared_family_is_listed_with_nothing_and_not_found_by_its_hash() {
    let app = create_router(test_config(first_bit_account_store_at(4_919_801))).await;
    let list = get_ok(&app, "/api/v1/scripts?limit=100").await;
    let row = list["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["familyId"] == "bit-account-first-deployment")
        .unwrap_or_else(|| panic!("listed: {list}"));
    assert_eq!(row["liveCellsCount"], 0, "{row}");
    assert_eq!(row["cellsCount"], 0, "{row}");
    assert_eq!(row["codeClasses"], serde_json::json!([]), "{row}");
    assert!(row["scriptKind"].is_null(), "{row}");
    let by_hash = get_ok(
        &app,
        &format!("/api/v1/scripts?search=0x{}", &FIRST_BIT_ACCOUNT[..8]),
    )
    .await;
    assert!(
        by_hash["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["familyId"] != "bit-account-first-deployment"),
        "{by_hash}"
    );
    let by_name = get_ok(&app, "/api/v1/scripts?search=first%20deployment").await;
    let found: Vec<&str> = by_name["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["familyId"].as_str().unwrap())
        .collect();
    assert_eq!(found, ["bit-account-first-deployment"]);
}

/// Fix round, P1 (read C, C1): the lookup's answer for the declared reference, whose every cell
/// links `/script/0xe305…?hashType=type`: named by its family, unresolved (it runs nothing), and
/// stating the family whose page the reference page goes to; a pseudo deployment's answer is named
/// and states no family (no family page).
#[tokio::test]
async fn the_lookup_states_the_family_of_the_declared_reference_and_none_of_a_pseudo_pair() {
    let app = create_router(test_config(first_bit_account_store())).await;
    let type_id = "0x00000000000000000000000000000000000000000000000000545950455f4944";
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/scripts/lookup")
        .header("content-type", "application/json")
        .body(Body::from(format!(
            r#"{{"scripts":[{{"codeHash":"0x{FIRST_BIT_ACCOUNT}","hashType":"type"}},{{"codeHash":"{type_id}","hashType":"type"}}]}}"#
        )))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let declared = &json[&format!("0x{FIRST_BIT_ACCOUNT}:type")];
    assert_eq!(
        declared["name"], ".bit Account (first deployment)",
        "{json}"
    );
    assert_eq!(
        declared["familyId"], "bit-account-first-deployment",
        "{json}"
    );
    assert_eq!(declared["resolutionState"], "unresolved", "{json}");
    assert!(declared["nameBy"].is_null(), "{json}");
    let pseudo = &json[&format!("{type_id}:type")];
    assert_eq!(pseudo["name"], "Type ID", "{json}");
    assert!(pseudo["familyId"].is_null(), "{json}");
}

/// Fix round, P3 (read C, C4): the site's search finds the script the list shows: by its name
/// (the list's rule: a family with a declaration), and by its declared reference's hash (the one
/// naming rule: no binary resolves it, and it is named by its family past its block).
#[tokio::test]
async fn the_site_search_finds_a_declared_retired_type_ids_family_by_name_and_by_hash() {
    let app = create_router(test_config(first_bit_account_store())).await;
    let by_name = get_ok(&app, "/api/v1/search?q=first%20deployment").await;
    let scripts: Vec<&serde_json::Value> = by_name["results"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["resultType"] == "script")
        .collect();
    assert_eq!(scripts.len(), 1, "{by_name}");
    assert_eq!(
        scripts[0]["label"], "Script .bit Account (first deployment)",
        "{by_name}"
    );
    assert_eq!(
        scripts[0]["url"], "/scripts/.bit%20Account%20(first%20deployment)",
        "{by_name}"
    );
    let by_hash = get_ok(&app, &format!("/api/v1/search?q=0x{FIRST_BIT_ACCOUNT}")).await;
    let script = by_hash["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["resultType"] == "script")
        .unwrap_or_else(|| panic!("a script result: {by_hash}"));
    assert_eq!(
        script["label"], "Script .bit Account (first deployment)",
        "{by_hash}"
    );
    assert_eq!(
        script["url"],
        format!("/script/0x{FIRST_BIT_ACCOUNT}?hashType=type"),
        "{by_hash}"
    );
}

/// Last round, C1 (read A2, finding 2): a 64-hex search that is no script (a transaction's, a
/// block's, a lock's hash: the site's commonest searches) costs what it cost before P3. It reads
/// no family row and no `script_info` row (the registry's load), counted by the store's
/// iterated-row counters as the read-budget tests count them; only a hash the cached name
/// entries mark as a declared retired Type ID reference loads the registry. A declared one still
/// finds its family (the test above).
#[tokio::test]
async fn a_hash_search_that_is_no_script_loads_no_script_registry() {
    let store = first_bit_account_store();
    let app = create_router(test_config(store.clone())).await;
    store.reset_read_call_counters();
    let not_a_script = format!("0x{}", "ab".repeat(32));
    let found = get_ok(&app, &format!("/api/v1/search?q={not_a_script}")).await;
    assert!(
        found["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["resultType"] != "script"),
        "{found}"
    );
    for cf in ["script_families", "script_info"] {
        assert_eq!(
            store.iterated_rows(cf),
            0,
            "a search by a hash that is no script walked {cf}"
        );
    }
    // the declared reference's hash is one: it loads the registry, and finds its family
    store.reset_read_call_counters();
    let declared = get_ok(&app, &format!("/api/v1/search?q=0x{FIRST_BIT_ACCOUNT}")).await;
    assert!(store.iterated_rows("script_families") > 0, "{declared}");
}

/// Last round, C1: a retired REGISTERED Type ID with no binding (`.bit Account`'s own reference
/// `0x4f170a04…` in this store: the lineage deployed a binary under it, no code cell under it is
/// live) is no script result of the site's search by hash, as before P3. P3's arm was for the
/// declared reference alone; naming any other retired reference there would load the registry
/// for every hash that is no script (its page is the family's, reached from the family).
#[tokio::test]
async fn a_retired_registered_type_id_is_no_search_hit_by_its_hash() {
    let app = create_router(test_config(first_bit_account_store())).await;
    let found = get_ok(&app, &format!("/api/v1/search?q=0x{BIT_ACCOUNT_TYPE_ID}")).await;
    assert!(
        found["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["resultType"] != "script"),
        "{found}"
    );
}

/// Last round, C2 (read A2, finding 8): `/scripts?search=` builds the family membership once, the
/// one the list's code classes are read by, and no second one for the search: a name search and a
/// hash search read the sync status (the membership's block) as often as the list with no search.
#[tokio::test]
async fn a_scripts_list_search_builds_no_second_membership() {
    let store = first_bit_account_store();
    let app = create_router(test_config(store.clone())).await;
    let mut sync_reads = Vec::new();
    for uri in [
        "/api/v1/scripts?limit=100".to_string(),
        "/api/v1/scripts?limit=100&search=first%20deployment".to_string(),
        format!(
            "/api/v1/scripts?limit=100&search=0x{}",
            &FIRST_BIT_ACCOUNT[..8]
        ),
    ] {
        store.reset_read_call_counters();
        let list = get_ok(&app, &uri).await;
        assert!(
            !list["data"].as_array().unwrap().is_empty(),
            "{uri}: {list}"
        );
        sync_reads.push(store.point_reads("sync_meta"));
    }
    assert!(sync_reads[0] > 0, "the list reads its membership's block");
    assert_eq!(
        sync_reads, [sync_reads[0]; 3],
        "no search, a name search, a hash search: one membership each"
    );
}

/// Last round, Q1 (read C2, X1): a name search answers one row a family, never the same page twice.
/// The name entries were one per named version, sorted and cut at six: ".bit Account" answered
/// one row per `.bit Account` version, all one page, and could leave out the declared family whose
/// name holds the query. Now one entry per listed family (`is_listed_family`), its row's `id` the
/// family id: ".bit Account" finds `.bit Account` and `.bit Account (first deployment)`, each once,
/// and "PW Lock" finds PW Lock once.
#[tokio::test]
async fn a_name_search_answers_one_row_a_family() {
    let app = create_router(test_config(first_bit_account_store())).await;
    let scripts_of = |found: &serde_json::Value| -> Vec<(String, String, String)> {
        found["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["resultType"] == "script")
            .map(|row| {
                (
                    row["id"].as_str().unwrap().to_string(),
                    row["label"].as_str().unwrap().to_string(),
                    row["url"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let found = get_ok(&app, "/api/v1/search?q=.bit%20Account").await;
    assert_eq!(
        scripts_of(&found),
        [
            (
                "bit-account".to_string(),
                "Script .bit Account".to_string(),
                "/scripts/.bit%20Account".to_string()
            ),
            (
                "bit-account-first-deployment".to_string(),
                "Script .bit Account (first deployment)".to_string(),
                "/scripts/.bit%20Account%20(first%20deployment)".to_string()
            ),
        ],
        "{found}"
    );
    let found = get_ok(&app, "/api/v1/search?q=PW%20Lock").await;
    assert_eq!(
        scripts_of(&found),
        [(
            "pw-lock".to_string(),
            "Script PW Lock".to_string(),
            "/scripts/PW%20Lock".to_string()
        )],
        "{found}"
    );
}

/// Closing commits, F5 (read A3): the warmup reads the family rows and no version row. Since Q1
/// the named entries come from the family rows; the version scan fed only
/// `CACHE_KEY_SCRIPT_VERSIONS_ALL`, a key nothing read, and it is gone with its key.
#[tokio::test]
async fn the_warmup_reads_no_script_version_row() {
    let store = first_bit_account_store();
    let state = test_app_state(test_config(store.clone()));
    store.reset_read_call_counters();
    ckbadger_api::dispatch_initial_warmup(state, false).await;
    assert!(store.iterated_rows("script_families") > 0, "the warmup ran");
    assert_eq!(
        store.iterated_rows("script_versions"),
        0,
        "the warmup walked the version rows"
    );
}
