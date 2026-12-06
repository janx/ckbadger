use crate::common::*;

fn seed_tx(batch: &mut StoreBatch<'_>, hash: &[u8], block: i64, index: i32) {
    seed_tx_at_time(batch, hash, block, index, 1_700_000_000_000 + block);
}

/// [`seed_tx`] with the transaction's (block) time.
fn seed_tx_at_time(
    batch: &mut StoreBatch<'_>,
    hash: &[u8],
    block: i64,
    index: i32,
    timestamp: i64,
) {
    batch.put_tx_hash_map(hash, block, index);
    batch.put_tx_index(
        block,
        index,
        &TxIndexEntry {
            tx_hash: hash.try_into().unwrap(),
            is_cellbase: false,
            timestamp,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 200,
            cycles: None,
            semantic_tags: 0,
        },
    );
}

/// The hash type a fixture's script runs by: its code hash's registered pair
/// (the protocol registry's first pair with that code hash), `type` for a code
/// hash the registry does not know (resync/protocol-pairs: Spore and Cluster
/// deployments are data1 deployments).
fn registered_type(code: &[u8]) -> u8 {
    let network = ckbadger_indexer::parser::registry::Network::Mainnet;
    ckbadger_indexer::parser::registry::PROTOCOL_REGISTRY
        .protocol_pairs_on(network)
        .filter(|((hash, _), _)| *hash == code)
        .map(|((_, hash_type), _)| hash_type)
        .min()
        .unwrap_or(1)
}

fn cell(id: &[u8], capacity: i64, owner: u8) -> LiveCellInfo {
    let code = [0x41; 32];
    let args = vec![owner; 20];
    let type_code = [0x42; 32];
    LiveCellInfo {
        capacity,
        lock_code_hash: code,
        lock_hash_type: 1,
        lock_args: args,
        type_code_hash: Some(type_code),
        type_hash_type: Some(1),
        type_args: Some(id.to_vec()),
        data_size: 0,
        udt_amount: None,
        data_hash: Some([0; 32]),
    }
}

fn history_fixture() -> (Arc<CkbadgerStore>, Vec<u8>) {
    history_fixture_with_corrupt_script(None)
}

fn history_fixture_with_corrupt_script(corrupt: Option<&str>) -> (Arc<CkbadgerStore>, Vec<u8>) {
    let store = test_store();
    let id = vec![0x44; 20];
    let mint = vec![0x51; 32];
    let transfer = vec![0x52; 32];
    let orphan = vec![0x53; 32];
    let mut batch = StoreBatch::new(&store);
    batch.put_identity(
        &id,
        &IdentityEntry {
            unread: None,
            standard: IdentityStandard::DidCkb,
            owner_lock_hash: Some(cell(&id, 320_00000000, 2).lock_script_hash().to_vec()),
            name: None,
            is_live: true,
            created_at_block: 100,
            created_at_tx: mint.clone(),
            extra: IdentityExtra::DidCkb,
        },
    );
    batch.put_item_outpoint(ckbadger_store::ItemById::DidCkb, &mint, 0, &id);
    batch.put_item_outpoint(ckbadger_store::ItemById::DidCkb, &transfer, 0, &id);
    // Each output's lifecycle action, as the indexer records it for an identity
    // (the versions route states it: fix round, READ-M M4).
    batch.put_item_action(
        ckbadger_store::ItemById::DidCkb,
        &id,
        &mint,
        0,
        AssetAction::Mint,
    );
    batch.put_item_action(
        ckbadger_store::ItemById::DidCkb,
        &id,
        &transfer,
        0,
        AssetAction::Transfer,
    );
    // Consumed by `transfer`, indexed at (100, 2) below.
    batch.put_consumed_cell(&mint, 0, &cell(&id, 307_00000000, 1), 100, 100, 2);
    let mut current = cell(&id, 320_00000000, 2);
    match corrupt {
        Some("lock") => current.lock_args[0] ^= 1,
        // the transfer's cell holds another document: four bytes of data, its
        // data hash another (an empty cell's data hash is served as zero);
        // written once, as its own out point's only payload (third fix round,
        // READ-M3 M3-8 e: a second `put_cell` overwrote the append-only payload)
        Some("data") => {
            current.data_size = 4;
            current.data_hash = Some([0x9d; 32]);
        }
        None => {}
        Some(other) => panic!("invalid fixture corruption {other}"),
    }
    batch.put_cell(&transfer, 0, &current, 100);
    seed_tx(&mut batch, &mint, 100, 1);
    seed_tx(&mut batch, &transfer, 100, 2);
    // Immutable payload left by a reorg has no canonical reverse index/marker.
    batch
        .put_cell_payload_by_outpoint(&orphan, 0, &cell(&id, 999_00000000, 3))
        .unwrap();
    batch.commit().unwrap();
    (store, id)
}

#[tokio::test]
async fn cell_versions_exact_same_block_order_capacity_and_current_owner() {
    let (store, id) = history_fixture();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/cell-versions",
            hex::encode(&id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    capture_producer("did-cell-versions", &json);
    assert_eq!(json["total"], 2);
    assert_eq!(json["data"][0]["capacity"], "30700000000");
    assert_eq!(json["data"][1]["capacity"], "32000000000");
    assert_eq!(json["data"][0]["txIndex"], 1);
    assert_eq!(json["data"][1]["txIndex"], 2);
    assert_eq!(json["data"][0]["isLive"], false);
    assert_eq!(json["data"][1]["isLive"], true);
    assert!(json["data"][1]["ownerAddress"]
        .as_str()
        .unwrap()
        .starts_with("ckb1"));
    assert_eq!(
        json["data"][1]["anatomy"],
        serde_json::json!({"capacityBytes":8,"lockBytes":53,"typeBytes":53,"dataBytes":0})
    );
    // lane exactness, part B5: each version states its free part beside the whole and the occupied, so a page
    // subtracts nothing (the pages wrote capacity − occupied)
    for version in json["data"].as_array().unwrap() {
        let int = |key: &str| -> i128 {
            version[key]
                .as_str()
                .unwrap_or_else(|| panic!("no {key}: {version}"))
                .parse()
                .unwrap()
        };
        assert_eq!(
            int("freeCapacity"),
            int("capacity") - int("occupiedCapacity"),
            "{version}"
        );
    }
}

/// Second fix round of the object lane (READ-M2 M2-7): the versions route now
/// states what made each version, so it reads each version's recorded action
/// and, for a did:ckb version whose document changed, both documents out of the
/// local CKB store reader. Each new dependency fails as the route's own
/// invariant: a missing action byte is a 500 naming the item and the
/// transaction; a did:ckb document edit whose transactions the local CKB store
/// does not hold (or an API with no such reader) is a 500 naming the store.
#[tokio::test]
async fn cell_versions_refuse_an_identity_output_with_no_recorded_action() {
    let (store, id) = history_fixture();
    // the transfer's out point is written again with no action byte, as an
    // indexer that recorded none would leave it
    let mut batch = StoreBatch::new(&store);
    batch.put_item_outpoint(ckbadger_store::ItemById::DidCkb, &[0x52; 32], 0, &id);
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/cell-versions",
            hex::encode(&id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    assert!(
        message.contains(&format!("item=0x{}", hex::encode(&id)))
            && message.contains(&format!("tx=0x{}", hex::encode([0x52; 32])))
            && message.contains("invalid identity item action bytes"),
        "{json}"
    );
}

#[tokio::test]
async fn cell_versions_of_an_edited_did_document_read_the_local_ckb_store() {
    let (store, id) = history_fixture_with_corrupt_script(Some("data"));
    // `test_config` opens an empty local CKB store: it holds neither transaction
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/cell-versions",
            hex::encode(&id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    assert!(
        message.contains(&format!("item=0x{}", hex::encode(&id)))
            && message.contains("protocol transaction missing in CKB store"),
        "{json}"
    );
}

/// Third fix round of the object lane (READ-M3 M3-8 e): an API with no local CKB
/// store reader cannot read the two documents of an edit, and says so, naming
/// the reader, the edit's transaction and the version it reads first (the
/// document before the edit, the mint's output).
#[tokio::test]
async fn cell_versions_of_an_edited_did_document_need_the_local_ckb_store_reader() {
    let (store, id) = history_fixture_with_corrupt_script(Some("data"));
    // `test_app_state` opens no CKB store reader
    let app = create_router_with_state(test_app_state(test_config(store))).await;
    let (status, json) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/cell-versions",
            hex::encode(&id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    assert!(
        message.contains(&format!("item=0x{}", hex::encode(&id)))
            && message.contains(&format!("transaction=0x{}", hex::encode([0x52; 32])))
            && message.contains("protocol data requires local CKB RocksDB reader")
            && message.contains(&format!("0x{}:0", hex::encode([0x51; 32]))),
        "{json}"
    );
}

/// Lane B carry-over 4(b): a cell's data hash is the one a script references
/// (CKB's `calc_data_hash`): 32 zero bytes for empty data, as the cell page
/// serves it — not the blake2b of zero bytes the payload stores for every
/// empty cell. The fixture's payloads carry the indexer's stored value.
#[tokio::test]
async fn cell_versions_serve_the_zero_data_hash_of_an_empty_cell() {
    let (store, id) = history_fixture();
    let stored_empty_hash: [u8; 32] = ckb_hash::blake2b_256([]);
    assert_ne!(stored_empty_hash, [0; 32]);
    let (mint, transfer) = (vec![0x51; 32], vec![0x52; 32]);
    let mut batch = StoreBatch::new(&store);
    let mut consumed = cell(&id, 307_00000000, 1);
    consumed.data_hash = Some(stored_empty_hash);
    let mut current = cell(&id, 320_00000000, 2);
    current.data_hash = Some(stored_empty_hash);
    // Consumed by `transfer`, which `history_fixture` indexes at (100, 2).
    batch.put_consumed_cell(&mint, 0, &consumed, 100, 100, 2);
    batch.put_cell(&transfer, 0, &current, 100);
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/cell-versions",
            hex::encode(&id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let zero = format!("0x{}", "00".repeat(32));
    assert_eq!(json["data"][0]["dataHash"], zero.as_str(), "{json}");
    assert_eq!(json["data"][1]["dataHash"], zero.as_str(), "{json}");
}

#[tokio::test]
async fn did_detail_has_current_canonical_outpoint() {
    let (store, id) = history_fixture();
    seed_creating_headers(&store);
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!("/assets/identities/did/items/0x{}", hex::encode(&id)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["txHash"], format!("0x{}", hex::encode([0x52; 32])));
    assert_eq!(json["outputIndex"], 0);
}

#[tokio::test]
async fn cell_versions_reject_dangling_reverse_index() {
    let (store, id) = history_fixture();
    let mut batch = StoreBatch::new(&store);
    batch.put_item_outpoint(ckbadger_store::ItemById::DidCkb, &[0x61; 32], 0, &id);
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/cell-versions",
            hex::encode(id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .contains("canonical marker"),
        "{json}"
    );
}

#[tokio::test]
async fn did_protocol_reads_original_local_cbor_and_rejects_missing_node() {
    use ckb_types::{
        bytes::Bytes,
        core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder},
        packed,
        prelude::*,
    };
    let id = vec![0x11; 20];
    let mut raw = 0u32.to_le_bytes().to_vec();
    // union0 + table(document Bytes, absent local_id), document = {alsoKnownAs:[at://alice.test]}.
    let cbor = hex::decode("a16b616c736f4b6e6f776e4173816f61743a2f2f616c6963652e74657374").unwrap();
    let total = 16 + cbor.len();
    raw.extend((total as u32).to_le_bytes());
    raw.extend(12u32.to_le_bytes());
    raw.extend((total as u32).to_le_bytes());
    raw.extend((cbor.len() as u32).to_le_bytes());
    raw.extend(&cbor);
    let mut payload = cell(&id, 320_00000000, 1);
    payload.data_size = raw.len() as i32;
    payload.data_hash = Some(ckb_hash::blake2b_256(&raw).to_vec().try_into().unwrap());
    let lock = packed::Script::new_builder()
        .code_hash(packed::Byte32::from_slice(&payload.lock_code_hash).unwrap())
        .hash_type(1u8.into())
        .args(Bytes::from(payload.lock_args.clone()).pack())
        .build();
    let type_script = packed::Script::new_builder()
        .code_hash(packed::Byte32::from_slice(payload.type_code_hash.as_ref().unwrap()).unwrap())
        .hash_type(registered_type(payload.type_code_hash.as_ref().unwrap()).into())
        .args(Bytes::from(id.clone()).pack())
        .build();
    let output = packed::CellOutput::new_builder()
        .capacity((payload.capacity as u64).pack())
        .lock(lock)
        .type_(Some(type_script).pack())
        .build();
    let tx = TransactionBuilder::default()
        .output(output)
        .output_data(Bytes::from(raw.clone()).pack())
        .build();
    let hash: Vec<u8> = tx.hash().as_slice().to_vec();
    let chain = seed_ckb_chain(&[BlockBuilder::default()
        .number(100u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(tx)
        .build()]);
    let store = test_store();
    let mut batch = StoreBatch::new(&store);
    batch.put_identity(
        &id,
        &IdentityEntry {
            unread: None,
            standard: IdentityStandard::DidCkb,
            owner_lock_hash: Some(payload.lock_script_hash().to_vec()),
            name: None,
            is_live: true,
            created_at_block: 100,
            created_at_tx: hash.clone(),
            extra: IdentityExtra::DidCkb,
        },
    );
    batch.put_item_outpoint(ckbadger_store::ItemById::DidCkb, &hash, 0, &id);
    batch.put_cell(&hash, 0, &payload, 100);
    seed_tx(&mut batch, &hash, 100, 0);
    batch.commit().unwrap();
    let path = format!(
        "/assets/identities/did/items/0x{}/protocol",
        hex::encode(&id)
    );
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store.clone(),
        chain.path,
        Some(chain.cleanup),
    ))
    .await;
    let (status, json) = get_json(&app, &path).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["versions"][0]["dataHex"],
        format!("0x{}", hex::encode(raw))
    );
    assert_eq!(
        json["versions"][0]["decoded"]["document"]["alsoKnownAs"][0],
        "at://alice.test"
    );
    let mut config = test_config(store);
    config.ckb_db_path = "/nonexistent/ckbadger-asset-protocol-test".into();
    let app = create_router(config).await;
    let (status, json) = get_json(&app, &path).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .contains("local CKB RocksDB reader"),
        "{json}"
    );
}

fn mol_bytes(raw: &[u8]) -> Vec<u8> {
    let mut out = (raw.len() as u32).to_le_bytes().to_vec();
    out.extend(raw);
    out
}
fn mol_table(fields: &[Vec<u8>]) -> Vec<u8> {
    let head = 4 * (fields.len() + 1);
    let total = head + fields.iter().map(Vec::len).sum::<usize>();
    let mut out = (total as u32).to_le_bytes().to_vec();
    let mut offset = head;
    for f in fields {
        out.extend((offset as u32).to_le_bytes());
        offset += f.len()
    }
    for f in fields {
        out.extend(f)
    }
    out
}

async fn spore_genetics_fixture(pending: bool) -> axum::Router {
    spore_genetics_fixture_kind(pending, false).await
}
async fn spore_genetics_fixture_kind(pending: bool, ordinary: bool) -> axum::Router {
    spore_genetics_fixture_options(pending, if ordinary { 8 } else { 0 }, false, false).await
}
async fn spore_genetics_fixture_options(
    pending: bool,
    ordinary_count: u8,
    duplicate_traits: bool,
    extra_steps: bool,
) -> axum::Router {
    spore_genetics_fixture_seeded(
        pending,
        ordinary_count,
        duplicate_traits,
        extra_steps,
        |_| {},
    )
    .await
}
/// The genetics fixture with `seed` run on its store just before the router
/// opens it, for a test that needs rows the shared fixture does not carry.
async fn spore_genetics_fixture_seeded(
    pending: bool,
    ordinary_count: u8,
    duplicate_traits: bool,
    extra_steps: bool,
    seed: impl FnOnce(&Arc<CkbadgerStore>),
) -> axum::Router {
    spore_genetics_fixture_described(
        serde_json::json!({"dob":{"ver":0,"decoder":{"type":"code_hash","hash":"13cac78ad8482202f18f9df4ea707611c35f994375fa03ae79121312dda9925c"},"pattern":[["Face","String",0,1,"options",["Red","Blue"]]]}}),
        pending,
        ordinary_count,
        duplicate_traits,
        extra_steps,
        seed,
    )
    .await
}
/// The genetics fixture with the cluster's description `description` (the
/// cluster cell's data carries the same text).
async fn spore_genetics_fixture_described(
    description: serde_json::Value,
    pending: bool,
    ordinary_count: u8,
    duplicate_traits: bool,
    extra_steps: bool,
    seed: impl FnOnce(&Arc<CkbadgerStore>),
) -> axum::Router {
    use ckb_types::{
        bytes::Bytes,
        core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder},
        packed,
        prelude::*,
    };
    let store = test_store();
    let cluster = vec![0x77; 32];
    let mut transactions = Vec::new();
    let mut owned = 0i128;
    let mut occupied = 0i128;
    let mut batch = StoreBatch::new(&store);
    batch.put_spore(
        &cluster,
        &ObjectEntry {
            unread: None,
            standard: ObjectStandard::SporeCluster,
            collection_id: None,
            token_id: None,
            owner_lock_hash: None,
            name: Some("Genes".into()),
            description: Some(description.to_string()),
            is_live: false,
            created_at_block: 99,
            created_at_tx: vec![0x78; 32],
            extra: ObjectExtra::SporeCluster,
        },
    );
    for i in 0..8u8 {
        let ordinary = i < ordinary_count;
        let id = vec![i + 1; 32];
        let content =
            serde_json::json!({"id":u64::MAX-(i as u64),"dna":format!("{:02x}",i)}).to_string();
        let raw = mol_table(&[
            mol_bytes(if ordinary { b"text/plain" } else { b"dob/0" }),
            mol_bytes(content.as_bytes()),
            mol_bytes(&cluster),
        ]);
        let mut payload = cell(&id, 500_00000000, if i < 6 { 1 } else { 2 });
        payload.type_code_hash = Some(
            hex::decode(
                ckbadger_indexer::parser::spore::SPORE_CODE_HASH_MAINNET_V2
                    .trim_start_matches("0x"),
            )
            .unwrap()
            .try_into()
            .unwrap(),
        );
        payload.type_hash_type = Some(i16::from(registered_type(
            payload.type_code_hash.as_ref().unwrap(),
        )));
        payload.data_size = raw.len() as i32;
        payload.data_hash = Some(ckb_hash::blake2b_256(&raw).to_vec().try_into().unwrap());
        owned += i128::from(payload.capacity);
        occupied += i128::from(payload.occupied_capacity());
        let script = |code: &[u8], args: Vec<u8>| {
            packed::Script::new_builder()
                .code_hash(packed::Byte32::from_slice(code).unwrap())
                .hash_type(registered_type(code).into())
                .args(Bytes::from(args).pack())
                .build()
        };
        let output = packed::CellOutput::new_builder()
            .capacity((payload.capacity as u64).pack())
            .lock(script(&payload.lock_code_hash, payload.lock_args.clone()))
            .type_(Some(script(payload.type_code_hash.as_ref().unwrap(), id.clone())).pack())
            .build();
        let tx = TransactionBuilder::default()
            .output(output)
            .output_data(Bytes::from(raw).pack())
            .build();
        let hash = tx.hash().as_slice().to_vec();
        batch.put_spore(
            &id,
            &ObjectEntry {
                unread: None,
                standard: ObjectStandard::Spore,
                collection_id: Some(cluster.clone()),
                token_id: None,
                owner_lock_hash: Some(payload.lock_script_hash().to_vec()),
                name: None,
                description: None,
                is_live: true,
                created_at_block: 100,
                created_at_tx: hash.clone(),
                extra: ObjectExtra::Spore {
                    content_type: if ordinary { "text/plain" } else { "dob/0" }.into(),
                    content_length: content.len() as i64,
                    media_profile: SporeMediaProfile::default(),
                },
            },
        );
        batch.put_spore_by_cluster(&cluster, &id);
        batch.put_item_outpoint(ckbadger_store::ItemById::Spore, &hash, 0, &id);
        batch.put_cell(&hash, 0, &payload, 100);
        store
            .put_spore_daily_delta(
                &id,
                20231115,
                &SporeDailyDelta {
                    owned_capacity_delta: i128::from(payload.capacity),
                    owned_knowledge_delta: i128::from(payload.occupied_capacity()),
                },
            )
            .unwrap();
        seed_tx(&mut batch, &hash, 100, i as i32);
        transactions.push(tx);
    }
    for (owner, count) in [(1, 6), (2, 2)] {
        let payload = cell(&[1; 32], 1000_00000000, owner);
        batch.put_cluster_owner_count(&cluster, &payload.lock_script_hash(), count);
        batch.put_lock_script(
            &payload.lock_script_hash(),
            &ckbadger_store::types::LockScriptEntry {
                code_hash: payload.lock_code_hash.to_vec(),
                hash_type: payload.lock_hash_type,
                args: payload.lock_args,
            },
        );
    }
    batch.put_cluster_aggregate(
        &cluster,
        &ClusterAggregate {
            total_count: 8,
            live_count: 8,
            owner_count: 2,
            owned_capacity: owned,
            owned_knowledge: occupied,
            unknown_count: 8,
            ..Default::default()
        },
    );
    batch.commit().unwrap();
    store
        .put_cluster_daily_delta(
            &cluster,
            20231115,
            &ClusterDailyDelta {
                owned_capacity_delta: owned,
                owned_knowledge_delta: occupied,
            },
        )
        .unwrap();
    if extra_steps {
        let mut entry = store.get_spore(&cluster).unwrap().unwrap();
        let mut metadata: serde_json::Value =
            serde_json::from_str(entry.description.as_ref().unwrap()).unwrap();
        let step = serde_json::json!({"decoder":metadata["dob"]["decoder"],"pattern":metadata["dob"]["pattern"]});
        metadata["dob"].as_object_mut().unwrap().remove("decoder");
        metadata["dob"].as_object_mut().unwrap().remove("pattern");
        metadata["dob"]["decoders"] = serde_json::json!([step, step]);
        entry.description = Some(metadata.to_string());
        store.put_spore_direct(&cluster, &entry).unwrap();
    }

    for i in 0..8u8 {
        if pending && i == 7 {
            continue;
        }
        store
            .put_dob_decoded_direct(
                &[i + 1; 32],
                &DobDecodedEntry {
                    steps: vec![ckbadger_store::DobDecodedStep {
                        step: 0,
                        media_type: "application/json".into(),
                        size: 1,
                        hash: "00".repeat(32),
                        traits: {
                            let mut traits = vec![DobDecodedTrait {
                                name: "Face".into(),
                                value: if i % 2 == 0 {
                                    "Red".into()
                                } else {
                                    "Blue".into()
                                },
                            }];
                            if duplicate_traits {
                                traits.push(traits[0].clone());
                                traits.push(DobDecodedTrait {
                                    name: "Face".into(),
                                    value: "Shared".into(),
                                });
                            }
                            traits
                        },
                    }],
                    media_sources: vec![],
                    decoded_at: 1_700_000_000,
                },
            )
            .unwrap();
    }
    // The collection's own Cell is separate from member holdings and their reverse index.
    let mut entry = store.get_spore(&cluster).unwrap().unwrap();
    let raw = mol_table(&[
        mol_bytes(entry.name.as_ref().unwrap().as_bytes()),
        mol_bytes(entry.description.as_ref().unwrap().as_bytes()),
        vec![],
    ]);
    let code = hex::decode(
        ckbadger_indexer::parser::spore::CLUSTER_CODE_HASH_MAINNET_V2.trim_start_matches("0x"),
    )
    .unwrap();
    let mut payload = cell(&cluster, 1000_00000000, 1);
    payload.type_code_hash = Some(code.clone().try_into().unwrap());
    payload.type_hash_type = Some(i16::from(registered_type(
        payload.type_code_hash.as_ref().unwrap(),
    )));
    payload.data_size = raw.len() as i32;
    payload.data_hash = Some(ckb_hash::blake2b_256(&raw).to_vec().try_into().unwrap());
    let script = |code: &[u8], args: &[u8]| {
        packed::Script::new_builder()
            .code_hash(packed::Byte32::from_slice(code).unwrap())
            .hash_type(registered_type(code).into())
            .args(Bytes::copy_from_slice(args).pack())
            .build()
    };
    let cluster_tx = TransactionBuilder::default()
        .output(
            packed::CellOutput::new_builder()
                .capacity((payload.capacity as u64).pack())
                .lock(script(&payload.lock_code_hash, &payload.lock_args))
                .type_(Some(script(&code, &cluster)).pack())
                .build(),
        )
        .output_data(Bytes::from(raw).pack())
        .build();
    let cluster_tx_hash = cluster_tx.hash().as_slice().to_vec();
    entry.created_at_tx = cluster_tx_hash.clone();
    entry.owner_lock_hash = Some(payload.lock_script_hash().to_vec());
    entry.is_live = true;
    let mut batch = StoreBatch::new(&store);
    batch.put_spore(&cluster, &entry);
    batch.put_cell(&cluster_tx_hash, 0, &payload, 99);
    batch.put_cell_by_type(
        payload.type_script_hash().as_ref().unwrap(),
        99,
        &cluster_tx_hash,
        0,
    );
    seed_tx(&mut batch, &cluster_tx_hash, 99, 0);
    batch.commit().unwrap();
    let chain = seed_ckb_chain(&[
        BlockBuilder::default()
            .number(99u64.pack())
            .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
            .transaction(cluster_tx)
            .build(),
        BlockBuilder::default()
            .number(100u64.pack())
            .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
            .transactions(transactions)
            .build(),
    ]);
    // A synced store has a header for every block from genesis to its tip
    // (`seed_tx` stamps transactions at 1_700_000_000_000 + block).
    let headers: Vec<(i64, i64)> = (0..=100).map(|n| (n, 1_700_000_000_000 + n)).collect();
    seed_block_headers_at(&store, &headers);
    seed(&store);
    create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path,
        Some(chain.cleanup),
    ))
    .await
}

/// A legacy (molecule) DOB/0 pattern: one trait `name` whose one value is
/// `width` raw bytes (`describe_molecule`'s layout).
fn legacy_dob_pattern(name: &str, width: u8) -> String {
    let mut name_bytes = (name.len() as u32).to_le_bytes().to_vec();
    name_bytes.extend(name.as_bytes());
    let schema = mol_table(&[vec![width], vec![]]);
    let group = mol_table(&[name_bytes, mol_table(&[schema])]);
    hex::encode(mol_table(&[group]))
}

const JSON_DOB0: &str = "0x13cac78ad8482202f18f9df4ea707611c35f994375fa03ae79121312dda9925c";
const LEGACY_DOB0: &str = "0xb82abd59ade361a014f0abb692f71b0feb880693c3ccb95b9137b73551d872ce";

/// The cluster's insights and its spore 0x01…'s genetics (one byte of DNA)
/// with the cluster's description `description`: both must answer 200; their
/// `currentPattern`s.
async fn current_patterns(
    description: serde_json::Value,
) -> (serde_json::Value, serde_json::Value) {
    let app = spore_genetics_fixture_described(description, false, 0, false, false, |_| {}).await;
    let path = format!("/spore/clusters/0x{}/insights", hex::encode([0x77; 32]));
    let (status, insights) = get_json(&app, &path).await;
    assert_eq!(status, StatusCode::OK, "{path}: {insights}");
    let path = format!("/spore/objects/0x{}/genetics", hex::encode([1; 32]));
    let (status, genetics) = get_json(&app, &path).await;
    assert_eq!(status, StatusCode::OK, "{path}: {genetics}");
    (
        insights["currentPattern"].clone(),
        genetics["currentPattern"].clone(),
    )
}

/// R4 (lane J, J3): a cluster's description is its creator's bytes. A `dob`
/// the decoder's own parsers refuse — a version the protocol does not define
/// (`parse_dob_version_from_cluster`), a decoder entry `parse_decoder_steps`
/// refuses — made the cluster's insights and every one of its spores'
/// genetics 500. It is now a status of its own beside `notDob` and `dob`,
/// with the parsers' reason and no steps.
#[tokio::test]
async fn a_dob_description_the_decoder_refuses_is_its_own_status() {
    for (description, needle) in [
        (
            serde_json::json!({"dob":{"ver":9,"decoder":{"type":"code_hash","hash":JSON_DOB0},"pattern":[]}}),
            "dob.ver=9",
        ),
        (
            serde_json::json!({"dob":{"ver":1,"decoders":[{"decoder":{"type":"spell","hash":JSON_DOB0},"pattern":[]}]}}),
            "unknown decoder type: spell",
        ),
    ] {
        let (insights, genetics) = current_patterns(description).await;
        for pattern in [&insights, &genetics] {
            assert_eq!(pattern["status"], "dobUnreadable", "{pattern}");
            assert!(
                pattern["reason"]
                    .as_str()
                    .is_some_and(|r| r.contains(needle)),
                "{needle}: {pattern}"
            );
            assert_eq!(pattern["steps"], serde_json::json!([]), "{pattern}");
        }
    }
}

/// R4 (lane J, J3): a step whose pattern does not parse in its decoder's
/// dialect, or whose decoder hash is not 32 bytes, says so on that step; the
/// other steps stand. Both were a 500 for the cluster's insights and its
/// spores' genetics. J6: such a step's description is `unreadable` with the
/// reason — a status of its own, kept apart from `unsupported`, which still
/// means only that the explorer describes no byte mapping for that decoder
/// binary (the fourth step here).
#[tokio::test]
async fn a_dob_step_the_decoder_cannot_describe_says_so_on_that_step() {
    let unreviewed = format!("0x{}", "11".repeat(32));
    let (insights, genetics) = current_patterns(serde_json::json!({"dob":{"ver":1,"decoders":[
        {"decoder":{"type":"code_hash","hash":JSON_DOB0},"pattern":[["Face","String",0,1,"options",["Red","Blue"]]]},
        {"decoder":{"type":"code_hash","hash":JSON_DOB0},"pattern":[["Face","String",0,1,"spell"]]},
        {"decoder":{"type":"code_hash","hash":"0x00"},"pattern":[]},
        {"decoder":{"type":"code_hash","hash":unreviewed},"pattern":[["Face","String",0,1,"options",["Red"]]]}
    ]}}))
    .await;
    for pattern in [&insights, &genetics] {
        assert_eq!(pattern["status"], "dob", "{pattern}");
        let steps = pattern["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 4, "{pattern}");
        assert_eq!(steps[0]["description"]["status"], "supported", "{pattern}");
        assert_eq!(steps[1]["description"]["status"], "unreadable", "{pattern}");
        assert!(
            steps[1]["description"]["reason"]
                .as_str()
                .is_some_and(|r| r.contains("unknown decoder rule spell")),
            "{pattern}"
        );
        assert_eq!(steps[1]["bytes"], serde_json::json!([]), "{pattern}");
        assert_eq!(steps[2]["decoderReference"]["hash"], "0x00", "{pattern}");
        assert!(steps[2]["decoderBinaryHash"].is_null(), "{pattern}");
        assert_eq!(steps[2]["description"]["status"], "unreadable", "{pattern}");
        assert!(
            steps[2]["description"]["reason"]
                .as_str()
                .is_some_and(|r| r.contains("1 bytes")),
            "{pattern}"
        );
        assert_eq!(steps[2]["bytes"], serde_json::json!([]), "{pattern}");
        assert_eq!(
            steps[3]["description"]["status"], "unsupported",
            "{pattern}"
        );
        assert!(
            steps[3]["description"]["reason"]
                .as_str()
                .is_some_and(|r| r.contains("byte mapping is not defined")),
            "{pattern}"
        );
    }
    assert_eq!(
        genetics["steps"][0]["bytes"][0]["rawHex"], "00",
        "the readable step maps this DNA: {genetics}"
    );
}

/// R4 (lane J, J3): a minter writes DNA of any length. A spore whose one byte
/// of DNA is shorter than its cluster's legacy (exact-range) pattern needs
/// made its genetics 500; the step now says why it maps no byte
/// (`dnaUnmapped`), its pattern description stands.
#[tokio::test]
async fn dna_shorter_than_an_exact_pattern_needs_says_so_on_the_step() {
    let (insights, genetics) = current_patterns(serde_json::json!({"dob":{"ver":0,
        "decoder":{"type":"code_hash","hash":LEGACY_DOB0},
        "pattern":legacy_dob_pattern("Size", 2)}}))
    .await;
    assert_eq!(
        insights["steps"][0]["description"]["status"], "supported",
        "{insights}"
    );
    assert!(insights["steps"][0]["dnaUnmapped"].is_null(), "{insights}");
    let step = &genetics["steps"][0];
    assert_eq!(step["description"]["status"], "supported", "{genetics}");
    assert_eq!(step["bytes"], serde_json::json!([]), "{genetics}");
    assert!(
        step["dnaUnmapped"]
            .as_str()
            .is_some_and(|r| r.contains("needs DNA bytes 0..2, only 1 bytes available")),
        "{genetics}"
    );
}

#[tokio::test]
async fn collection_insights_count_full_scope_and_gallery_filters_before_cursor() {
    let app = spore_genetics_fixture(false).await;
    let cluster = hex::encode([0x77; 32]);
    let (status, insights) = get_json(&app, &format!("/spore/clusters/0x{cluster}/insights")).await;
    assert_eq!(status, StatusCode::OK, "{insights}");
    capture_producer("collection-insights", &insights);
    let (status, gallery) = get_json(
        &app,
        &format!("/spore/clusters/0x{cluster}/gallery?limit=100"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{gallery}");
    assert_eq!(gallery["data"].as_array().unwrap().len(), 8);
    capture_producer("collection-gallery", &gallery);

    assert_eq!(insights["genetics"]["liveItems"], 8);
    assert_eq!(insights["genetics"]["decodedItems"], 8);
    assert_eq!(
        insights["genetics"]["traits"][0]["values"],
        serde_json::json!([{"value":"Blue","count":4},{"value":"Red","count":4}])
    );
    assert_eq!(insights["holderDistribution"][1]["items"], 2);
    assert_eq!(insights["holderDistribution"][3]["items"], 6);
    let filter = "%7B%22Face%22%3A%22Blue%22%7D";
    let url = format!("/spore/clusters/0x{cluster}/gallery?limit=1&traits={filter}");
    let (status, first) = get_json(&app, &url).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    capture_producer("collection-gallery-filtered", &first);
    assert_eq!(first["total"], 4);
    assert_eq!(first["data"][0]["dnaHex"], "0x01");
    assert_eq!(first["data"][0]["number"], (u64::MAX - 1).to_string());
    let (status, second) = get_json(
        &app,
        &format!("{url}&cursor={}", first["nextCursor"].as_str().unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(second["data"][0]["dnaHex"], "0x03");
    let (status, genetics) = get_json(
        &app,
        &format!("/spore/objects/0x{}/genetics", hex::encode([2; 32])),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{genetics}");
    capture_producer("object-genetics", &genetics);
    // lane D6's fix round (READ-D6 D3): the content's id, an integer here, is its `number`; a
    // string id would be `idText` (null here, and always sent)
    assert_eq!(genetics["number"], (u64::MAX - 1).to_string(), "{genetics}");
    assert!(
        genetics
            .get("idText")
            .is_some_and(serde_json::Value::is_null),
        "{genetics}"
    );
    assert_eq!(
        genetics["currentPattern"]["steps"][0]["bytes"][0]["rawHex"],
        "01"
    );
    assert_eq!(
        genetics["cachedVmTraits"]["originalDecoderHashRecorded"],
        false
    );
}

/// Lane D6's fix round (READ-D6 D2): search names a DOB Spore by what its content
/// and its collection state, its number read by the object route's own function (one
/// content read for the one Spore an exact hash finds), and builds no label: the page's
/// one writer names it "Genes #18,446,744,073,709,551,614", as the object's page does.
#[tokio::test]
async fn search_states_a_dob_spores_collection_and_number() {
    let app = spore_genetics_fixture(false).await;
    let id = format!("0x{}", hex::encode([2; 32]));
    let (status, json) = get_json(&app, &format!("/search?q={id}")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let spore = json["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["resultType"] == "spore")
        .unwrap_or_else(|| panic!("no spore result: {json}"));
    assert!(spore.get("label").is_none(), "{spore}");
    assert_eq!(
        spore["spore"],
        serde_json::json!({ "collectionName": "Genes", "number": (u64::MAX - 1).to_string() }),
        "{spore}"
    );
    // the object route's own answer for the same object: one number
    let (_, genetics) = get_json(&app, &format!("/spore/objects/{id}/genetics")).await;
    assert_eq!(spore["spore"]["number"], genetics["number"]);
}

/// OB-C3 (round 3, R-2): the collection's Newest rows (the gallery) showed the
/// minting block but no time, and an owner address without its lock kind.
/// Each row now carries `chainTime` — its minting block's indexed chain time
/// (ms), the clock the collection's calendar files it under (block 100's raw
/// timestamp is earlier than block 99's, so its chain time is block 99's) —
/// and the live cell's lock `lockCodeHash` with the registry's `lockKind`.
#[tokio::test]
async fn collection_gallery_rows_carry_mint_chain_time_and_owner_lock_kind() {
    let lock_code = vec![0x41; 32];
    let registered = lock_code.clone();
    let app = spore_genetics_fixture_seeded(false, 0, false, false, move |store| {
        seed_block_headers_at(store, &[(99, 1_700_000_000_500), (100, 1_700_000_000_100)]);
        seed_script_label(store, &registered, 1, "JoyID");
    })
    .await;
    let (status, gallery) = get_json(
        &app,
        &format!(
            "/spore/clusters/0x{}/gallery?limit=100",
            hex::encode([0x77; 32])
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{gallery}");
    let rows = gallery["data"].as_array().unwrap();
    assert_eq!(rows.len(), 8, "{gallery}");
    for row in rows {
        assert_eq!(row["chainTime"], "1700000000500", "{row}");
        // polish lane L's fix round (READ-L L11): beside it, the minting block's own header time,
        // what the row's "date · #block" says, so the date is the block page's (its chain time is
        // block 99's, a later clock)
        assert_eq!(row["createdAtBlock"], 100, "{row}");
        assert_eq!(row["createdBlockTimestamp"], "1700000000100", "{row}");
        assert_eq!(row["lockKind"], "JoyID", "{row}");
        assert_eq!(
            row["lockCodeHash"],
            format!("0x{}", hex::encode(&lock_code)),
            "{row}"
        );
    }
}

#[tokio::test]
async fn collection_pending_coverage_never_masquerades_as_complete_trait_frequency() {
    let app = spore_genetics_fixture(true).await;
    let cluster = hex::encode([0x77; 32]);
    let (status, json) = get_json(&app, &format!("/spore/clusters/0x{cluster}/insights")).await;
    capture_producer("collection-insights-pending", &json);
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["genetics"]["complete"], false);
    assert_eq!(json["genetics"]["pendingItems"], 1);
    assert_eq!(json["genetics"]["decodedItems"], 7);
    assert_eq!(json["genetics"]["traits"], serde_json::json!([]));
    let (status, json) = get_json(
        &app,
        &format!("/spore/clusters/0x{cluster}/gallery?traits=%7B%22Face%22%3A%22Blue%22%7D"),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{json}");
}

#[tokio::test]
async fn item_full_feeds_share_canonical_cursor_and_exact_item_capacity_context() {
    let (store, id) = history_fixture();
    seed_block_headers_at(&store, &[(100, 1_700_000_000_100)]);
    let header = store.get_block_header(100).unwrap().unwrap();
    let mut batch = StoreBatch::new(&store);
    for (index, hash, action) in [
        (1, [0x51; 32], AssetAction::Mint),
        (2, [0x52; 32], AssetAction::Transfer),
    ] {
        batch.put_tx_actions(&make_test_tx_actions(
            &cell(&id, 320_00000000, 2).lock_script_hash(),
            &hash,
            &header.hash,
            100,
            index,
            100,
            0,
        ));
        batch
            .put_raw_cf_by_name(
                ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID,
                &ckbadger_store::keys::encode_item_outpoint_by_id_key(
                    ckbadger_store::ItemById::DidCkb,
                    &id,
                    &hash,
                    0,
                ),
                &[action.compact()],
            )
            .unwrap();
    }
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let base = format!("/assets/identities/did/items/0x{}", hex::encode(&id));
    let (status, first) = get_json(&app, &format!("{base}/activity-feed?limit=1")).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    capture_producer("item-activity-feed", &first);
    assert_eq!(first["total"], 2);
    assert_eq!(first["nextCursor"], "100:2");
    assert_eq!(first["data"][0]["itemContext"]["action"], "transfer");
    assert_eq!(
        first["data"][0]["itemContext"]["createdCell"]["capacity"],
        "32000000000"
    );
    assert_eq!(
        first["data"][0]["itemContext"]["consumedCell"]["capacity"],
        "30700000000"
    );
    assert!(!first["data"][0]["participants"]
        .as_array()
        .unwrap()
        .is_empty());
    let (status, next) = get_json(&app, &format!("{base}/transactions?limit=1&cursor=100:2")).await;
    assert_eq!(status, StatusCode::OK, "{next}");
    capture_producer("item-transactions", &next);
    assert_eq!(next["total"], 2);
    assert_eq!(next["data"][0]["index"], 1);
    assert_eq!(next["data"][0]["itemContext"]["action"], "mint");
    assert!(next["data"][0]["itemContext"]["consumedCell"].is_null());
    // ID-C1: the facts behind "Updated by its owner" / "Transferred to the same
    // owner", from the two versions the row joins; a mint has no previous version.
    assert!(
        next["data"][0]["itemContext"]["versionDiff"].is_null(),
        "{next}"
    );
    let diff = &first["data"][0]["itemContext"]["versionDiff"];
    let (created, consumed) = (
        &first["data"][0]["itemContext"]["createdCell"],
        &first["data"][0]["itemContext"]["consumedCell"],
    );
    assert_eq!(
        diff["ownerChanged"],
        created["ownerLockHash"] != consumed["ownerLockHash"],
        "{first}"
    );
    assert_eq!(
        diff["dataChanged"],
        created["dataHash"] != consumed["dataHash"],
        "{first}"
    );
    assert!(
        diff["ownerChanged"].is_boolean() && diff["dataChanged"].is_boolean(),
        "{diff}"
    );
    let (status, error) = get_json(&app, &format!("{base}/activity-feed?cursor=100:3")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
}

/// An m-NFT token minted in transaction 0x71…: the token cell is output 0;
/// with `class_in_tx` the transaction also outputs its class's cell (output
/// 1, held by lock args 0x09…) and another class's cell (output 2).
async fn mnft_mint_feed_fixture(class_in_tx: bool) -> (axum::Router, Vec<u8>, Vec<u8>) {
    let store = test_store();
    let class_id = vec![0x5c; 24];
    let other_class = vec![0x5d; 24];
    let token_id = [class_id.as_slice(), &[0, 0, 0, 0]].concat();
    let mint = vec![0x71; 32];
    seed_block_headers_at(&store, &[(100, 1_700_000_000_100)]);
    let header = store.get_block_header(100).unwrap().unwrap();
    let with_type = |id: &[u8], owner: u8, type_code: u8| {
        let mut payload = cell(id, 300_00000000, owner);
        payload.type_code_hash = Some([type_code; 32]);
        payload.type_hash_type = Some(i16::from(registered_type(
            payload.type_code_hash.as_ref().unwrap(),
        )));
        payload
    };
    let token_cell = with_type(&token_id, 2, 0x42);
    let class_cell = with_type(&class_id, 9, 0x43);
    let other_class_cell = with_type(&other_class, 8, 0x43);
    let mut batch = StoreBatch::new(&store);
    batch.put_mnft(
        &token_id,
        &ObjectEntry {
            unread: None,
            standard: ObjectStandard::MnftToken,
            collection_id: Some(class_id.clone()),
            token_id: Some(token_id.clone()),
            owner_lock_hash: Some(token_cell.lock_script_hash().to_vec()),
            name: None,
            description: None,
            is_live: true,
            created_at_block: 100,
            created_at_tx: mint.clone(),
            extra: ObjectExtra::MnftToken {
                token_index: 0,
                characteristic: vec![0; 8],
                configure: 0,
                state: 0,
            },
        },
    );
    batch.put_mnft_token_outpoint(&mint, 0, &token_id);
    batch.put_cell(&mint, 0, &token_cell, 100);
    if class_in_tx {
        batch.put_mnft_class_outpoint(&mint, 1, &class_id);
        batch.put_cell(&mint, 1, &class_cell, 100);
        batch.put_mnft_class_outpoint(&mint, 2, &other_class);
        batch.put_cell(&mint, 2, &other_class_cell, 100);
    }
    batch.put_tx_hash_map(&mint, 100, 1);
    batch.put_tx_index(
        100,
        1,
        &TxIndexEntry {
            tx_hash: mint.as_slice().try_into().unwrap(),
            is_cellbase: false,
            timestamp: 1_700_000_000_100,
            inputs_count: 1,
            outputs_count: if class_in_tx { 3 } else { 1 },
            fee: 0,
            tx_size: 400,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.put_tx_actions(&make_test_tx_actions(
        &class_cell.lock_script_hash(),
        &mint,
        &header.hash,
        100,
        1,
        0,
        0,
    ));
    batch.commit().unwrap();
    (
        create_router(test_config(store)).await,
        token_id,
        class_cell.lock_script_hash().to_vec(),
    )
}

/// OB-M10 (round 3, R-4): an m-NFT item's mint row could not say which party
/// "holds the class cell". The mint row's `itemContext.classCell` now names
/// the cell of the item's own class that the mint transaction outputs — its
/// output index, lock hash and address (the participant with that lock is the
/// holder) — read from that transaction's indexed class outputs; another
/// class's cell in the same transaction is not it. A mint transaction that
/// outputs no cell of the item's class has `classCell: null`.
#[tokio::test]
async fn mnft_mint_row_names_the_class_cell_it_carries() {
    let (app, token_id, class_lock) = mnft_mint_feed_fixture(true).await;
    let base = format!("/assets/objects/items/0x{}", hex::encode(&token_id));
    for path in [
        format!("{base}/activity-feed"),
        format!("{base}/transactions"),
    ] {
        let (status, feed) = get_json(&app, &path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {feed}");
        let context = &feed["data"][0]["itemContext"];
        assert_eq!(context["action"], "mint", "{path}: {feed}");
        let class_cell = &context["classCell"];
        assert_eq!(class_cell["outputIndex"], 1, "{path}: {feed}");
        assert_eq!(
            class_cell["lockHash"],
            format!("0x{}", hex::encode(&class_lock)),
            "{path}: {feed}"
        );
        assert!(
            class_cell["address"]
                .as_str()
                .is_some_and(|a| a.starts_with("ckb1")),
            "{path}: {feed}"
        );
    }

    let (app, token_id, _) = mnft_mint_feed_fixture(false).await;
    let (status, feed) = get_json(
        &app,
        &format!(
            "/assets/objects/items/0x{}/activity-feed",
            hex::encode(&token_id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    let context = feed["data"][0]["itemContext"].as_object().unwrap();
    assert_eq!(context["action"], "mint", "{feed}");
    assert!(
        context.get("classCell").is_some_and(|cell| cell.is_null()),
        "a mint without its class cell must say so (null), not omit it: {feed}"
    );
}

/// Every `.cell` item feed row says what the transaction meant for this name,
/// computed once by the API's lifecycle classification: the name's own
/// `dotcell` actions in protocol order (`protocolActions`), or — when the tx
/// only rewrote its ring `next` pointer — which action relinked it
/// (`ringRelink`), including a rewrite the indexer recorded as an unattributed
/// `ring_relink`. Exactly one of the two is set; the frontend derives nothing.
/// A buy and re-list in one tx is two own actions and a transfer row.
#[tokio::test]
async fn dotcell_item_feed_rows_carry_protocol_action_or_ring_relink() {
    let store = test_store();
    let id = [0x4Cu8; 20];
    let item = format!("0x{}", hex::encode(id));
    let registered = "0x1111111111111111111111111111111111111111";
    let subname = "0x2222222222222222222222222222222222222222";
    let recycled = "0x3333333333333333333333333333333333333333";
    seed_block_headers_at(&store, &[(100, 1_700_000_000_100)]);
    let header = store.get_block_header(100).unwrap().unwrap();
    let dotcell = |action: &str, metadata: serde_json::Value| {
        ckbadger_store::ProtocolAction::new("dotcell", action, metadata)
    };
    let txs: Vec<([u8; 32], Vec<ckbadger_store::ProtocolAction>)> = vec![
        (
            [0x61; 32],
            vec![dotcell(
                "register",
                serde_json::json!({"id": item, "label": "ringy", "changes": ["created"]}),
            )],
        ),
        (
            [0x62; 32],
            vec![dotcell(
                "register",
                serde_json::json!({"id": registered, "relinked": item}),
            )],
        ),
        (
            [0x63; 32],
            vec![dotcell(
                "register_subname",
                serde_json::json!({"id": subname, "relinked": item}),
            )],
        ),
        (
            [0x64; 32],
            vec![dotcell(
                "recycle",
                serde_json::json!({"id": recycled, "relinked": item}),
            )],
        ),
        (
            [0x65; 32],
            vec![dotcell(
                ckbadger_indexer::db::DOTCELL_RING_RELINK_ACTION,
                serde_json::json!({"id": item, "changes": ["next"]}),
            )],
        ),
        (
            [0x66; 32],
            vec![dotcell(
                "edit_records",
                serde_json::json!({"id": item, "changes": ["records"]}),
            )],
        ),
        (
            [0x67; 32],
            vec![
                dotcell(
                    "buy",
                    serde_json::json!({"id": item, "changes": ["owner"], "price": "10000000000"}),
                ),
                dotcell(
                    "list",
                    serde_json::json!({"id": item, "changes": ["owner"], "price": "25000000000"}),
                ),
            ],
        ),
    ];
    let mut batch = StoreBatch::new(&store);
    batch.put_identity(
        &id,
        &IdentityEntry {
            unread: None,
            standard: IdentityStandard::DotCell,
            owner_lock_hash: None,
            name: Some("ringy.cell".to_string()),
            is_live: true,
            created_at_block: 100,
            created_at_tx: txs[0].0.to_vec(),
            extra: IdentityExtra::DotCell {
                label: "ringy".to_string(),
                namespace_args: [0x45; 20],
                first_byte: 3,
                expired_at: 1_900_000_000,
                owner: ckbadger_store::types::ParticipantId::LockPrefix([0x46; 20]),
                manager: ckbadger_store::types::ParticipantId::LockPrefix([0x46; 20]),
                next_id: [0; 20],
                records_hash: [0; 32],
                records: Vec::new(),
                parent_id: None,
            },
        },
    );
    for (position, (hash, actions)) in txs.iter().enumerate() {
        let index = i32::try_from(position).unwrap() + 1;
        let version = cell(&id, 320_00000000, 1);
        seed_tx(&mut batch, hash, 100, index);
        let mut tx_actions = make_test_tx_actions(
            &version.lock_script_hash(),
            hash,
            &header.hash,
            100,
            index,
            0,
            0,
        );
        tx_actions.protocol_actions = actions.clone();
        batch.put_tx_actions(&tx_actions);
        batch.put_item_outpoint(ckbadger_store::ItemById::DotCell, hash, 0, &id);
        match txs.get(position + 1) {
            // The next transaction, indexed at (100, index + 1).
            Some(_) => batch.put_consumed_cell(hash, 0, &version, 100, 100, index + 1),
            None => batch.put_cell(hash, 0, &version, 100),
        }
    }
    batch.commit().unwrap();

    let app = create_router(test_config(store)).await;
    let (status, feed) = get_json(
        &app,
        &format!("/assets/identities/dotcell/items/{item}/activity-feed?limit=20"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    capture_producer("dotcell-item-activity-feed", &feed);
    let context_of = |feed: &serde_json::Value, hash: [u8; 32]| {
        let hash = format!("0x{}", hex::encode(hash));
        feed["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["txHash"] == hash || row["hash"] == hash)
            .unwrap_or_else(|| panic!("no row for {hash}: {feed}"))["itemContext"]
            .clone()
    };
    let none = serde_json::json!([]);
    let expected = [
        (
            [0x61; 32],
            "mint",
            serde_json::json!(["register"]),
            serde_json::Value::Null,
        ),
        (
            [0x62; 32],
            "update",
            none.clone(),
            serde_json::json!({"by": "register", "byId": registered}),
        ),
        (
            [0x63; 32],
            "update",
            none.clone(),
            serde_json::json!({"by": "register_subname", "byId": subname}),
        ),
        (
            [0x64; 32],
            "update",
            none.clone(),
            serde_json::json!({"by": "recycle", "byId": recycled}),
        ),
        (
            [0x65; 32],
            "update",
            none.clone(),
            serde_json::json!({"by": "unattributed", "byId": null}),
        ),
        (
            [0x66; 32],
            "update",
            serde_json::json!(["edit_records"]),
            serde_json::Value::Null,
        ),
        (
            [0x67; 32],
            "transfer",
            serde_json::json!(["buy", "list"]),
            serde_json::Value::Null,
        ),
    ];
    assert_eq!(
        feed["data"].as_array().unwrap().len(),
        expected.len(),
        "{feed}"
    );
    for (hash, action, protocol_actions, ring_relink) in &expected {
        let context = context_of(&feed, *hash);
        assert_eq!(context["itemId"], item.as_str());
        assert_eq!(context["action"], *action, "{context}");
        assert_eq!(context["protocolActions"], *protocol_actions, "{context}");
        assert_eq!(context["ringRelink"], *ring_relink, "{context}");
        assert!(
            context["protocolActions"].as_array().unwrap().is_empty()
                != context["ringRelink"].is_null(),
            "exactly one of protocolActions / ringRelink: {context}"
        );
        // §5.1: a ring neighbour's rewrite is about another name.
        let acted_on = if ring_relink.is_null() {
            "self"
        } else {
            "neighbour"
        };
        assert_eq!(context["actedOn"], acted_on, "{context}");
    }

    // The transactions view carries the same per-item meaning.
    let (status, transactions) = get_json(
        &app,
        &format!("/assets/identities/dotcell/items/{item}/transactions?limit=20"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{transactions}");
    assert_eq!(
        context_of(&transactions, [0x65; 32])["ringRelink"],
        serde_json::json!({"by": "unattributed", "byId": null})
    );
    assert_eq!(
        context_of(&transactions, [0x66; 32])["protocolActions"],
        serde_json::json!(["edit_records"])
    );
    assert_eq!(context_of(&transactions, [0x67; 32])["action"], "transfer");

    // Polish lane M (M4): each cell version states what the transaction that
    // made it was for this name, the feed's own reading of it, by one join
    // (`createdBy` is the row's `itemContext` but its cells), so the versions
    // list and the feed name one transaction alike.
    let (status, versions) = get_json(
        &app,
        &format!("/assets/identities/dotcell/items/{item}/cell-versions"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{versions}");
    let rows = versions["data"].as_array().unwrap();
    assert_eq!(rows.len(), expected.len(), "{versions}");
    for row in rows {
        let hash: [u8; 32] = hex::decode(row["txHash"].as_str().unwrap().trim_start_matches("0x"))
            .unwrap()
            .try_into()
            .unwrap();
        let mut context = context_of(&feed, hash);
        let context = context.as_object_mut().unwrap();
        context.remove("createdCell");
        context.remove("consumedCell");
        let mut created_by = row["createdBy"].clone();
        let created_by = created_by
            .as_object_mut()
            .unwrap_or_else(|| panic!("a version states what made it: {row}"));
        assert_eq!(
            created_by.remove("neighbourActions"),
            Some(serde_json::json!([])),
            "a .cell row has no .bit neighbour actions: {row}"
        );
        assert_eq!(created_by, context, "{row}");
    }
}

/// Items of the other standards have no item-naming protocol actions:
/// `protocolActions` is empty and `ringRelink` null.
#[tokio::test]
async fn non_dotcell_item_feed_rows_have_null_protocol_action_and_ring_relink() {
    let (store, id) = history_fixture();
    seed_block_headers_at(&store, &[(100, 1_700_000_000_100)]);
    let header = store.get_block_header(100).unwrap().unwrap();
    let mut batch = StoreBatch::new(&store);
    for (index, hash, action) in [
        (1, [0x51; 32], AssetAction::Mint),
        (2, [0x52; 32], AssetAction::Transfer),
    ] {
        batch.put_tx_actions(&make_test_tx_actions(
            &cell(&id, 320_00000000, 2).lock_script_hash(),
            &hash,
            &header.hash,
            100,
            index,
            100,
            0,
        ));
        batch
            .put_raw_cf_by_name(
                ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID,
                &ckbadger_store::keys::encode_item_outpoint_by_id_key(
                    ckbadger_store::ItemById::DidCkb,
                    &id,
                    &hash,
                    0,
                ),
                &[action.compact()],
            )
            .unwrap();
    }
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, feed) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/activity-feed",
            hex::encode(&id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    for row in feed["data"].as_array().unwrap() {
        let context = row["itemContext"].as_object().unwrap();
        assert_eq!(context["protocolActions"], serde_json::json!([]), "{row}");
        assert!(context.contains_key("ringRelink"), "{row}");
        assert!(context["ringRelink"].is_null(), "{row}");
    }
}

/// Polish lane S (closing P1-3): on a `.bit` name's own page the row of its registration drew five
/// of its transaction's 31 parties, and the party the name went to was none of them. A row of an
/// item's own feed draws first the parties whose holding of the item changed. The did:ckb
/// identity's transfer, with eight parties: 0x61 to 0x66 move `1_000 + i` CKB each way and no
/// item; 0x71 gives the identity and 0x72 gets it, a shannon each. The row draws 0x71 and 0x72,
/// then the three largest CKB changes (0x64 to 0x66).
#[tokio::test]
async fn an_item_row_draws_the_parties_whose_holding_of_it_changed() {
    use ckbadger_store::types::{ItemDelta, ItemKind, ParticipantDelta, ParticipantId};
    let (store, id) = history_fixture();
    seed_block_headers_at(&store, &[(100, 1_700_000_000_100)]);
    let header = store.get_block_header(100).unwrap().unwrap();
    let transfer = [0x52; 32];
    let party = |lock: u8, ckb_delta: i128, item_deltas: Vec<ItemDelta>| ParticipantDelta {
        id: ParticipantId::Lock([lock; 32]),
        ckb_delta,
        used_delta: 0,
        tags: 0,
        item_deltas,
        roles: 0,
    };
    let identity = |negative: bool| ItemDelta {
        item_id: id.clone(),
        kind: ItemKind::Identity(IdentityStandard::DidCkb),
        magnitude: 1.into(),
        negative,
    };
    let mut actions = make_test_tx_actions(&[0x61; 32], &transfer, &header.hash, 100, 2, 0, 0);
    actions.participants = (0x61..=0x66u8)
        .map(|lock| {
            party(
                lock,
                if lock % 2 == 0 { -1 } else { 1 } * (100_000_000_000 + i128::from(lock)),
                vec![],
            )
        })
        .chain([
            party(0x71, -1, vec![identity(true)]),
            party(0x72, 1, vec![identity(false)]),
        ])
        .collect();
    let mut batch = StoreBatch::new(&store);
    batch.put_tx_actions(&make_test_tx_actions(
        &cell(&id, 320_00000000, 2).lock_script_hash(),
        &[0x51; 32],
        &header.hash,
        100,
        1,
        100,
        0,
    ));
    batch.put_tx_actions(&actions);
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, feed) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/activity-feed",
            hex::encode(&id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    let row = feed["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["txHash"] == format!("0x{}", hex::encode(transfer)))
        .unwrap_or_else(|| panic!("the transfer's row: {feed}"));
    assert_eq!(row["participantCount"], 8, "{row}");
    let drawn: Vec<&str> = row["participants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["lockHash"].as_str().unwrap())
        .collect();
    let expected: Vec<String> = [0x64u8, 0x65, 0x66, 0x71, 0x72]
        .iter()
        .map(|lock| format!("0x{}", hex::encode([*lock; 32])))
        .collect();
    assert_eq!(drawn, expected, "{row}");
}

async fn protocol_fixture(
    id: Vec<u8>,
    code: &str,
    raw: Vec<u8>,
    witnesses: Vec<Vec<u8>>,
    extra: Option<IdentityExtra>,
    lock_args: Option<Vec<u8>>,
) -> (axum::Router, Vec<u8>) {
    use ckb_types::{
        bytes::Bytes,
        core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder},
        packed,
        prelude::*,
    };
    let mut payload = cell(&id, 1000_00000000, 1);
    payload.type_code_hash = Some(
        hex::decode(code.trim_start_matches("0x"))
            .unwrap()
            .try_into()
            .unwrap(),
    );
    payload.type_hash_type = Some(i16::from(registered_type(
        payload.type_code_hash.as_ref().unwrap(),
    )));
    if let Some(args) = lock_args {
        payload.lock_args = args;
    }
    payload.data_size = raw.len() as i32;
    payload.data_hash = Some(ckb_hash::blake2b_256(&raw).to_vec().try_into().unwrap());
    let script = |code: &[u8], args: Vec<u8>| {
        packed::Script::new_builder()
            .code_hash(packed::Byte32::from_slice(code).unwrap())
            .hash_type(registered_type(code).into())
            .args(Bytes::from(args).pack())
            .build()
    };
    let output = packed::CellOutput::new_builder()
        .capacity((payload.capacity as u64).pack())
        .lock(script(&payload.lock_code_hash, payload.lock_args.clone()))
        .type_(Some(script(payload.type_code_hash.as_ref().unwrap(), id.clone())).pack())
        .build();
    let tx = TransactionBuilder::default()
        .output(output)
        .output_data(Bytes::from(raw.clone()).pack())
        .witnesses(
            witnesses
                .into_iter()
                .map(|w| Bytes::from(w).pack())
                .collect::<Vec<_>>(),
        )
        .build();
    let hash = tx.hash().as_slice().to_vec();
    let chain = seed_ckb_chain(&[BlockBuilder::default()
        .number(100u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(tx)
        .build()]);
    let store = test_store();
    let mut batch = StoreBatch::new(&store);
    if let Some(extra) = extra {
        let standard = match extra {
            IdentityExtra::DidCkb => IdentityStandard::DidCkb,
            IdentityExtra::BitCell { .. } => IdentityStandard::BitCell,
            IdentityExtra::DotBit { .. } => IdentityStandard::DotBit,
            IdentityExtra::DotCell { .. } => IdentityStandard::DotCell,
        };
        batch.put_identity_by_collection(
            ckbadger_store::types::identity_sentinel_for(standard),
            &id,
        );
        batch.put_identity(
            &id,
            &IdentityEntry {
                unread: None,
                standard,
                owner_lock_hash: if standard == IdentityStandard::DotCell {
                    None
                } else {
                    Some(payload.lock_script_hash().to_vec())
                },
                name: None,
                is_live: true,
                created_at_block: 100,
                created_at_tx: hash.clone(),
                extra,
            },
        );
        if standard == IdentityStandard::DotBit {
            batch.put_dotbit_account_outpoint(&hash, 0, &id);
            batch
                .put_raw_cf_by_name(
                    ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID,
                    &ckbadger_store::keys::encode_dotbit_outpoint_by_account_id_key(&id, &hash, 0),
                    &[AssetAction::Mint.compact()],
                )
                .unwrap()
        } else {
            let item = ckbadger_store::ItemById::of_identity(standard)
                .expect("every identity standard but .bit is an item by id");
            batch.put_item_outpoint(item, &hash, 0, &id)
        }
    } else {
        batch.put_mnft(
            &id,
            &ObjectEntry {
                unread: None,
                standard: ObjectStandard::MnftToken,
                collection_id: Some(id[..24].to_vec()),
                token_id: Some(1u32.to_be_bytes().to_vec()),
                owner_lock_hash: Some(payload.lock_script_hash().to_vec()),
                name: None,
                description: None,
                is_live: true,
                created_at_block: 100,
                created_at_tx: hash.clone(),
                extra: ObjectExtra::MnftToken {
                    token_index: 1,
                    characteristic: raw[1..9].to_vec(),
                    configure: raw[9],
                    state: raw[10],
                },
            },
        );
        batch.put_mnft_token_outpoint(&hash, 0, &id);
    }
    batch.put_cell(&hash, 0, &payload, 100);
    seed_tx(&mut batch, &hash, 100, 0);
    batch.commit().unwrap();
    (
        create_router(test_config_with_ckb_db_path(
            store.clone(),
            store,
            chain.path,
            Some(chain.cleanup),
        ))
        .await,
        hash,
    )
}

/// One version of an item's cell for [`seed_item_versions`].
struct ItemVersion {
    data: Vec<u8>,
    witness: Option<Vec<u8>>,
    protocol_actions: Vec<ckbadger_store::ProtocolAction>,
    /// The per-outpoint lifecycle action identity standards record.
    item_action: Option<AssetAction>,
}

/// Seed an item's versions the way a synced store and its node hold them:
/// version k is output 0 of its own transaction in block 100 + k, consumed by
/// version k + 1's transaction; the last is live. Every version's cell is
/// under lock args 0x01… and type `type_code` with args = `id`. Returns the
/// node chain and the version transaction hashes.
fn seed_item_versions(
    store: &Arc<CkbadgerStore>,
    item: ckbadger_store::ItemById,
    id: &[u8],
    type_code: [u8; 32],
    versions: &[ItemVersion],
) -> (TestCkbChain, Vec<Vec<u8>>) {
    let (chain, mut hashes) = seed_items_versions(store, item, &[(id, type_code, versions)]);
    (chain, hashes.remove(0))
}

/// [`seed_item_versions`] for several items in one node chain: the items'
/// versions take consecutive blocks from 100, item after item, each version
/// consumed by the next version of the same item. Returns the chain and, per
/// item, its version transaction hashes.
fn seed_items_versions(
    store: &Arc<CkbadgerStore>,
    item: ckbadger_store::ItemById,
    items: &[(&[u8], [u8; 32], &[ItemVersion])],
) -> (TestCkbChain, Vec<Vec<Vec<u8>>>) {
    use ckb_types::{
        bytes::Bytes,
        core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder},
        packed,
        prelude::*,
    };
    let script = |code: &[u8], args: &[u8]| {
        packed::Script::new_builder()
            .code_hash(packed::Byte32::from_slice(code).unwrap())
            .hash_type(registered_type(code).into())
            .args(Bytes::copy_from_slice(args).pack())
            .build()
    };
    let total: usize = items.iter().map(|(_, _, versions)| versions.len()).sum();
    let headers: Vec<(i64, i64)> = (0..100 + total as i64)
        .map(|n| (n, 1_700_000_000_000 + n))
        .collect();
    seed_block_headers_at(store, &headers);
    let mut blocks = Vec::new();
    let mut all_hashes = Vec::new();
    let mut batch = StoreBatch::new(store);
    let mut next_block = 100i64;
    for (id, type_code, versions) in items {
        let (id, type_code) = (*id, *type_code);
        let first_block = next_block;
        let mut payloads = Vec::new();
        let mut hashes = Vec::new();
        for version in versions.iter() {
            let mut payload = cell(id, 1000_00000000, 1);
            payload.type_code_hash = Some(type_code);
            payload.type_hash_type = Some(i16::from(registered_type(
                payload.type_code_hash.as_ref().unwrap(),
            )));
            payload.data_size = version.data.len() as i32;
            payload.data_hash = Some(
                ckb_hash::blake2b_256(&version.data)
                    .to_vec()
                    .try_into()
                    .unwrap(),
            );
            let tx = TransactionBuilder::default()
                .output(
                    packed::CellOutput::new_builder()
                        .capacity((payload.capacity as u64).pack())
                        .lock(script(&payload.lock_code_hash, &payload.lock_args))
                        .type_(Some(script(&type_code, id)).pack())
                        .build(),
                )
                .output_data(Bytes::from(version.data.clone()).pack())
                .witnesses(
                    version
                        .witness
                        .iter()
                        .map(|w| Bytes::from(w.clone()).pack())
                        .collect::<Vec<_>>(),
                )
                .build();
            hashes.push(tx.hash().as_slice().to_vec());
            blocks.push(
                BlockBuilder::default()
                    .number((next_block as u64).pack())
                    .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
                    .transaction(tx)
                    .build(),
            );
            payloads.push(payload);
            next_block += 1;
        }
        for (k, version) in versions.iter().enumerate() {
            let (hash, block) = (&hashes[k], first_block + k as i64);
            seed_tx(&mut batch, hash, block, 0);
            let header = store.get_block_header(block).unwrap().unwrap();
            let mut actions = make_test_tx_actions(
                &payloads[k].lock_script_hash(),
                hash,
                &header.hash,
                block,
                0,
                0,
                0,
            );
            actions.protocol_actions = version.protocol_actions.clone();
            batch.put_tx_actions(&actions);
            batch.put_item_outpoint(item, hash, 0, id);
            if let Some(action) = version.item_action {
                batch
                    .put_raw_cf_by_name(
                        ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID,
                        &ckbadger_store::keys::encode_item_outpoint_by_id_key(item, id, hash, 0),
                        &[action.compact()],
                    )
                    .unwrap();
            }
            match hashes.get(k + 1) {
                // The next version's transaction, indexed at (block + 1, 0).
                Some(_) => batch.put_consumed_cell(hash, 0, &payloads[k], block, block + 1, 0),
                None => batch.put_cell(hash, 0, &payloads[k], block),
            }
        }
        all_hashes.push(hashes);
    }
    batch.commit().unwrap();
    (seed_ckb_chain(&blocks), all_hashes)
}

/// A `.cell` records payload holding one `profile.email` record.
fn dotcell_email_records(email: &str) -> Vec<u8> {
    let mut out = 1u16.to_le_bytes().to_vec();
    out.push(13);
    out.extend(b"profile.email");
    out.push(0);
    out.extend((email.len() as u16).to_le_bytes());
    out.extend(email.as_bytes());
    out.extend(300u32.to_le_bytes());
    out
}

/// ID-DC4 (round 3, R-5): the manager card's "made the last two record
/// edits" had no fact behind it. The `.cell` `/protocol` response — which
/// already decodes every version of the name — now carries `recordEdits`:
/// how many record edits the name's history holds (transactions the indexer
/// classified `edit_records` for it) and who made the newest: the manager
/// named by the version each edit consumed (the authority over records),
/// with how many of the newest edits in a row that party made. Here manager
/// 0x62… made one edit, handed the name to 0x63… (`edit_manager`, not a
/// record edit), and 0x63… made the last two. The four transitions'
/// classifications are one `activities` read (delta review D2).
#[tokio::test]
async fn dotcell_protocol_names_who_made_the_last_record_edits() {
    use ckbadger_indexer::parser::DotCellParser;
    let id = DotCellParser::derive_id("alice").to_vec();
    let item = format!("0x{}", hex::encode(&id));
    let owner = [0x61u8; 20];
    let (first_manager, second_manager) = ([0x62u8; 20], [0x63u8; 20]);
    let version = |email: &str, manager: [u8; 20], action: &str, changes: &[&str]| {
        let records = dotcell_email_records(email);
        let mut data = vec![3];
        data.extend(DotCellParser::records_hash(&records));
        data.extend([0; 20]);
        data.extend(&1_900_000_000u64.to_le_bytes()[..5]);
        data.extend(owner);
        data.extend(manager);
        data.extend(b"alice");
        ItemVersion {
            data,
            witness: Some(mol_table(&[vec![], vec![], mol_bytes(&records)])),
            protocol_actions: vec![ckbadger_store::ProtocolAction::new(
                "dotcell",
                action,
                serde_json::json!({"id": item, "label": "alice", "changes": changes}),
            )],
            item_action: None,
        }
    };
    let versions = [
        version("a@x", first_manager, "register", &["created"]),
        version("b@x", first_manager, "edit_records", &["records"]),
        version("b@x", second_manager, "edit_manager", &["manager"]),
        version("c@x", second_manager, "edit_records", &["records"]),
        version("d@x", second_manager, "edit_records", &["records"]),
    ];
    let store = test_store();
    let (chain, hashes) = seed_item_versions(
        &store,
        ckbadger_store::ItemById::DotCell,
        &id,
        [0x41; 32],
        &versions,
    );
    let last = versions.last().unwrap();
    let mut batch = StoreBatch::new(&store);
    batch.put_identity(
        &id,
        &IdentityEntry {
            unread: None,
            standard: IdentityStandard::DotCell,
            owner_lock_hash: None,
            name: Some("alice.cell".into()),
            is_live: true,
            created_at_block: 100,
            created_at_tx: hashes[0].clone(),
            extra: IdentityExtra::DotCell {
                label: "alice".into(),
                namespace_args: [0x45; 20],
                first_byte: 3,
                expired_at: 1_900_000_000,
                owner: ckbadger_store::types::ParticipantId::LockPrefix(owner),
                manager: ckbadger_store::types::ParticipantId::LockPrefix(second_manager),
                next_id: [0; 20],
                records_hash: last.data[1..33].try_into().unwrap(),
                records: vec![],
                parent_id: None,
            },
        },
    );
    batch.commit().unwrap();
    let counters = store.clone();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path,
        Some(chain.cleanup),
    ))
    .await;
    counters.reset_read_call_counters();
    let (status, json) =
        get_json(&app, "/assets/identities/dotcell/items/alice.cell/protocol").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        counters.multi_gets(ckbadger_store::CF_TX_ACTIONS),
        1,
        "one activities read for every transition"
    );
    let edits = &json["recordEdits"];
    assert_eq!(edits["count"], 3, "{edits}");
    assert_eq!(
        edits["last"]["editor"]["hashPrefix"],
        format!("0x{}", hex::encode(second_manager)),
        "{edits}"
    );
    assert_eq!(edits["last"]["editorRun"], 2, "{edits}");
    assert_eq!(
        edits["last"]["txHash"],
        format!("0x{}", hex::encode(&hashes[4])),
        "{edits}"
    );
    assert_eq!(edits["last"]["blockNumber"], 104, "{edits}");
}

/// A did:ckb cell's data: union 0 + table(document Bytes, local_id Bytes).
fn did_data(document: &serde_json::Value) -> Vec<u8> {
    let mut cbor = Vec::new();
    ciborium::into_writer(document, &mut cbor).unwrap();
    let mut raw = 0u32.to_le_bytes().to_vec();
    raw.extend(mol_table(&[mol_bytes(&cbor), mol_bytes(b"local-1")]));
    raw
}

/// A did:ckb item whose document went from `first` to `second`, served with
/// its node chain.
async fn did_two_version_app(
    first: serde_json::Value,
    second: serde_json::Value,
) -> (axum::Router, Vec<u8>) {
    let id = vec![0x2d; 20];
    let versions = [
        ItemVersion {
            data: did_data(&first),
            witness: None,
            protocol_actions: vec![],
            item_action: Some(AssetAction::Mint),
        },
        ItemVersion {
            data: did_data(&second),
            witness: None,
            protocol_actions: vec![],
            item_action: Some(AssetAction::Update),
        },
    ];
    let store = test_store();
    let (chain, hashes) = seed_item_versions(
        &store,
        ckbadger_store::ItemById::DidCkb,
        &id,
        [0x42; 32],
        &versions,
    );
    let mut batch = StoreBatch::new(&store);
    batch.put_identity(
        &id,
        &IdentityEntry {
            unread: None,
            standard: IdentityStandard::DidCkb,
            owner_lock_hash: Some(cell(&id, 1000_00000000, 1).lock_script_hash().to_vec()),
            name: None,
            is_live: true,
            created_at_block: 100,
            created_at_tx: hashes[0].clone(),
            extra: IdentityExtra::DidCkb,
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path,
        Some(chain.cleanup),
    ))
    .await;
    (app, id)
}

/// ID-C1 (round 3, R-11): a did:ckb feed row could not say "Handle changed".
/// Every row that joins two versions now carries `versionDiff.handleChanged`:
/// whether the documents' handle (`alsoKnownAs`) differs, read by the one
/// did:ckb document decoder `/protocol` uses. A document update that keeps the
/// handle is `false`; the mint row (no predecessor) has no `versionDiff`.
#[tokio::test]
async fn did_feed_rows_say_whether_the_handle_changed() {
    for (second, changed) in [
        (serde_json::json!({"alsoKnownAs": ["at://bob.test"]}), true),
        (
            serde_json::json!({
                "alsoKnownAs": ["at://alice.test"],
                "services": {"atproto_pds": {"type": "AtprotoPersonalDataServer", "endpoint": "https://pds.example"}}
            }),
            false,
        ),
    ] {
        let (app, id) = did_two_version_app(
            serde_json::json!({"alsoKnownAs": ["at://alice.test"]}),
            second,
        )
        .await;
        let (status, feed) = get_json(
            &app,
            &format!(
                "/assets/identities/did/items/0x{}/activity-feed",
                hex::encode(&id)
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{feed}");
        let rows = feed["data"].as_array().unwrap();
        assert_eq!(rows.len(), 2, "{feed}");
        let diff = &rows[0]["itemContext"]["versionDiff"];
        assert_eq!(diff["dataChanged"], true, "{feed}");
        assert_eq!(diff["handleChanged"], changed, "{feed}");
        assert!(rows[1]["itemContext"]["versionDiff"].is_null(), "{feed}");
    }
}

/// R-11: two versions with the same data bytes hold the same document, so
/// their handle is unchanged — known without reading the node (this fixture
/// has no node chain at all).
#[tokio::test]
async fn did_feed_row_with_unchanged_data_has_an_unchanged_handle() {
    let (store, id) = history_fixture();
    seed_block_headers_at(&store, &[(100, 1_700_000_000_100)]);
    let header = store.get_block_header(100).unwrap().unwrap();
    let mut batch = StoreBatch::new(&store);
    for (index, hash, action) in [
        (1, [0x51; 32], AssetAction::Mint),
        (2, [0x52; 32], AssetAction::Transfer),
    ] {
        batch.put_tx_actions(&make_test_tx_actions(
            &cell(&id, 320_00000000, 2).lock_script_hash(),
            &hash,
            &header.hash,
            100,
            index,
            100,
            0,
        ));
        batch
            .put_raw_cf_by_name(
                ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID,
                &ckbadger_store::keys::encode_item_outpoint_by_id_key(
                    ckbadger_store::ItemById::DidCkb,
                    &id,
                    &hash,
                    0,
                ),
                &[action.compact()],
            )
            .unwrap();
    }
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, feed) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/activity-feed",
            hex::encode(&id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    let diff = &feed["data"][0]["itemContext"]["versionDiff"];
    assert_eq!(diff["dataChanged"], false, "{feed}");
    assert_eq!(diff["handleChanged"], false, "{feed}");
}

#[tokio::test]
async fn mnft_protocol_exposes_exact_configure_state_and_characteristic() {
    let id = vec![0x12; 28];
    let mut raw = vec![0];
    raw.extend([0x98; 8]);
    raw.extend([0xc0, 3]);
    let (app, _) = protocol_fixture(
        id.clone(),
        ckbadger_indexer::parser::mnft::MNFT_TOKEN_CODE_HASH,
        raw,
        vec![],
        None,
        None,
    )
    .await;
    let (status, json) = get_json(
        &app,
        &format!("/assets/objects/items/0x{}/protocol", hex::encode(id)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    capture_producer("mnft-protocol", &json);
    let decoded = &json["versions"][0]["decoded"];
    assert_eq!(
        decoded["characteristicHex"],
        format!("0x{}", hex::encode([0x98; 8]))
    );
    assert_eq!(decoded["configure"], 192);
    assert_eq!(decoded["claimed"], true);
    assert_eq!(decoded["locked"], true);
    assert_eq!(decoded["permissions"]["allowTransferAfterClaim"], true);
    assert_eq!(decoded["permissions"]["allowDestroyAfterClaim"], false);
}

#[tokio::test]
async fn bit_cell_protocol_decodes_both_chain_layouts_without_merging_account_identity() {
    let account = b"alice.bit";
    let account_id = ckb_hash::blake2b_256(account)[..20].to_vec();
    for legacy in [true, false] {
        let id = vec![if legacy { 0x21 } else { 0x22 }; 32];
        let raw = if legacy {
            let mut raw = 0u32.to_le_bytes().to_vec();
            raw.extend(mol_table(&[
                vec![0x44; 20],
                1_900_000_000u64.to_le_bytes().to_vec(),
                mol_bytes(account),
            ]));
            raw
        } else {
            let mut content = vec![0, 1];
            content.extend([0x44; 20]);
            content.extend(1_900_000_000u64.to_le_bytes());
            content.extend(account);
            mol_table(&[mol_bytes(b"application/did"), mol_bytes(&content), vec![]])
        };
        let (app, _) = protocol_fixture(
            id.clone(),
            ckbadger_indexer::parser::bit_cell::BIT_CELL_CODE_HASH_MAINNET,
            raw,
            vec![],
            Some(IdentityExtra::BitCell {
                account_id: account_id.clone(),
                expired_at: 1_900_000_000,
            }),
            None,
        )
        .await;
        let (status, json) = get_json(
            &app,
            &format!(
                "/assets/identities/bit-cell/items/0x{}/protocol",
                hex::encode(&id)
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "legacy={legacy}: {json}");
        capture_producer(
            if legacy {
                "bit-cell-legacy-protocol"
            } else {
                "bit-cell-protocol"
            },
            &json,
        );
        let d = &json["versions"][0]["decoded"];
        assert_eq!(d["identityId"], format!("0x{}", hex::encode(id)));
        assert_eq!(d["accountId"], format!("0x{}", hex::encode(&account_id)));
        assert_eq!(d["account"], "alice.bit");
        assert_eq!(d["expiredAt"], "1900000000");
        assert!(d["linkedAccount"].is_null());
    }
}

/// `alice.bit`'s DAS id (`blake2b("alice.bit")[..20]`), the account
/// [`dotbit_witness`] names: an AccountCellData entity whose name does not
/// hash to its id names no account (re-sync round D, round 2, R2 (a); these
/// fixtures named `alice.bit` the id `0x3333…`).
fn alice_dotbit_id() -> Vec<u8> {
    ckb_hash::blake2b_256(b"alice.bit")[..20].to_vec()
}

fn dotbit_witness(version: u32, id: &[u8], index: u32) -> (Vec<u8>, Vec<u8>) {
    let record = mol_table(&[
        mol_bytes(b"address"),
        mol_bytes(b"60"),
        mol_bytes(b"main"),
        mol_bytes(b"0xabc"),
        300u32.to_le_bytes().to_vec(),
    ]);
    let chars = mol_table(&[mol_table(&[
        0u32.to_le_bytes().to_vec(),
        mol_bytes(b"alice"),
    ])]);
    let mut fields = vec![id.to_vec(), chars, 1_600_000_000u64.to_le_bytes().to_vec()];
    if version == 1 {
        fields.push(1_700_000_000u64.to_le_bytes().to_vec())
    } else {
        fields.extend([
            1_610_000_000u64.to_le_bytes().to_vec(),
            1_620_000_000u64.to_le_bytes().to_vec(),
            1_630_000_000u64.to_le_bytes().to_vec(),
        ])
    }
    fields.extend([vec![0], mol_table(&[record])]);
    if version >= 3 {
        fields.extend([vec![1], 5_000_000_000u64.to_le_bytes().to_vec()]);
    }
    if version >= 4 {
        fields.push(mol_table(&[mol_bytes(b""), mol_bytes(b"")]))
    }
    let entity = mol_table(&fields);
    let new = mol_table(&[
        index.to_le_bytes().to_vec(),
        version.to_le_bytes().to_vec(),
        mol_bytes(&entity),
    ]);
    let mut witness = b"das\x01\0\0\0".to_vec();
    witness.extend(mol_table(&[vec![], vec![], new]));
    (entity, witness)
}
/// One version of a `.bit` account's AccountCell for
/// [`seed_dotbit_account_versions`]: its cell data, its transaction's
/// witnesses and its lock args.
struct DotbitVersion {
    data: Vec<u8>,
    witnesses: Vec<Vec<u8>>,
    lock_args: Vec<u8>,
    action: AssetAction,
    /// The transaction's `dotbit` protocol actions, each with the account id
    /// it names (`metadata.accountId`); none by default.
    dotbit_actions: Vec<(&'static str, String)>,
}

/// A `.bit` AccountCell's data: the hash it commits its account data to, the
/// account id, the next account's id, `expired_at`, then the account name.
fn dotbit_account_data(committed: [u8; 32], id: &[u8], name: &[u8]) -> Vec<u8> {
    let mut raw = committed.to_vec();
    raw.extend(id);
    raw.extend([0x55; 20]);
    raw.extend(1_900_000_000u64.to_le_bytes());
    raw.extend(name);
    raw
}

/// das-lock args naming one key (`algorithm` and its 20 bytes) as owner and
/// as manager.
fn das_lock_args(algorithm: u8, key: u8) -> Vec<u8> {
    let part = [vec![algorithm], vec![key; 20]].concat();
    [part.clone(), part].concat()
}

/// Seed a `.bit` account's versions the way a synced store and its node hold
/// them (as [`seed_items_versions`] does for the other standards): version k
/// is output 0 of its own transaction in block 100 + k, consumed by version
/// k + 1's transaction; the last is live. Returns the API over them and the
/// version transaction hashes.
async fn seed_dotbit_account_versions(
    id: &[u8],
    versions: &[DotbitVersion],
) -> (axum::Router, Vec<Vec<u8>>) {
    use ckb_types::{
        bytes::Bytes,
        core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder},
        packed,
        prelude::*,
    };
    let type_code: [u8; 32] = hex::decode(
        ckbadger_indexer::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID.trim_start_matches("0x"),
    )
    .unwrap()
    .try_into()
    .unwrap();
    let script = |code: &[u8], args: &[u8]| {
        packed::Script::new_builder()
            .code_hash(packed::Byte32::from_slice(code).unwrap())
            .hash_type(registered_type(code).into())
            .args(Bytes::copy_from_slice(args).pack())
            .build()
    };
    let store = test_store();
    let headers: Vec<(i64, i64)> = (0..100 + versions.len() as i64)
        .map(|n| (n, 1_700_000_000_000 + n))
        .collect();
    seed_block_headers_at(&store, &headers);
    let mut blocks = Vec::new();
    let mut payloads = Vec::new();
    let mut hashes = Vec::new();
    for (k, version) in versions.iter().enumerate() {
        let mut payload = cell(&[], 1000_00000000, 1);
        payload.lock_args = version.lock_args.clone();
        payload.type_code_hash = Some(type_code);
        payload.type_hash_type = Some(i16::from(registered_type(&type_code)));
        payload.data_size = version.data.len() as i32;
        payload.data_hash = Some(ckb_hash::blake2b_256(&version.data));
        let tx = TransactionBuilder::default()
            .output(
                packed::CellOutput::new_builder()
                    .capacity((payload.capacity as u64).pack())
                    .lock(script(&payload.lock_code_hash, &payload.lock_args))
                    .type_(Some(script(&type_code, &[])).pack())
                    .build(),
            )
            .output_data(Bytes::from(version.data.clone()).pack())
            .witnesses(
                version
                    .witnesses
                    .iter()
                    .map(|w| Bytes::from(w.clone()).pack())
                    .collect::<Vec<_>>(),
            )
            .build();
        hashes.push(tx.hash().as_slice().to_vec());
        blocks.push(
            BlockBuilder::default()
                .number((100 + k as u64).pack())
                .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
                .transaction(tx)
                .build(),
        );
        payloads.push(payload);
    }
    let mut batch = StoreBatch::new(&store);
    batch.put_identity_by_collection(
        ckbadger_store::types::identity_sentinel_for(IdentityStandard::DotBit),
        id,
    );
    batch.put_identity(
        id,
        &IdentityEntry {
            unread: None,
            standard: IdentityStandard::DotBit,
            owner_lock_hash: Some(payloads.last().unwrap().lock_script_hash().to_vec()),
            name: Some("alice.bit".into()),
            is_live: true,
            created_at_block: 100,
            created_at_tx: hashes[0].clone(),
            extra: IdentityExtra::DotBit {
                expired_at: Some(1_900_000_000),
                registered_at: Some(1_600_000_000),
                status: Some(0),
            },
        },
    );
    for (k, version) in versions.iter().enumerate() {
        let (hash, block) = (&hashes[k], 100 + k as i64);
        seed_tx(&mut batch, hash, block, 0);
        let header = store.get_block_header(block).unwrap().unwrap();
        let mut tx_actions = make_test_tx_actions(
            &payloads[k].lock_script_hash(),
            hash,
            &header.hash,
            block,
            0,
            0,
            0,
        );
        tx_actions.protocol_actions = version
            .dotbit_actions
            .iter()
            .map(|(action, account)| {
                ckbadger_store::ProtocolAction::new(
                    "dotbit",
                    *action,
                    serde_json::json!({ "accountId": account }),
                )
            })
            .collect();
        batch.put_tx_actions(&tx_actions);
        batch.put_dotbit_account_outpoint(hash, 0, id);
        batch
            .put_raw_cf_by_name(
                ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID,
                &ckbadger_store::keys::encode_dotbit_outpoint_by_account_id_key(id, hash, 0),
                &[version.action.compact()],
            )
            .unwrap();
        match hashes.get(k + 1) {
            Some(_) => batch.put_consumed_cell(hash, 0, &payloads[k], block, block + 1, 0),
            None => batch.put_cell(hash, 0, &payloads[k], block),
        }
    }
    batch.commit().unwrap();
    let chain = seed_ckb_chain(&blocks);
    (
        create_router(test_config_with_ckb_db_path(
            store.clone(),
            store,
            chain.path,
            Some(chain.cleanup),
        ))
        .await,
        hashes,
    )
}

/// `alice.bit` registered with its AccountCellData witness (block 100), then
/// its AccountCell re-created under `recreated_lock_args` by a transaction
/// that carries no DAS witness (block 101). Main's indexer keeps such a cell
/// as the account ("DotBit AccountCell whose transaction's DAS witnesses
/// carry no AccountCellData entity it commits to that the read takes …:
/// indexed under its id, keeping the name its row holds, if any").
async fn dotbit_recreated_without_witness(id: &[u8], recreated_lock_args: Vec<u8>) -> axum::Router {
    let (entity, witness) = dotbit_witness(3, id, 0);
    let (app, _) = seed_dotbit_account_versions(
        id,
        &[
            DotbitVersion {
                data: dotbit_account_data(ckb_hash::blake2b_256(&entity), id, b"alice.bit"),
                witnesses: vec![witness],
                lock_args: das_lock_args(3, 0x66),
                action: AssetAction::Mint,
                dotbit_actions: Vec::new(),
            },
            DotbitVersion {
                data: dotbit_account_data([0x99; 32], id, b""),
                witnesses: vec![vec![]],
                lock_args: recreated_lock_args,
                action: AssetAction::Update,
                dotbit_actions: Vec::new(),
            },
        ],
    )
    .await;
    app
}

/// Polish lane M (M4): a `.bit` account's cell rewritten by a transaction whose
/// `.bit` actions all name another account (a neighbour's) states, on its
/// version, that transaction's own `.bit` actions, which the page names such a
/// row by, as the feed names it by its activity's; a version made by the
/// account's own action has none. Every version's `createdBy` is the feed
/// row's `itemContext` but its cells.
#[tokio::test]
async fn a_dotbit_version_made_by_a_neighbour_states_the_transactions_dotbit_actions() {
    let id = alice_dotbit_id();
    let alice = format!("0x{}", hex::encode(&id));
    let bob = format!("0x{}", hex::encode([0x5b; 20]));
    let (entity, witness) = dotbit_witness(3, &id, 0);
    let (app, hashes) = seed_dotbit_account_versions(
        &id,
        &[
            DotbitVersion {
                data: dotbit_account_data(ckb_hash::blake2b_256(&entity), &id, b"alice.bit"),
                witnesses: vec![witness],
                lock_args: das_lock_args(3, 0x66),
                action: AssetAction::Mint,
                dotbit_actions: vec![("confirm_proposal", alice.clone())],
            },
            DotbitVersion {
                data: dotbit_account_data([0x99; 32], &id, b""),
                witnesses: vec![vec![]],
                lock_args: das_lock_args(3, 0x66),
                action: AssetAction::Update,
                dotbit_actions: vec![
                    ("confirm_proposal", bob.clone()),
                    ("renew_account", bob.clone()),
                    ("confirm_proposal", bob.clone()),
                ],
            },
        ],
    )
    .await;
    let path = format!("/assets/identities/dotbit/items/{alice}/cell-versions");
    let (status, versions) = get_json(&app, &path).await;
    assert_eq!(status, StatusCode::OK, "{path}: {versions}");
    let rows = versions["data"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{versions}");
    let (own, neighbour) = (&rows[0]["createdBy"], &rows[1]["createdBy"]);
    assert_eq!(own["actedOn"], "self", "{versions}");
    assert_eq!(
        own["protocolActions"],
        serde_json::json!(["dotbit:confirm_proposal"]),
        "{versions}"
    );
    assert_eq!(own["neighbourActions"], serde_json::json!([]), "{versions}");
    assert_eq!(neighbour["actedOn"], "neighbour", "{versions}");
    assert_eq!(
        neighbour["protocolActions"],
        serde_json::json!([]),
        "{versions}"
    );
    // distinct, in protocol order
    assert_eq!(
        neighbour["neighbourActions"],
        serde_json::json!(["confirm_proposal", "renew_account"]),
        "{versions}"
    );
    assert_eq!(neighbour["action"], "update", "{versions}");
    assert_eq!(
        neighbour["versionDiff"]["ownerChanged"], false,
        "{versions}"
    );
    // one join: each version's meaning is the feed row's, but its cells
    let (status, feed) = get_json(
        &app,
        &format!("/assets/identities/dotbit/items/{alice}/activity-feed?limit=20"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    for (k, row) in rows.iter().enumerate() {
        let hash = format!("0x{}", hex::encode(&hashes[k]));
        let mut context = feed["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["txHash"] == hash)
            .unwrap_or_else(|| panic!("no feed row for {hash}: {feed}"))["itemContext"]
            .clone();
        let context = context.as_object_mut().unwrap();
        context.remove("createdCell");
        context.remove("consumedCell");
        let mut created_by = row["createdBy"].clone();
        let created_by = created_by.as_object_mut().unwrap();
        created_by.remove("neighbourActions");
        assert_eq!(created_by, context, "{row}");
    }
}

/// R3 (lane J, J2): a `.bit` AccountCell version whose transaction carries no
/// AccountCellData witness for it made the whole item's `/protocol` answer
/// 500 (".bit output 0 missing its committed AccountCellData new witness").
/// That version now states what its cell says (its data's fields, account
/// id, next account, expiry, and the owner and manager its lock args name)
/// and why the witness's fields are not there; the other version keeps its
/// decoded witness.
#[tokio::test]
async fn a_dotbit_version_without_its_account_witness_states_the_cell_and_why() {
    let id = alice_dotbit_id();
    let app = dotbit_recreated_without_witness(&id, das_lock_args(3, 0x66)).await;
    let alice = format!("0x{}", hex::encode(&id));
    let path = format!("/assets/identities/dotbit/items/{alice}/protocol");
    let (status, protocol) = get_json(&app, &path).await;
    assert_eq!(status, StatusCode::OK, "{path}: {protocol}");
    let versions = protocol["versions"].as_array().unwrap();
    assert_eq!(versions.len(), 2, "{protocol}");
    let (first, second) = (&versions[0]["decoded"], &versions[1]["decoded"]);
    assert!(first["witnessUnreadable"].is_null(), "{protocol}");
    assert_eq!(first["account"], "alice.bit", "{protocol}");
    assert_eq!(first["witnessVersion"], 3, "{protocol}");
    let reason = second["witnessUnreadable"]
        .as_str()
        .unwrap_or_else(|| panic!("the version without a witness says why: {protocol}"));
    // Re-pinned (re-sync round D, rounds 2 and 3): the evidence is the
    // index's one read, the entity the cell commits to, wherever it sits; the
    // reason names the commitment no entity of the transaction hashes to.
    assert!(
        reason.contains(
            "carry no AccountCellData entity this cell commits to (account data hash 0x9999"
        ),
        "{reason}"
    );
    assert_eq!(second["accountId"], alice, "{protocol}");
    assert_eq!(
        second["nextAccountId"],
        format!("0x{}", hex::encode([0x55; 20])),
        "{protocol}"
    );
    assert_eq!(second["expiredAt"], "1900000000", "{protocol}");
    let owner =
        serde_json::json!({"algorithm": 3, "argsHex": format!("0x{}", hex::encode([0x66; 20]))});
    assert_eq!(second["owner"], owner, "{protocol}");
    assert_eq!(second["manager"], owner, "{protocol}");
    assert!(second["lockUnreadable"].is_null(), "{protocol}");
    for witness_field in [
        "account",
        "witnessVersion",
        "registeredAt",
        "status",
        "records",
    ] {
        assert!(
            second.get(witness_field).is_none(),
            "{witness_field} is the witness's, not stated: {protocol}"
        );
    }
    let names: Vec<_> = versions[1]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["accountDataHash", "accountId", "nextAccountId", "expiredAt"],
        "{protocol}"
    );
}

/// R3 (lane J, J2): the AccountCell's lock args are bytes the indexer does not
/// check. A version whose args name no das-lock owner the reader knows
/// (algorithm 9) states why (`lockUnreadable`) instead of a 500, and the feed
/// row between the two versions does not say whether the owner changed
/// (`ownerChanged` null): the item feed answered 500 before.
#[tokio::test]
async fn a_dotbit_version_whose_lock_args_name_no_owner_states_why() {
    let id = alice_dotbit_id();
    let app = dotbit_recreated_without_witness(&id, das_lock_args(9, 0x66)).await;
    let alice = format!("0x{}", hex::encode(&id));
    let path = format!("/assets/identities/dotbit/items/{alice}/protocol");
    let (status, protocol) = get_json(&app, &path).await;
    assert_eq!(status, StatusCode::OK, "{path}: {protocol}");
    let (first, second) = (
        &protocol["versions"][0]["decoded"],
        &protocol["versions"][1]["decoded"],
    );
    assert!(first["lockUnreadable"].is_null(), "{protocol}");
    assert_eq!(first["owner"]["algorithm"], 3, "{protocol}");
    assert!(
        second["owner"].is_null() && second["manager"].is_null(),
        "{protocol}"
    );
    assert!(
        second["lockUnreadable"]
            .as_str()
            .is_some_and(|reason| reason.contains("unsupported .bit lock algorithm 9")),
        "{protocol}"
    );
    let path = format!("/assets/identities/dotbit/items/{alice}/activity-feed");
    let (status, feed) = get_json(&app, &path).await;
    assert_eq!(status, StatusCode::OK, "{path}: {feed}");
    let row = feed["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| !row["itemContext"]["versionDiff"].is_null())
        .unwrap_or_else(|| panic!("the re-creation row joins two versions: {feed}"));
    assert!(
        row["itemContext"]["versionDiff"]["ownerChanged"].is_null(),
        "{feed}"
    );
    assert_eq!(
        row["itemContext"]["versionDiff"]["dataChanged"], true,
        "{feed}"
    );
}

#[tokio::test]
async fn dotbit_protocol_states_lock_args_that_name_no_das_lock_owner() {
    // R3 (lane J, J2): the AccountCell's lock args are chain bytes the indexer
    // does not check; args that name an algorithm the reader does not know
    // made the item's /protocol 500. The version now states the account data
    // and says why its owner and manager are not read.
    let id = alice_dotbit_id();
    let (entity, witness) = dotbit_witness(3, &id, 0);
    let mut raw = ckb_hash::blake2b_256(&entity).to_vec();
    raw.extend(&id);
    raw.extend([0x55; 20]);
    raw.extend(1_900_000_000u64.to_le_bytes());
    let mut lock = vec![9];
    lock.extend([0x66; 20]);
    let (app, _) = protocol_fixture(
        id.clone(),
        ckbadger_indexer::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID,
        raw,
        vec![witness],
        Some(IdentityExtra::DotBit {
            expired_at: Some(1_900_000_000),
            registered_at: Some(1_600_000_000),
            status: Some(0),
        }),
        Some(lock),
    )
    .await;
    let (status, json) = get_json(
        &app,
        &format!(
            "/assets/identities/dotbit/items/0x{}/protocol",
            hex::encode(id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let d = &json["versions"][0]["decoded"];
    assert_eq!(d["account"], "alice.bit", "{json}");
    assert!(d["witnessUnreadable"].is_null(), "{json}");
    assert!(d["owner"].is_null() && d["manager"].is_null(), "{json}");
    assert!(
        d["lockUnreadable"]
            .as_str()
            .is_some_and(|reason| reason.contains("unsupported .bit lock algorithm 9")),
        "{json}"
    );
}

#[tokio::test]
async fn dotbit_protocol_reads_committed_records_and_parties_for_each_witness_version() {
    for version in 1..=4 {
        let id = alice_dotbit_id();
        let (entity, witness) = dotbit_witness(version, &id, 0);
        let mut raw = ckb_hash::blake2b_256(&entity).to_vec();
        raw.extend(&id);
        raw.extend([0x55; 20]);
        raw.extend(1_900_000_000u64.to_le_bytes());
        raw.extend(b"alice.bit");
        let mut lock = vec![3];
        lock.extend([0x66; 20]);
        lock.push(6);
        lock.extend([0x77; 32]);
        let (app, _) = protocol_fixture(
            id.clone(),
            ckbadger_indexer::parser::dotbit::DOTBIT_ACCOUNT_CELL_TYPE_ID,
            raw,
            vec![witness],
            Some(IdentityExtra::DotBit {
                expired_at: Some(1_900_000_000),
                registered_at: Some(1_600_000_000),
                status: Some(0),
            }),
            Some(lock),
        )
        .await;
        let (status, json) = get_json(
            &app,
            &format!(
                "/assets/identities/dotbit/items/0x{}/protocol",
                hex::encode(id)
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "version={version}: {json}");
        capture_producer(&format!("dotbit-v{version}-protocol"), &json);
        let d = &json["versions"][0]["decoded"];
        assert_eq!(d["witnessVersion"], version);
        assert_eq!(d["account"], "alice.bit");
        assert_eq!(d["registeredAt"], "1600000000");
        assert_eq!(d["records"][0]["ttl"], 300);
        assert_eq!(d["records"][0]["value"], "0xabc");
        assert_eq!(d["owner"]["algorithm"], 3);
        assert_eq!(d["manager"]["algorithm"], 6);
        // ID-B1: the witness's timing and sub-account fields, per layout version.
        let (transfer, manager, records) = if version >= 2 {
            (
                serde_json::json!("1610000000"),
                serde_json::json!("1620000000"),
                serde_json::json!("1630000000"),
            )
        } else {
            (
                serde_json::Value::Null,
                serde_json::Value::Null,
                serde_json::Value::Null,
            )
        };
        assert_eq!(
            d["lastTransferAccountAt"], transfer,
            "version={version}: {d}"
        );
        assert_eq!(d["lastEditManagerAt"], manager, "version={version}");
        assert_eq!(d["lastEditRecordsAt"], records, "version={version}");
        assert_eq!(
            d["updatedAt"],
            if version == 1 {
                serde_json::json!("1700000000")
            } else {
                serde_json::Value::Null
            },
            "version={version}"
        );
        if version >= 3 {
            assert_eq!(d["enableSubAccount"], 1, "version={version}");
            assert_eq!(d["renewSubAccountPrice"], "5000000000", "version={version}");
        } else {
            assert_eq!(d["enableSubAccount"], serde_json::Value::Null);
            assert_eq!(d["renewSubAccountPrice"], serde_json::Value::Null);
        }
        // ID-B3: the account-name bytes after expiredAt have a field entry.
        let fields = json["versions"][0]["fields"].as_array().unwrap();
        let account = fields
            .iter()
            .find(|f| f["name"] == "account")
            .unwrap_or_else(|| panic!("version={version}: no account field in {fields:?}"));
        assert_eq!(account["start"], 80, "{account}");
        assert_eq!(account["end"], 89, "{account}");
    }
}

#[tokio::test]
async fn dotcell_protocol_keeps_named_owner_prefix_separate_from_physical_lock() {
    use ckbadger_indexer::parser::DotCellParser;
    let id = DotCellParser::derive_id("alice").to_vec();
    let records = vec![0u8, 0];
    let records_hash = DotCellParser::records_hash(&records);
    let mut raw = vec![3];
    raw.extend(records_hash);
    raw.extend([0; 20]);
    raw.extend(&1_900_000_000u64.to_le_bytes()[..5]);
    raw.extend([0x61; 20]);
    raw.extend([0x62; 20]);
    raw.extend(b"alice");
    let witness = mol_table(&[vec![], vec![], mol_bytes(&records)]);
    let extra = IdentityExtra::DotCell {
        label: "alice".into(),
        namespace_args: id.as_slice().try_into().unwrap(),
        first_byte: 3,
        expired_at: 1_900_000_000,
        owner: ckbadger_store::types::ParticipantId::LockPrefix([0x61; 20]),
        manager: ckbadger_store::types::ParticipantId::LockPrefix([0x62; 20]),
        next_id: [0; 20],
        records_hash,
        records: vec![],
        parent_id: None,
    };
    let (app, _) = protocol_fixture(
        id.clone(),
        &hex::encode([0x41; 32]),
        raw,
        vec![witness],
        Some(extra),
        None,
    )
    .await;
    let (status, json) =
        get_json(&app, "/assets/identities/dotcell/items/alice.cell/protocol").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    capture_producer("dotcell-protocol", &json);
    let v = &json["versions"][0];
    assert_eq!(v["decoded"]["name"], "alice.cell");
    assert_eq!(
        v["decoded"]["owner"]["hashPrefix"],
        format!("0x{}", hex::encode([0x61; 20]))
    );
    assert_ne!(
        v["decoded"]["owner"]["hashPrefix"],
        v["cell"]["ownerLockHash"]
    );
    assert_eq!(v["decoded"]["records"], serde_json::json!([]));
}

#[tokio::test]
async fn collection_holders_resolve_real_lock_addresses() {
    let app = spore_genetics_fixture(false).await;
    let (status, json) = get_json(
        &app,
        &format!("/spore/clusters/0x{}/holders", hex::encode([0x77; 32])),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["total"], 2);
    assert_eq!(json["data"][0]["itemCount"], 6);
    assert!(
        json["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["address"]
                .as_str()
                .is_some_and(|s| s.starts_with("ckb1"))),
        "{json}"
    );
}

#[tokio::test]
async fn did_pds_groups_count_each_live_identity_once_per_endpoint() {
    let document = serde_json::json!({"alsoKnownAs":["at://alice.test"],"serial":u64::MAX,"services":{"atproto_pds":{"type":"AtprotoPersonalDataServer","endpoint":"https://pds.example"}},"service":[{"type":"AtprotoPersonalDataServer","serviceEndpoint":"https://pds.example"}]});
    let mut cbor = Vec::new();
    ciborium::into_writer(&document, &mut cbor).unwrap();
    let mut raw = 0u32.to_le_bytes().to_vec();
    raw.extend(mol_table(&[mol_bytes(&cbor), mol_bytes(b"local-1")]));
    let id = vec![0x11; 32];
    let (app, _) = protocol_fixture(
        id.clone(),
        &hex::encode([0x42; 32]),
        raw,
        vec![],
        Some(IdentityExtra::DidCkb),
        None,
    )
    .await;
    let (status, json) = get_json(&app, "/assets/identities/did/pds").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    capture_producer("did-pds", &json);
    assert_eq!(json["totalLiveIdentities"], 1);
    assert_eq!(json["withoutPds"], 0);
    assert_eq!(
        json["groups"],
        serde_json::json!([{"endpoint":"https://pds.example","count":1}])
    );
    let (status, protocol) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/protocol",
            hex::encode(id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{protocol}");
    capture_producer("did-protocol", &protocol);
    assert_eq!(
        protocol["versions"][0]["decoded"]["document"]["serial"],
        serde_json::json!({"$integer":u64::MAX.to_string()})
    );
    assert_eq!(protocol["versions"][0]["decoded"]["localId"], "local-1");
}

/// A did:ckb cell's data as written: union `id` + a table of `fields`.
fn did_raw(union: u32, fields: &[Vec<u8>]) -> Vec<u8> {
    let mut raw = union.to_le_bytes().to_vec();
    raw.extend(mol_table(fields));
    raw
}

fn did_cbor(document: &serde_json::Value) -> Vec<u8> {
    let mut cbor = Vec::new();
    ciborium::into_writer(document, &mut cbor).unwrap();
    cbor
}

/// R1 (lane J, J1): the did:ckb type script validates ONE CBOR value of the
/// document and ignores what follows it, reads the table's first two fields,
/// and lets anyone mint without a local id — so cells the API's decoder used
/// to refuse are on chain, and one of them made `/did/pds` 500 for everyone.
/// Beside two ordinary identities: a document followed by two more bytes and
/// a table with a third field are read as the contract reads them; a document
/// whose CBOR the decoder does not express and a cell of union id 1 are stated
/// unreadable, with the reason, where they appear. Every endpoint answers 200.
#[tokio::test]
async fn did_documents_the_api_cannot_fully_read_are_stated_not_500s() {
    let pds = |handle: &str| {
        serde_json::json!({
            "alsoKnownAs": [handle],
            "services": {"atproto_pds": {"type": "AtprotoPersonalDataServer", "endpoint": "https://pds.example"}}
        })
    };
    let local = mol_bytes(b"local-1");
    let mut trailing = did_cbor(&pds("at://c2.test"));
    trailing.extend([0xff, 0x00]);
    // {"alsoKnownAs": simple(16)}: a CBOR simple value the decoder does not express.
    let mut simple = vec![0xa1, 0x6b];
    simple.extend(b"alsoKnownAs");
    simple.push(0xf0);
    let version = |data: Vec<u8>, action| ItemVersion {
        data,
        witness: None,
        protocol_actions: vec![],
        item_action: Some(action),
    };
    let ordinary_a = [version(did_data(&pds("at://a.test")), AssetAction::Mint)];
    let ordinary_b = [version(
        did_data(&serde_json::json!({"alsoKnownAs": ["at://b.test"]})),
        AssetAction::Mint,
    )];
    let with_trailing = [
        version(did_data(&pds("at://c.test")), AssetAction::Mint),
        version(
            did_raw(0, &[mol_bytes(&trailing), local.clone()]),
            AssetAction::Update,
        ),
    ];
    let third_field = [version(
        did_raw(
            0,
            &[
                mol_bytes(&did_cbor(
                    &serde_json::json!({"alsoKnownAs": ["at://d.test"]}),
                )),
                local.clone(),
                vec![0x01, 0x02, 0x03],
            ],
        ),
        AssetAction::Mint,
    )];
    let unexpressed = [
        version(
            did_data(&serde_json::json!({"alsoKnownAs": ["at://e.test"]})),
            AssetAction::Mint,
        ),
        version(
            did_raw(0, &[mol_bytes(&simple), local.clone()]),
            AssetAction::Update,
        ),
    ];
    let union_one = [version(
        did_raw(1, &[mol_bytes(&did_cbor(&pds("at://f.test"))), local]),
        AssetAction::Mint,
    )];
    let ids: Vec<Vec<u8>> = (0x71..=0x76u8).map(|b| vec![b; 20]).collect();
    let items: [&[ItemVersion]; 6] = [
        &ordinary_a,
        &ordinary_b,
        &with_trailing,
        &third_field,
        &unexpressed,
        &union_one,
    ];
    let store = test_store();
    let (chain, hashes) = seed_items_versions(
        &store,
        ckbadger_store::ItemById::DidCkb,
        &ids.iter()
            .zip(items)
            .map(|(id, versions)| (id.as_slice(), [0x42; 32], versions))
            .collect::<Vec<_>>(),
    );
    let collection = ckbadger_store::types::identity_sentinel_for(IdentityStandard::DidCkb);
    let mut batch = StoreBatch::new(&store);
    let mut block = 100;
    for ((id, versions), hashes) in ids.iter().zip(items).zip(&hashes) {
        batch.put_identity_by_collection(collection, id);
        batch.put_identity(
            id,
            &IdentityEntry {
                unread: None,
                standard: IdentityStandard::DidCkb,
                owner_lock_hash: Some(cell(id, 1000_00000000, 1).lock_script_hash().to_vec()),
                name: None,
                is_live: true,
                created_at_block: block,
                created_at_tx: hashes[0].clone(),
                extra: IdentityExtra::DidCkb,
            },
        );
        for (version, hash) in versions.iter().zip(hashes) {
            let header = store.get_block_header(block).unwrap().unwrap();
            batch.put_identity_collection_activity(
                collection,
                block,
                0,
                &ObjectCollectionActivityEntry {
                    tx_hash: hash.clone(),
                    block_hash: header.hash.clone(),
                    timestamp_ms: header.timestamp,
                    actions: vec![version.item_action.unwrap()],
                },
            );
            block += 1;
        }
    }
    batch.put_identity_collection_aggregate(
        collection,
        &IdentityCollectionAggregate {
            standard: IdentityStandard::DidCkb,
            total_count: 6,
            live_count: 6,
            holders_count: 1,
            activities_count: 8,
            ..Default::default()
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path,
        Some(chain.cleanup),
    ))
    .await;

    let (status, json) = get_json(&app, "/assets/identities/did/pds").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["totalLiveIdentities"], 6, "{json}");
    assert_eq!(
        json["groups"],
        serde_json::json!([{"endpoint": "https://pds.example", "count": 2}]),
        "the ordinary one and the one with trailing bytes: {json}"
    );
    assert_eq!(
        json["withoutPds"], 2,
        "the ordinary one and the three-field table: {json}"
    );
    assert_eq!(json["unreadableDocuments"], 2, "{json}");

    let protocol = |id: &[u8]| {
        let app = app.clone();
        let path = format!(
            "/assets/identities/did/items/0x{}/protocol",
            hex::encode(id)
        );
        async move {
            let (status, json) = get_json(&app, &path).await;
            assert_eq!(status, StatusCode::OK, "{path}: {json}");
            json
        }
    };
    for id in &ids[..2] {
        let json = protocol(id).await;
        let decoded = &json["versions"][0]["decoded"];
        assert!(decoded["documentUnreadable"].is_null(), "{json}");
        assert_eq!(decoded["documentTrailingBytes"], 0, "{json}");
    }
    let json = protocol(&ids[2]).await;
    let (first, second) = (&json["versions"][0], &json["versions"][1]);
    assert_eq!(
        first["decoded"]["document"]["alsoKnownAs"][0],
        "at://c.test"
    );
    assert_eq!(
        second["decoded"]["document"]["alsoKnownAs"][0], "at://c2.test",
        "{json}"
    );
    assert_eq!(second["decoded"]["documentTrailingBytes"], 2, "{json}");
    assert_eq!(
        second["decoded"]["documentCborHex"],
        format!("0x{}", hex::encode(&trailing[..trailing.len() - 2])),
        "the document is its first CBOR value: {json}"
    );
    assert_eq!(
        second["decoded"]["pdsEndpoints"],
        serde_json::json!(["https://pds.example"])
    );
    let json = protocol(&ids[3]).await;
    assert_eq!(
        json["versions"][0]["decoded"]["document"]["alsoKnownAs"][0], "at://d.test",
        "{json}"
    );
    assert_eq!(json["versions"][0]["decoded"]["localId"], "local-1");
    for (id, needle) in [(&ids[4], "CBOR"), (&ids[5], "union")] {
        let json = protocol(id).await;
        let versions = json["versions"].as_array().unwrap();
        let last = versions.last().unwrap();
        let reason = last["decoded"]["documentUnreadable"]
            .as_str()
            .unwrap_or_else(|| panic!("an unreadable document states why: {json}"));
        assert!(reason.contains(needle), "{reason}");
        assert!(last["decoded"].get("document").is_none(), "{json}");
        assert!(
            last["dataHex"].as_str().unwrap().starts_with("0x"),
            "{json}"
        );
        assert_eq!(
            last["decoded"]["did"],
            format!(
                "did:ckb:{}",
                data_encoding::BASE32_NOPAD.encode(id).to_ascii_lowercase()
            ),
            "{json}"
        );
        if versions.len() == 2 {
            assert!(versions[0]["decoded"]["documentUnreadable"].is_null());
        }
    }

    for (id, handle_changed) in [
        (&ids[2], serde_json::json!(true)),
        (&ids[4], serde_json::Value::Null),
    ] {
        let path = format!(
            "/assets/identities/did/items/0x{}/activity-feed",
            hex::encode(id)
        );
        let (status, feed) = get_json(&app, &path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {feed}");
        assert_eq!(
            feed["data"][0]["itemContext"]["versionDiff"]["handleChanged"], handle_changed,
            "{feed}"
        );
    }
    let (status, feed) = get_json(&app, "/assets/identities/did:ckb/activity-feed?limit=50").await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    assert_eq!(feed["total"], 8, "{feed}");
}

#[tokio::test]
async fn collection_full_feeds_fail_on_an_orphan_activity_row_and_share_pagination() {
    let (store, _) = history_fixture();
    seed_block_headers_at(&store, &[(100, 1_700_000_000_100)]);
    let header = store.get_block_header(100).unwrap().unwrap();
    let collection = ckbadger_store::types::identity_sentinel_for(IdentityStandard::DidCkb);
    let mut batch = StoreBatch::new(&store);
    batch.put_identity_collection_aggregate(
        collection,
        &IdentityCollectionAggregate {
            standard: IdentityStandard::DidCkb,
            total_count: 1,
            live_count: 1,
            holders_count: 1,
            activities_count: 2,
            ..Default::default()
        },
    );
    for (index, hash, action) in [
        (1, [0x51; 32], AssetAction::Mint),
        (2, [0x52; 32], AssetAction::Transfer),
    ] {
        batch.put_tx_actions(&make_test_tx_actions(
            &[0x11; 32],
            &hash,
            &header.hash,
            100,
            index,
            100,
            0,
        ));
        // The did:ckb item's action the indexer records on each created
        // outpoint (what the item and collection feeds read).
        batch
            .put_raw_cf_by_name(
                ckbadger_store::CF_OBJECT_OUTPOINT_BY_ID,
                &ckbadger_store::keys::encode_item_outpoint_by_id_key(
                    ckbadger_store::ItemById::DidCkb,
                    &[0x44; 20],
                    &hash,
                    0,
                ),
                &[action.compact()],
            )
            .unwrap();
        batch.put_identity_collection_activity(
            collection,
            100,
            index,
            &ObjectCollectionActivityEntry {
                tx_hash: hash.to_vec(),
                block_hash: header.hash.clone(),
                timestamp_ms: 1_700_000_000_100,
                actions: vec![action],
            },
        );
    }
    batch.put_identity_collection_activity(
        collection,
        101,
        0,
        &ObjectCollectionActivityEntry {
            tx_hash: vec![0xfe; 32],
            block_hash: vec![0xff; 32],
            timestamp_ms: 1_700_000_000_101,
            actions: vec![AssetAction::Mint],
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store.clone())).await;
    // Rollback deletes a rolled-back block's collection rows
    // (REORG_HANDLING.md): a row at a position with no transaction is a
    // rollback bug the feed names, never a row it skips.
    for path in [
        "/assets/identities/did:ckb/activity-feed?limit=10",
        "/assets/identities/did:ckb/transactions?limit=10",
    ] {
        let (status, json) = get_json(&app, path).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{path}: {json}");
        let message = json["message"].as_str().unwrap();
        assert!(
            message.contains(
                "identity_collection_activities points at block=101, tx_idx=0, which has no tx_index row"
            ),
            "{path}: {json}"
        );
    }
    store
        .delete_cf(
            store.cf_identity_collection_activities(),
            &ckbadger_store::keys::encode_object_collection_activity_key(collection, 101, 0),
        )
        .unwrap();
    let (status, activities) =
        get_json(&app, "/assets/identities/did:ckb/activity-feed?limit=1").await;
    assert_eq!(status, StatusCode::OK, "{activities}");
    assert_eq!(activities["total"], 2);
    assert_eq!(activities["nextCursor"], "100:2");
    let (status, transactions) = get_json(
        &app,
        "/assets/identities/did:ckb/transactions?cursor=100:2&limit=1",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{transactions}");
    assert_eq!(transactions["total"], 2);
    assert_eq!(transactions["data"][0]["index"], 1);
}

#[tokio::test]
async fn ordinary_spores_are_not_pending_dob_decodes_or_trait_filter_members() {
    let app = spore_genetics_fixture_kind(true, true).await;
    let base = format!("/spore/clusters/0x{}", hex::encode([0x77; 32]));
    let (status, json) = get_json(&app, &format!("{base}/insights")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["genetics"]["liveItems"], 8);
    assert_eq!(json["genetics"]["eligibleItems"], 0);
    assert_eq!(json["genetics"]["nonDobItems"], 8);
    assert_eq!(json["genetics"]["pendingItems"], 0);
    let (status, json) = get_json(
        &app,
        &format!("{base}/gallery?traits=%7B%22Face%22%3A%22Red%22%7D"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["total"], 0);
    let (status, json) = get_json(
        &app,
        &format!("/spore/objects/0x{}/genetics", hex::encode([1; 32])),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(json["dnaHex"].is_null());
    assert_eq!(json["cachedVmTraits"]["status"], "notDob");
}

#[tokio::test]
async fn item_history_rejects_reverse_forward_identity_mismatch() {
    let (store, id) = history_fixture();
    let mut batch = StoreBatch::new(&store);
    batch.put_item_outpoint(
        ckbadger_store::ItemById::DidCkb,
        &[0x52; 32],
        0,
        &[0x99; 20],
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/cell-versions",
            hex::encode(&id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"].as_str().unwrap().contains("forward"),
        "{json}"
    );
    let (status, json) = get_json(
        &app,
        &format!("/assets/identities/did/items/0x{}", hex::encode(&id)),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"].as_str().unwrap().contains("forward"),
        "{json}"
    );
}
/// Round 2 after the gate, lane A2: the did:ckb detail refuses a reverse /
/// forward out-point mismatch as itself whatever its row's state: also
/// beside a row a consume left not live (a did:ckb id can have two live
/// cells, so a row not live may stand beside a live cell, and the detail
/// then states no live cell; the history is still held to the forward
/// index before anything is answered).
#[tokio::test]
async fn a_did_ckb_detail_refuses_a_reverse_forward_mismatch_beside_a_row_not_live() {
    let (store, id) = history_fixture();
    let mut batch = StoreBatch::new(&store);
    batch.put_identity(
        &id,
        &IdentityEntry {
            unread: None,
            standard: IdentityStandard::DidCkb,
            owner_lock_hash: None,
            name: None,
            is_live: false,
            created_at_block: 100,
            created_at_tx: vec![0x51; 32],
            extra: IdentityExtra::DidCkb,
        },
    );
    batch.put_item_outpoint(
        ckbadger_store::ItemById::DidCkb,
        &[0x52; 32],
        0,
        &[0x99; 20],
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!("/assets/identities/did/items/0x{}", hex::encode(&id)),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"].as_str().unwrap().contains("forward"),
        "{json}"
    );
}
#[tokio::test]
async fn burned_item_cannot_report_empty_canonical_history() {
    let store = test_store();
    let id = [0x44; 20];
    let mut batch = StoreBatch::new(&store);
    batch.put_identity(
        &id,
        &IdentityEntry {
            unread: None,
            standard: IdentityStandard::DidCkb,
            owner_lock_hash: None,
            name: None,
            is_live: false,
            created_at_block: 100,
            created_at_tx: vec![0x51; 32],
            extra: IdentityExtra::DidCkb,
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/cell-versions",
            hex::encode(id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"].as_str().unwrap().contains("history"),
        "{json}"
    );
}
#[tokio::test]
async fn item_history_rejects_current_owner_metadata_disagreement() {
    let (store, id) = history_fixture();
    let mut entry = store
        .get_identity(IdentityStandard::DidCkb, &id)
        .unwrap()
        .unwrap();
    entry.owner_lock_hash = Some(vec![0xaa; 32]);
    let mut batch = StoreBatch::new(&store);
    batch.put_identity(&id, &entry);
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/cell-versions",
            hex::encode(id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"].as_str().unwrap().contains("owner"),
        "{json}"
    );
}
#[tokio::test]
async fn weekly_collection_history_uses_complete_indexed_calendar_and_quiet_zero_weeks() {
    let store = test_store();
    let cluster = [0x77; 32];
    seed_block_headers_at(
        &store,
        &[
            (0, utc_ms("2026-10-12T00:00:00Z")),
            (1, utc_ms("2026-10-18T15:59:00Z")),
            (2, utc_ms("2026-10-19T00:00:00Z")),
            (3, utc_ms("2026-10-26T00:00:00Z")),
            (4, utc_ms("2026-10-18T00:00:00Z")),
        ],
    );
    let mut batch = StoreBatch::new(&store);
    batch.put_spore(
        &cluster,
        &ObjectEntry {
            unread: None,
            standard: ObjectStandard::SporeCluster,
            collection_id: None,
            token_id: None,
            owner_lock_hash: None,
            name: Some("Calendar".into()),
            description: None,
            is_live: false,
            created_at_block: 0,
            created_at_tx: vec![0x11; 32],
            extra: ObjectExtra::SporeCluster,
        },
    );
    batch.put_cluster_aggregate(&cluster, &ClusterAggregate::default());
    for (block, index, hash, action) in [
        (0, 1, [0x11; 32], AssetAction::Mint),
        (1, 1, [0x12; 32], AssetAction::Transfer),
        (4, 1, [0x13; 32], AssetAction::Transfer),
    ] {
        let header = store.get_block_header(block).unwrap().unwrap();
        // The transaction's time is its block's raw header time, as the
        // indexer records it (the row reads its timestamp from tx_index).
        seed_tx_at_time(&mut batch, &hash, block, index, header.timestamp);
        batch.put_object_collection_activity(
            &cluster,
            block,
            index,
            &ObjectCollectionActivityEntry {
                tx_hash: hash.to_vec(),
                block_hash: header.hash,
                timestamp_ms: header.timestamp,
                actions: vec![action],
            },
        );
    }
    batch.commit().unwrap();
    // The day rows the indexer stages beside these rows: block 4's raw
    // timestamp is 10-18, but its chain time (10-26) puts it in the tip's
    // incomplete week.
    sync_collection_activity_daily(&store, &cluster);
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!("/spore/clusters/0x{}/insights", hex::encode(cluster)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["completeThrough"], "2026-10-25");
    assert_eq!(json["calendarAnchor"]["blockNumber"], 4);
    assert_eq!(
        json["weeklyActivity"],
        serde_json::json!([{"weekStart":"2026-10-12","mintTransactions":1,"transferTransactions":1,"burnTransactions":0},{"weekStart":"2026-10-19","mintTransactions":0,"transferTransactions":0,"burnTransactions":0}])
    );
    capture_producer("collection-complete-week-history", &json);

    // Each collection activity row names its block's chain time: block 4's
    // raw timestamp is 10-18, its chain time (the day it is counted on) 10-26.
    let (status, rows) = get_json(
        &app,
        &format!("/assets/objects/0x{}/activities", hex::encode(cluster)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{rows}");
    let row = &rows["data"][0];
    assert_eq!(row["blockNumber"], 4, "{rows}");
    assert_eq!(row["timestamp"], utc_ms("2026-10-18T00:00:00Z").to_string());
    assert_eq!(row["chainTime"], utc_ms("2026-10-26T00:00:00Z").to_string());
}

#[tokio::test]
async fn history_consumer_must_follow_creation_even_in_same_block() {
    let (store, id) = history_fixture();
    let mut batch = StoreBatch::new(&store);
    // "Consumed" by the transaction that created it (indexed at (100, 1)).
    batch.put_consumed_cell(&[0x51; 32], 0, &cell(&id, 307_00000000, 1), 100, 100, 1);
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/cell-versions",
            hex::encode(id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["message"].as_str().unwrap().contains("consumer order"),
        "{json}"
    );
}

#[tokio::test]
async fn empty_cluster_feeds_exist_and_spore_namespace_rejects_identity_sentinel() {
    let store = test_store();
    let id = [0xca; 32];
    let mut batch = StoreBatch::new(&store);
    batch.put_spore(
        &id,
        &ObjectEntry {
            unread: None,
            standard: ObjectStandard::SporeCluster,
            collection_id: None,
            token_id: None,
            owner_lock_hash: None,
            name: Some("Empty".into()),
            description: None,
            is_live: true,
            created_at_block: 10,
            created_at_tx: vec![0xaa; 32],
            extra: ObjectExtra::SporeCluster,
        },
    );
    let identity = ckbadger_store::types::identity_sentinel_for(IdentityStandard::DidCkb);
    batch.put_identity_collection_aggregate(
        identity,
        &IdentityCollectionAggregate {
            standard: IdentityStandard::DidCkb,
            total_count: 1,
            live_count: 1,
            ..Default::default()
        },
    );
    batch.commit().unwrap();
    let app = create_router(test_config(store)).await;
    for id in [format!("0x{}", hex::encode(id)), "sole-spores".into()] {
        for route in ["activity-feed", "transactions"] {
            let (status, json) = get_json(&app, &format!("/spore/clusters/{id}/{route}")).await;
            assert_eq!(status, StatusCode::OK, "{json}");
            assert_eq!(json["total"], 0);
            assert_eq!(json["data"], serde_json::json!([]));
        }
    }
    for route in ["activity-feed", "transactions"] {
        let (status, json) = get_json(
            &app,
            &format!("/spore/clusters/0x{}/{route}", hex::encode(identity)),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    }
}

#[tokio::test]
async fn mixed_collection_coverage_and_multivalue_frequency_are_per_item() {
    let app = spore_genetics_fixture_options(false, 2, true, false).await;
    let (status, json) = get_json(
        &app,
        &format!("/spore/clusters/0x{}/insights", hex::encode([0x77; 32])),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["genetics"]["nonDobItems"], 2);
    assert_eq!(json["genetics"]["eligibleItems"], 6);
    assert_eq!(json["genetics"]["decodedItems"], 6);
    assert_eq!(
        json["genetics"]["traits"][0]["values"],
        serde_json::json!([{"value":"Blue","count":3},{"value":"Red","count":3},{"value":"Shared","count":6}])
    );
}
#[tokio::test]
async fn dob0_current_pattern_uses_only_worker_first_step_dispatch() {
    let app = spore_genetics_fixture_options(false, 0, false, true).await;
    let (status, json) = get_json(
        &app,
        &format!("/spore/objects/0x{}/genetics", hex::encode([1; 32])),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["currentPattern"]["steps"].as_array().unwrap().len(),
        1,
        "{json}"
    );
}

#[tokio::test]
async fn same_spore_producer_detail_protocol_genetics_and_cell_versions_agree() {
    let app = spore_genetics_fixture(false).await;
    let item = format!("/spore/objects/0x{}", hex::encode([2; 32]));
    let (status, detail) = get_json(&app, &item).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    capture_producer("spore-detail", &detail);
    let (status, protocol) = get_json(&app, &format!("{item}/protocol")).await;
    assert_eq!(status, StatusCode::OK, "{protocol}");
    capture_producer("spore-protocol", &protocol);
    assert_eq!(protocol["versions"][0]["decoded"]["dnaHex"], "0x01");
    let (status, versions) = get_json(&app, &format!("{item}/cell-versions")).await;
    assert_eq!(status, StatusCode::OK, "{versions}");
    capture_producer("spore-cell-versions", &versions);
    // a version is its cell and what made it (fix round, READ-M M4); the cell is
    // the protocol view's cell
    let mut first = versions["data"][0].clone();
    let created_by = first
        .as_object_mut()
        .unwrap()
        .remove("createdBy")
        .expect("a version states what made it");
    assert_eq!(created_by["action"], "mint", "{versions}");
    assert_eq!(protocol["versions"][0]["cell"], first);
    assert_eq!(detail["ownedCapacity"], versions["data"][0]["capacity"]);
    let (status, cluster) = get_json(
        &app,
        &format!("/spore/clusters/0x{}", hex::encode([0x77; 32])),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cluster}");
    capture_producer("cluster-detail", &cluster);
    assert_eq!(cluster["ownedCapacity"], (500_00000000i128 * 8).to_string());
    assert_eq!(cluster["composition"]["unknownCount"], 8);
    let (status, cluster_protocol) = get_json(
        &app,
        &format!("/spore/clusters/0x{}/protocol", hex::encode([0x77; 32])),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cluster_protocol}");
    capture_producer("cluster-protocol", &cluster_protocol);
    assert_eq!(
        cluster_protocol["current"]["decoded"]["description"],
        cluster["description"]
    );
    assert_eq!(
        cluster_protocol["current"]["cell"]["ownerLockHash"],
        cluster["ownerLockHash"]
    );
    assert_eq!(
        cluster_protocol["current"]["cell"]["blockNumber"],
        cluster["createdAtBlock"]
    );
    let (status, collection) = get_json(
        &app,
        &format!("/assets/objects/0x{}", hex::encode([0x77; 32])),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{collection}");
    capture_producer("object-collection-detail", &collection);
    assert_eq!(collection["ownedCapacity"], cluster["ownedCapacity"]);
    assert_eq!(collection["activitiesCount"], cluster["activitiesCount"]);
}

/// Every day of a "CKB held" history states the capacity and the occupied its seed gives that day
/// (the running sums of the seeded deltas, `expected`), and the free part as their difference
/// (lane exactness, part A2, the test review's SHOULD-1: the helper checked `used + unused ==
/// capacity` of the route's own output, true by the route's definition of `unused`).
fn assert_held_points_follow_the_seed(json: &serde_json::Value, expected: &[(i128, i128)]) {
    let points = json["data"]
        .as_array()
        .expect("a capacity history has data");
    assert_eq!(points.len(), expected.len(), "{json}");
    for (point, (capacity, used)) in points.iter().zip(expected) {
        let int = |key: &str| -> i128 {
            point["values"][key]
                .as_str()
                .unwrap_or_else(|| panic!("{} has no {key}: {point}", point["date"]))
                .parse()
                .unwrap()
        };
        assert_eq!(int("capacity"), *capacity, "{point}");
        assert_eq!(int("occupiedCapacity"), *used, "{point}");
        assert_eq!(int("freeCapacity"), capacity - used, "{point}");
    }
}

#[tokio::test]
async fn capacity_charts_exclude_incomplete_day_using_indexed_chain_clock() {
    let store = test_store();
    seed_block_headers_at(
        &store,
        &[
            (0, utc_ms("2026-10-25T00:00:00Z")),
            (1, utc_ms("2026-10-27T00:00:00Z")),
            (2, utc_ms("2026-10-24T00:00:00Z")),
        ],
    );
    let cluster = [0x77; 32];
    let item = [0x78; 32];
    let mut batch = StoreBatch::new(&store);
    batch.put_spore(
        &cluster,
        &ObjectEntry {
            unread: None,
            standard: ObjectStandard::SporeCluster,
            collection_id: None,
            token_id: None,
            owner_lock_hash: None,
            name: Some("Calendar".into()),
            description: None,
            is_live: false,
            created_at_block: 0,
            created_at_tx: vec![0x11; 32],
            extra: ObjectExtra::SporeCluster,
        },
    );
    batch.put_spore(
        &item,
        &ObjectEntry {
            unread: None,
            standard: ObjectStandard::Spore,
            collection_id: Some(cluster.to_vec()),
            token_id: None,
            owner_lock_hash: Some(vec![0x55; 32]),
            name: None,
            description: None,
            is_live: true,
            created_at_block: 0,
            created_at_tx: vec![0x12; 32],
            extra: ObjectExtra::Spore {
                content_type: "text/plain".into(),
                content_length: 0,
                media_profile: SporeMediaProfile::default(),
            },
        },
    );
    batch.put_cluster_aggregate(
        &cluster,
        &ClusterAggregate {
            total_count: 3,
            live_count: 1,
            owner_count: 1,
            unknown_count: 1,
            ..Default::default()
        },
    );
    batch.commit().unwrap();
    for (date, capacity, used) in [(20261025, 100, 50), (20261026, 20, 10), (20261027, 999, 99)] {
        store
            .put_spore_daily_delta(
                &item,
                date,
                &SporeDailyDelta {
                    owned_capacity_delta: capacity,
                    owned_knowledge_delta: used,
                },
            )
            .unwrap();
        store
            .put_cluster_daily_delta(
                &cluster,
                date,
                &ClusterDailyDelta {
                    owned_capacity_delta: capacity,
                    owned_knowledge_delta: used,
                },
            )
            .unwrap();
    }
    let app = create_router(test_config(store)).await;
    let (status, detail) =
        get_json(&app, &format!("/spore/clusters/0x{}", hex::encode(cluster))).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    // total/live distinction is asserted after the calendar checks below.
    assert_eq!(detail["sporesCount"], 1);
    for (name, base) in [
        (
            "cluster-capacity-history",
            format!("/spore/clusters/0x{}", hex::encode(cluster)),
        ),
        (
            "spore-capacity-history",
            format!("/spore/objects/0x{}", hex::encode(item)),
        ),
        (
            "object-collection-capacity-history",
            format!("/assets/objects/0x{}", hex::encode(cluster)),
        ),
    ] {
        let (status, json) = get_json(
            &app,
            &format!("{base}/charts/capacity-history?to=2026-10-29"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{json}");
        assert_eq!(json["data"].as_array().unwrap().len(), 2, "{json}");
        assert_eq!(json["data"][1]["date"], "2026-10-26");
        // re-pinned on purpose (lane p-assets): each day states the whole its cells hold beside
        // its parts (it sent used and unused, and a page summed them)
        assert_eq!(
            json["data"][1]["values"],
            serde_json::json!({"occupiedCapacity":"60","freeCapacity":"60","capacity":"120"})
        );
        // the seed's running sums: 100 and 50 CKB on the 25th, 120 and 60 on the 26th
        assert_held_points_follow_the_seed(&json, &[(100, 50), (120, 60)]);
        assert_eq!(json["completeThrough"], "2026-10-26");
        assert_eq!(json["anchor"]["blockNumber"], 2);
        assert_eq!(json["source"], "indexedChainTimeUtc8");
        capture_producer(name, &json);
        let (status, json) = get_json(
            &app,
            &format!("{base}/charts/capacity-history?from=2026-10-27&to=2026-10-29"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{json}");
        assert_eq!(json["data"], serde_json::json!([]));
    }
    assert_eq!(detail["totalCount"], 3);
}

async fn cluster_protocol_fixture(mode: u8) -> axum::Router {
    use ckb_types::{
        bytes::Bytes,
        core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder},
        packed,
        prelude::*,
    };
    let store = test_store();
    let id = [0x77; 32];
    let description=serde_json::json!({"dob":{"ver":0,"decoder":{"type":"code_hash","hash":"13cac78ad8482202f18f9df4ea707611c35f994375fa03ae79121312dda9925c"},"pattern":[["Face","String",0,1,"options",["Red","Blue"]]]}}).to_string();
    let mut fields = vec![mol_bytes(b"Genes"), mol_bytes(description.as_bytes())];
    if mode != 4 {
        fields.push(vec![]);
    }
    let raw = mol_table(&fields);
    let code = hex::decode(
        if mode == 4 {
            ckbadger_indexer::parser::spore::CLUSTER_CODE_HASH_TESTNET_V1
        } else {
            ckbadger_indexer::parser::spore::CLUSTER_CODE_HASH_MAINNET_V2
        }
        .trim_start_matches("0x"),
    )
    .unwrap();
    let mut payload = cell(&id, 1000_00000000, 1);
    payload.type_code_hash = Some(code.clone().try_into().unwrap());
    payload.type_hash_type = Some(i16::from(registered_type(
        payload.type_code_hash.as_ref().unwrap(),
    )));
    payload.data_size = raw.len() as i32;
    payload.data_hash = Some(ckb_hash::blake2b_256(&raw).to_vec().try_into().unwrap());
    let script = |code: &[u8], args: &[u8]| {
        packed::Script::new_builder()
            .code_hash(packed::Byte32::from_slice(code).unwrap())
            .hash_type(registered_type(code).into())
            .args(Bytes::copy_from_slice(args).pack())
            .build()
    };
    let tx = TransactionBuilder::default()
        .output(
            packed::CellOutput::new_builder()
                .capacity((payload.capacity as u64).pack())
                .lock(script(&payload.lock_code_hash, &payload.lock_args))
                .type_(Some(script(&code, &id)).pack())
                .build(),
        )
        .output_data(Bytes::from(raw).pack())
        .build();
    let hash = tx.hash().as_slice().to_vec();
    let chain = seed_ckb_chain(&[BlockBuilder::default()
        .number(100u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(tx)
        .build()]);
    let mut batch = StoreBatch::new(&store);
    batch.put_spore(
        &id,
        &ObjectEntry {
            unread: None,
            standard: ObjectStandard::SporeCluster,
            collection_id: None,
            token_id: None,
            owner_lock_hash: Some(payload.lock_script_hash().to_vec()),
            name: Some("Genes".into()),
            description: Some(description.clone()),
            is_live: true,
            created_at_block: 100,
            created_at_tx: hash.clone(),
            extra: ObjectExtra::SporeCluster,
        },
    );
    // Live and bulk writers create the aggregate with the cluster entry.
    batch.put_cluster_aggregate(
        &id,
        &ClusterAggregate {
            name: Some("Genes".into()),
            description: Some(description),
            ..Default::default()
        },
    );
    if mode > 0 {
        batch.put_cell(&hash, 0, &payload, 100);
        batch.put_cell_by_type(
            payload.type_script_hash().as_ref().unwrap(),
            if mode == 2 { 99 } else { 100 },
            &hash,
            0,
        );
        seed_tx(&mut batch, &hash, 100, 1);
    }
    if mode == 3 {
        batch.put_cell(&[0xff; 32], 0, &payload, 100);
        batch.put_cell_by_type(
            payload.type_script_hash().as_ref().unwrap(),
            100,
            &[0xff; 32],
            0,
        );
        seed_tx(&mut batch, &[0xff; 32], 100, 2);
    }
    batch.commit().unwrap();
    seed_creating_headers(&store);
    create_router(test_config_with_ckb_db_path(
        store.clone(),
        store,
        chain.path,
        Some(chain.cleanup),
    ))
    .await
}
#[tokio::test]
async fn cluster_protocol_reads_current_type_index_and_never_item_reverse_history() {
    let app = cluster_protocol_fixture(1).await;
    let url = format!("/spore/clusters/0x{}", hex::encode([0x77; 32]));
    let (status, json) = get_json(&app, &format!("{url}/protocol")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["current"]["decoded"]["name"], "Genes");
    assert!(json["current"]["decoded"]["description"]
        .as_str()
        .unwrap()
        .contains("dob"));
    assert_eq!(json["current"]["cell"]["capacity"], "100000000000");
    assert_eq!(json["source"], "canonicalLiveTypeIndex");
    let (status, detail) = get_json(&app, &url).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(
        detail["ownerLockHash"],
        json["current"]["cell"]["ownerLockHash"]
    );
    assert_eq!(
        detail["ownerAddress"],
        json["current"]["cell"]["ownerAddress"]
    );
}
#[tokio::test]
async fn cluster_metadata_does_not_imply_a_current_cell_or_owner() {
    let app = cluster_protocol_fixture(0).await;
    let url = format!("/spore/clusters/0x{}", hex::encode([0x77; 32]));
    let (status, json) = get_json(&app, &format!("{url}/protocol")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(json["current"].is_null());
    let (status, detail) = get_json(&app, &url).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert!(detail["ownerLockHash"].is_null(), "{detail}");
    assert!(detail["ownerAddress"].is_null());
}
#[tokio::test]
async fn cluster_current_cell_rejects_stale_type_key_and_multiple_live_cells() {
    for mode in [2, 3] {
        let app = cluster_protocol_fixture(mode).await;
        let (status, json) = get_json(
            &app,
            &format!("/spore/clusters/0x{}/protocol", hex::encode([0x77; 32])),
        )
        .await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
        assert!(
            json["message"].as_str().unwrap().contains(if mode == 2 {
                "disagrees"
            } else {
                "multiple live"
            }),
            "{json}"
        );
    }
}

#[tokio::test]
/// The v2 `cells` payload stores no script hashes (they are derived from the
/// script fields), so a corrupted script can no longer disagree with a stored
/// hash; it is caught where it disagrees with another indexed fact. A mutated
/// lock no longer derives the item's indexed owner.
async fn canonical_versions_reject_a_lock_that_disagrees_with_the_indexed_owner() {
    let (store, id) = history_fixture_with_corrupt_script(Some("lock"));
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/cell-versions",
            hex::encode(&id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    let message = json["message"].as_str().unwrap();
    // Re-pinned (lane "protocol drift", U, third dispatch): a did:ckb id can
    // have two live cells since lane S (both sync paths write the second),
    // so its versions are held to its row as the m-NFT token's always were,
    // and the refusal names every live canonical cell (was: "item current
    // owner disagrees with canonical cell", the one-live-cell rule's).
    assert!(
        message.contains("item current owner disagrees with every live canonical cell"),
        "{json}"
    );
    assert!(message.contains(&hex::encode(&id)), "{json}");
}

#[tokio::test]
async fn cluster_capacity_chart_rejects_spore_item_namespace() {
    let app = spore_genetics_fixture(false).await;
    let (status, json) = get_json(
        &app,
        &format!(
            "/spore/clusters/0x{}/charts/capacity-history",
            hex::encode([2; 32])
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
}

#[derive(Clone, Copy)]
enum DecoderCellCase {
    LiveWithoutUsageMapping,
    LiveWithUnrelatedUsageMapping,
    Retired,
    NonElf,
    Duplicate,
    WrongIndexBlock,
    WrongDataHash,
    NoLocalReader,
    MissingRawTransaction,
    /// The decoder cell carries the Type ID code hash referenced by `data`:
    /// not the consensus Type ID script.
    NearMissHashType,
}

async fn type_id_decoder_fixture(case: DecoderCellCase) -> axum::Router {
    use ckb_types::{
        bytes::Bytes,
        core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder},
        packed,
        prelude::*,
    };
    let store = test_store();
    let cluster = [0x77; 32];
    let args = [0x83; 32];
    let code = ckbadger_store::keys::TYPE_ID_CODE_HASH.to_vec();
    let type_hash = compute_script_hash(&code, 1, &args);
    let elf = include_bytes!("../../dob-decoder/tests/fixtures/nervape3x-98b7af5e.elf");
    let raw = if matches!(case, DecoderCellCase::NonElf) {
        b"retired executable".as_slice()
    } else {
        elf.as_slice()
    };
    let pattern: serde_json::Value = serde_json::from_str(include_str!(
        "../../dob-decoder/tests/fixtures/nervape3x-pattern.json"
    ))
    .unwrap();
    let description = serde_json::json!({"dob":{"ver":0,"decoder":{"type":"type_id","hash":hex::encode(args)},"pattern":pattern}}).to_string();
    let mut payload = cell(&args, 10_000_000_000_000, 1);
    payload.type_code_hash = Some(code.clone().try_into().unwrap());
    payload.type_hash_type = Some(i16::from(registered_type(
        payload.type_code_hash.as_ref().unwrap(),
    )));
    if matches!(case, DecoderCellCase::NearMissHashType) {
        payload.type_hash_type = Some(0);
    }
    payload.data_size = raw.len() as i32;
    payload.data_hash = Some(if matches!(case, DecoderCellCase::WrongDataHash) {
        [0x99; 32]
    } else {
        ckb_hash::blake2b_256(raw).to_vec().try_into().unwrap()
    });
    let script = |code: &[u8], args: &[u8]| {
        packed::Script::new_builder()
            .code_hash(packed::Byte32::from_slice(code).unwrap())
            .hash_type(registered_type(code).into())
            .args(Bytes::copy_from_slice(args).pack())
            .build()
    };
    let tx = TransactionBuilder::default()
        .output(
            packed::CellOutput::new_builder()
                .capacity((payload.capacity as u64).pack())
                .lock(script(&payload.lock_code_hash, &payload.lock_args))
                .type_(Some(script(&code, &args)).pack())
                .build(),
        )
        .output_data(Bytes::copy_from_slice(raw).pack())
        .build();
    let hash = tx.hash().as_slice().to_vec();
    let chain = seed_ckb_chain(&[BlockBuilder::default()
        .number(100u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1800).pack())
        .transaction(tx)
        .build()]);
    let mut batch = StoreBatch::new(&store);
    batch.put_spore(
        &cluster,
        &ObjectEntry {
            unread: None,
            standard: ObjectStandard::SporeCluster,
            collection_id: None,
            token_id: None,
            owner_lock_hash: None,
            name: Some("TypeID decoder".into()),
            description: Some(description),
            is_live: false,
            created_at_block: 99,
            created_at_tx: vec![0x78; 32],
            extra: ObjectExtra::SporeCluster,
        },
    );
    if !matches!(case, DecoderCellCase::Retired) {
        batch.put_cell(&hash, 0, &payload, 100);
        batch.put_cell_by_type(
            &type_hash,
            if matches!(case, DecoderCellCase::WrongIndexBlock) {
                99
            } else {
                100
            },
            &hash,
            0,
        );
        seed_tx(&mut batch, &hash, 100, 1);
    }
    if matches!(
        case,
        DecoderCellCase::LiveWithUnrelatedUsageMapping
            | DecoderCellCase::Retired
            | DecoderCellCase::NonElf
    ) {
        // A usage projection is neither the deployment directory nor this reader's authority.
        batch.put_script_reference_to_version(
            1,
            &type_hash,
            &if matches!(case, DecoderCellCase::LiveWithUnrelatedUsageMapping) {
                vec![0x99; 32]
            } else {
                ckb_hash::blake2b_256(elf).to_vec()
            },
        );
    }
    if matches!(case, DecoderCellCase::Duplicate) {
        batch.put_cell(&[0xff; 32], 0, &payload, 100);
        batch.put_cell_by_type(&type_hash, 100, &[0xff; 32], 0);
        seed_tx(&mut batch, &[0xff; 32], 100, 2);
    }
    batch.commit().unwrap();
    if matches!(
        case,
        DecoderCellCase::NoLocalReader | DecoderCellCase::MissingRawTransaction
    ) {
        let mut config = test_config(store);
        if matches!(case, DecoderCellCase::NoLocalReader) {
            config.ckb_db_path = "/nonexistent/ckbadger-type-id-decoder-test".into();
        }
        create_router(config).await
    } else {
        create_router(test_config_with_ckb_db_path(
            store.clone(),
            store,
            chain.path,
            Some(chain.cleanup),
        ))
        .await
    }
}

#[tokio::test]
async fn type_id_decoder_uses_current_cell_without_usage_mapping() {
    for case in [
        DecoderCellCase::LiveWithoutUsageMapping,
        DecoderCellCase::LiveWithUnrelatedUsageMapping,
    ] {
        let app = type_id_decoder_fixture(case).await;
        let (status, json) = get_json(
            &app,
            &format!("/spore/clusters/0x{}/insights", hex::encode([0x77; 32])),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{json}");
        let step = &json["currentPattern"]["steps"][0];
        assert_eq!(
            step["decoderBinaryHash"],
            "0x98b7af5e071c0d4af030447b25bb436ee4e9dd687daac7bca4bee7a0393b78e1",
            "{json}"
        );
        assert_eq!(step["description"]["status"], "supported", "{json}");
        assert_eq!(step["description"]["genes"].as_array().unwrap().len(), 6);
        assert_eq!(
            step["decoderReference"]["hash"],
            format!("0x{}", hex::encode([0x83; 32]))
        );
    }
}

#[tokio::test]
async fn type_id_decoder_retirement_never_reuses_historical_binary() {
    for case in [DecoderCellCase::Retired, DecoderCellCase::NonElf] {
        let app = type_id_decoder_fixture(case).await;
        let (status, json) = get_json(
            &app,
            &format!("/spore/clusters/0x{}/insights", hex::encode([0x77; 32])),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{json}");
        let step = &json["currentPattern"]["steps"][0];
        assert!(step["decoderBinaryHash"].is_null(), "{json}");
        assert_eq!(step["description"]["status"], "unsupported", "{json}");
        assert!(
            step["description"]["reason"]
                .as_str()
                .unwrap()
                .contains("current executable cell"),
            "{json}"
        );
    }
}

#[tokio::test]
async fn type_id_decoder_rejects_corrupt_current_proof_and_missing_raw_source() {
    for (case, reason) in [
        (DecoderCellCase::Duplicate, "multiple live"),
        (DecoderCellCase::WrongIndexBlock, "disagrees"),
        (DecoderCellCase::WrongDataHash, "data hash mismatch"),
        (DecoderCellCase::NoLocalReader, "requires local CKB"),
        (
            DecoderCellCase::MissingRawTransaction,
            "transaction missing in CKB store",
        ),
        // D-4b: a near miss is refused before the decoder's own Type ID
        // check: its type script hash is not the requested reference.
        (DecoderCellCase::NearMissHashType, "disagrees"),
    ] {
        let app = type_id_decoder_fixture(case).await;
        let (status, json) = get_json(
            &app,
            &format!("/spore/clusters/0x{}/insights", hex::encode([0x77; 32])),
        )
        .await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
        assert!(json["message"].as_str().unwrap().contains(reason), "{json}");
        assert!(
            json["message"]
                .as_str()
                .unwrap()
                .contains(&hex::encode([0x83; 32])),
            "{json}"
        );
    }
}

#[tokio::test]
async fn cluster_protocol_legacy_two_field_description_uses_owning_parser() {
    let app = cluster_protocol_fixture(4).await;
    let url = format!("/spore/clusters/0x{}", hex::encode([0x77; 32]));
    let (status, protocol) = get_json(&app, &format!("{url}/protocol")).await;
    assert_eq!(status, StatusCode::OK, "{protocol}");
    let (status, detail) = get_json(&app, &url).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(protocol["current"]["decoded"]["name"], "Genes");
    assert_eq!(
        protocol["current"]["decoded"]["description"], detail["description"],
        "{protocol}"
    );
    assert_eq!(protocol["current"]["fields"].as_array().unwrap().len(), 2);
}

/// Lane rd/api-lock-names (T SHOULD-3): a gallery row names its owner's lock by
/// the code the lock's pair runs. The rows' lock is the code hash 0x41… by
/// `type`. Where the indexer bound that Type ID to a binary the registry
/// registers by its data hash, the lock runs that family's code by another
/// reference: its name, with "type" beside it. Where the registry registers
/// 0x41… by `data` only, the lock by `type` runs no code it names: no name
/// crosses hash kinds.
#[tokio::test]
async fn by_pair_collection_gallery_rows_name_the_owner_lock_by_its_pair() {
    let gallery = |app: axum::Router| async move {
        let (status, gallery) = get_json(
            &app,
            &format!(
                "/spore/clusters/0x{}/gallery?limit=100",
                hex::encode([0x77; 32])
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{gallery}");
        gallery
    };
    let app = spore_genetics_fixture_seeded(false, 0, false, false, |store| {
        seed_block_headers_at(store, &[(99, 1_700_000_000_500), (100, 1_700_000_000_100)]);
        seed_family_run_by_its_type_id(store, &[0x3c; 32], &[0x41; 32], "Pair Lock");
    })
    .await;
    let json = gallery(app).await;
    let rows = json["data"].as_array().unwrap();
    assert_eq!(rows.len(), 8, "{json}");
    for row in rows {
        assert_eq!(row["lockHashType"], "type", "{row}");
        assert_eq!(row["lockKind"], "Pair Lock", "{row}");
        assert_eq!(row["lockKindBy"], "type", "{row}");
    }

    let app = spore_genetics_fixture_seeded(false, 0, false, false, |store| {
        seed_block_headers_at(store, &[(99, 1_700_000_000_500), (100, 1_700_000_000_100)]);
        seed_script_label(store, &[0x41; 32], 0, "Data Only Lock");
    })
    .await;
    let json = gallery(app).await;
    for row in json["data"].as_array().unwrap() {
        assert!(row["lockKind"].is_null(), "{row}");
        assert!(row["lockKindBy"].is_null(), "{row}");
    }
}

/// Lane rd/api-lock-names (T SHOULD-3): an item's cell versions name each
/// version's lock and type by the code the pair runs. The lock (0x41… by
/// `type`) runs a family registered by its binary's data hash, under a Type ID
/// the indexer bound to that binary: the family's name with "type" beside it.
/// The type (0x42… by `type`) has a family registered by `data` only: by
/// `type` it runs no code the registry names, and has no name.
#[tokio::test]
async fn by_pair_cell_versions_name_each_lock_and_type_by_its_pair() {
    let (store, id) = history_fixture();
    seed_family_run_by_its_type_id(&store, &[0x3c; 32], &[0x41; 32], "Pair Lock");
    seed_script_label(&store, &[0x42; 32], 0, "Data Only Type");
    let app = create_router(test_config(store)).await;
    let (status, json) = get_json(
        &app,
        &format!(
            "/assets/identities/did/items/0x{}/cell-versions",
            hex::encode(&id)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let rows = json["data"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{json}");
    for row in rows {
        assert_eq!(row["lockName"], "Pair Lock", "{row}");
        assert_eq!(row["lockNameBy"], "type", "{row}");
        assert!(row["typeName"].is_null(), "{row}");
        assert!(row["typeNameBy"].is_null(), "{row}");
    }
}
