use crate::common::*;
use ckb_types::{
    bytes::Bytes,
    core::{BlockBuilder, EpochNumberWithFraction, TransactionBuilder},
    packed,
    prelude::*,
};
use ckbadger_indexer::parser::registry::{ProtocolScript, PROTOCOL_REGISTRY};
use ckbadger_store::types::AddressBalance;

fn script(protocol: ProtocolScript, args: &[u8]) -> packed::Script {
    let network = ckbadger_indexer::parser::registry::Network::Mainnet;
    // a pair the protocol runs (resync/protocol-pairs: its hash type with it)
    let ((hash, hash_type), _) = PROTOCOL_REGISTRY
        .protocol_pairs_on(network)
        .filter(|(_, p)| *p == protocol)
        // a reference by type first, as the fixtures' cells are
        .min_by_key(|((hash, hash_type), _)| (*hash_type != 1, *hash, *hash_type))
        .unwrap();
    packed::Script::new_builder()
        .code_hash(packed::Byte32::from_slice(hash).unwrap())
        .hash_type(hash_type.into())
        .args(Bytes::copy_from_slice(args).pack())
        .build()
}
fn bytes(v: &[u8]) -> Vec<u8> {
    [(v.len() as u32).to_le_bytes().as_slice(), v].concat()
}
fn table(fields: &[Vec<u8>]) -> Vec<u8> {
    let mut offset = 4 * (fields.len() + 1);
    let mut result = ((offset + fields.iter().map(Vec::len).sum::<usize>()) as u32)
        .to_le_bytes()
        .to_vec();
    for field in fields {
        result.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += field.len();
    }
    for field in fields {
        result.extend_from_slice(field);
    }
    result
}

struct Fixture {
    app: axum::Router,
    store: Arc<CkbadgerStore>,
    owner: String,
    hash: Vec<u8>,
    balance: i128,
    occupied: i128,
}

async fn fixture() -> Fixture {
    fixture_with_cluster(true).await
}
async fn fixture_with_cluster(has_cluster: bool) -> Fixture {
    let store = test_store();
    seed_genesis_baseline(&store);
    let lock = packed::Script::new_builder()
        .code_hash([0x11; 32].pack())
        .hash_type(1u8.into())
        .args([0x22; 20].pack())
        .build();
    let owner = lock.calc_script_hash().as_slice().to_vec();
    let token = script(ProtocolScript::Sudt, &[0x30; 32]);
    let cluster = vec![0x40; 32];
    let mnft_class = vec![0x45; 24];
    let mut mnft_id = mnft_class.clone();
    mnft_id.extend_from_slice(&7u32.to_be_bytes());
    let bit_data = [
        0u32.to_le_bytes().as_slice(),
        &table(&[
            vec![0; 20],
            1_900_000_000u64.to_le_bytes().to_vec(),
            bytes(b"holder.bit"),
        ]),
    ]
    .concat();
    let mut dotbit_data = vec![0; 80];
    dotbit_data[32..52].copy_from_slice(&[0x63; 20]);
    dotbit_data[72..80].copy_from_slice(&1_950_000_000u64.to_le_bytes());
    // Four classes, both DAO phases, two token cells of one kind, two object
    // standards, and all non-.cell identity standards. Unknown typed is script.
    let kinds = vec![
        (None, vec![]),
        (
            Some(
                packed::Script::new_builder()
                    .code_hash([0x99; 32].pack())
                    .hash_type(2u8.into())
                    .build(),
            ),
            vec![],
        ),
        (Some(script(ProtocolScript::Dao, &[])), vec![0; 8]),
        (
            Some(script(ProtocolScript::Dao, &[])),
            5u64.to_le_bytes().to_vec(),
        ),
        (Some(token.clone()), 5u128.to_le_bytes().to_vec()),
        (Some(token.clone()), 9u128.to_le_bytes().to_vec()),
        (
            Some(script(ProtocolScript::SporeNft, &[0x41; 32])),
            table(&[
                bytes(b"text/plain"),
                bytes(b"hello"),
                if has_cluster { bytes(&cluster) } else { vec![] },
            ]),
        ),
        (
            Some(script(ProtocolScript::MnftToken, &mnft_id)),
            vec![0; 11],
        ),
        (Some(script(ProtocolScript::DidCkb, &[0x61; 20])), vec![]),
        (Some(script(ProtocolScript::BitCell, &[0x62; 32])), bit_data),
        (
            Some(script(ProtocolScript::DotbitAccount, &[0x63; 20])),
            dotbit_data,
        ),
    ];
    let outputs: Vec<_> = kinds
        .iter()
        .map(|(t, _)| {
            packed::CellOutput::new_builder()
                .capacity(100_000_000_000u64.pack())
                .lock(lock.clone())
                .type_(t.clone().pack())
                .build()
        })
        .collect();
    let tx = TransactionBuilder::default()
        .outputs(outputs.clone())
        .outputs_data(
            kinds
                .iter()
                .map(|(_, d)| Bytes::copy_from_slice(d).pack())
                .collect::<Vec<_>>(),
        )
        .build();
    let hash = tx.hash().as_slice().to_vec();
    let chain = seed_ckb_chain(&[BlockBuilder::default()
        .number(7u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1000).pack())
        .transaction(tx)
        .build()]);
    let mut batch = StoreBatch::new(&store);
    let mut occupied = 0i128;
    for (i, ((t, data), output)) in kinds.iter().zip(&outputs).enumerate() {
        let used =
            (8 + 33 + 20 + t.as_ref().map_or(0, |s| 33 + s.args().raw_data().len()) + data.len())
                as i64
                * 100_000_000;
        occupied += i128::from(used);
        let cell = LiveCellInfo {
            capacity: 100_000_000_000,
            lock_code_hash: [0x11; 32],
            lock_hash_type: 1,
            lock_args: vec![0x22; 20],
            type_code_hash: (t.as_ref().map(|s| s.code_hash().as_slice().to_vec()))
                .map(|hash| hash.try_into().unwrap()),
            type_hash_type: t.as_ref().map(|s| i16::from(s.hash_type().as_slice()[0])),
            type_args: t.as_ref().map(|s| s.args().raw_data().to_vec()),
            data_size: data.len() as i32,
            udt_amount: matches!(i, 4 | 5)
                .then(|| u128::from_le_bytes(data.as_slice().try_into().unwrap())),
            data_hash: Some(ckb_hash::blake2b_256(data).to_vec().try_into().unwrap()),
        };
        let actual_capacity: u64 = output.capacity().unpack();
        assert_eq!(actual_capacity, cell.capacity as u64);
        batch.put_cell(&hash, i as i16, &cell, 7);
        batch.put_cell_by_lock(&owner, 7, &hash, i as i16);
    }
    let balance = kinds.len() as i128 * 100_000_000_000;
    batch.put_addr_balance(
        &owner,
        &AddressBalance {
            balance,
            used_capacity: occupied,
            live_cells_count: kinds.len() as i32,
            total_cells_count: kinds.len() as i64,
            txs_count: 1,
            cellbase_txs_count: 0,
            first_seen_block: 7,
            first_seen_tx_idx: 0,
            last_activity_block: 7,
            last_activity_tx_idx: 0,
        },
    );
    put_token_in_batch_as_indexed(
        &mut batch,
        token.calc_script_hash().as_slice(),
        &TokenInfo {
            type_code_hash: token.code_hash().as_slice().to_vec(),
            hash_type: 1,
            type_args: vec![0x30; 32],
            standard: "sudt".into(),
            name: Some("Exact token".into()),
            symbol: Some("EXACT".into()),
            decimals: Some(8),
            max_supply: None,
            first_seen_block: 7,
            icon_url: None,
            description: None,
            transfers_count: 1,
            metadata_source: Some(ckbadger_store::types::TokenMetadataSource::Label),
            chain_metadata: None,
        },
    );
    batch.put_item_outpoint(ckbadger_store::ItemById::Spore, &hash, 6, &[0x41; 32]);
    batch.put_mnft_token_outpoint(&hash, 7, &mnft_id);
    batch.put_item_outpoint(ckbadger_store::ItemById::DidCkb, &hash, 8, &[0x61; 20]);
    batch.put_item_outpoint(ckbadger_store::ItemById::BitCell, &hash, 9, &[0x62; 32]);
    batch.put_dotbit_account_outpoint(&hash, 10, &[0x63; 20]);
    batch.put_dotbit_outpoint_by_account_id(&[0x63; 20], &hash, 10, AssetAction::Mint);
    batch.put_addr_token_by_balance(&owner, token.calc_script_hash().as_slice(), 14);
    batch.put_token_holder(token.calc_script_hash().as_slice(), &owner, 14);
    let deposit = |status| DaoDepositCacheEntry {
        capacity: 100_000_000_000,
        occupied_capacity: 10_200_000_000,
        deposit_block_number: 5,
        deposit_timestamp: 1_700_000_000_000,
        lock_script_hash: owner.clone(),
        deposit_ar: 10_000_000_000_000_000,
        status,
        withdraw_request_tx: None,
        withdraw_request_output_index: None,
        withdraw_request_block: None,
        withdraw_request_ar: None,
        withdraw_request_occupied_capacity: None,
        withdraw_block: None,
        withdraw_tx: None,
        withdraw_to_output_index: None,
        compensation: None,
        deposit_chain_time_ms: 1_700_000_000_000,
    };
    let mut active = deposit(0);
    active.deposit_block_number = 7;
    batch.put_dao_deposit(&ckbadger_store::keys::encode_outpoint(&hash, 2), &active);
    let previous_deposit = ckbadger_store::keys::encode_outpoint(&[0x91; 32], 0);
    let mut withdrawing = deposit(1);
    withdrawing.withdraw_request_tx = Some(hash.clone());
    withdrawing.withdraw_request_output_index = Some(3);
    withdrawing.withdraw_request_block = Some(7);
    withdrawing.withdraw_request_occupied_capacity = Some(10_200_000_000);
    withdrawing.withdraw_request_ar = Some(10_100_000_000_000_000);
    // The withdrawal-request belongs to this address even when the deposit did not.
    withdrawing.lock_script_hash = vec![0x88; 32];
    batch.put_dao_deposit(&previous_deposit, &withdrawing);
    batch.put_dao_by_withdraw_tx(&hash, 3, &previous_deposit);
    let object = |standard, collection_id, extra| ObjectEntry {
        unread: None,
        standard,
        collection_id,
        token_id: None,
        owner_lock_hash: Some(owner.clone()),
        name: None,
        description: None,
        is_live: true,
        created_at_block: 1,
        created_at_tx: vec![0x80; 32],
        extra,
    };
    batch.put_spore(
        &[0x41; 32],
        &object(
            ObjectStandard::Spore,
            Some(if has_cluster {
                cluster.clone()
            } else {
                ckbadger_store::types::SOLE_SPORES_SENTINEL_COLLECTION.to_vec()
            }),
            ObjectExtra::Spore {
                content_type: "text/plain".into(),
                content_length: 5,
                media_profile: SporeMediaProfile {
                    tier: CompositionTier::PureCkb,
                    ..Default::default()
                },
            },
        ),
    );
    let mut collection = object(
        ObjectStandard::SporeCluster,
        None,
        ObjectExtra::SporeCluster,
    );
    collection.name = Some("Spore group".into());
    batch.put_spore(&cluster, &collection);
    batch.put_mnft(
        &mnft_id,
        &object(
            ObjectStandard::MnftToken,
            Some(mnft_class.clone()),
            ObjectExtra::MnftToken {
                token_index: 7,
                characteristic: vec![0; 8],
                configure: 0,
                state: 0,
            },
        ),
    );
    let mut class = object(
        ObjectStandard::MnftClass,
        None,
        ObjectExtra::MnftClass {
            description: None,
            renderer: Some("https://example.org/{id}".into()),
            total: 1,
            issued: 1,
            configure: 0,
            composition_tier: CompositionTier::CentralizedMixture,
        },
    );
    class.name = Some("Current mNFT group".into());
    batch.put_mnft(&mnft_class, &class);
    for (id, standard, name, extra) in [
        (
            vec![0x61; 20],
            IdentityStandard::DidCkb,
            None,
            IdentityExtra::DidCkb,
        ),
        (
            vec![0x62; 32],
            IdentityStandard::BitCell,
            Some("holder.bit".into()),
            IdentityExtra::BitCell {
                account_id: vec![0x64; 20],
                expired_at: 1_900_000_000,
            },
        ),
        (
            vec![0x63; 20],
            IdentityStandard::DotBit,
            Some("original.bit".into()),
            IdentityExtra::DotBit {
                expired_at: Some(1_950_000_000),
                registered_at: Some(1),
                status: Some(0),
            },
        ),
    ] {
        batch.put_identity(
            &id,
            &IdentityEntry {
                unread: None,
                standard,
                owner_lock_hash: Some(owner.clone()),
                name,
                is_live: true,
                created_at_block: 1,
                created_at_tx: vec![0x81; 32],
                extra,
            },
        );
    }
    // Historical owner reverse metadata is deliberately unrelated to the live index.
    batch.put_identity(
        &[0x70; 20],
        &IdentityEntry {
            unread: None,
            standard: IdentityStandard::DidCkb,
            owner_lock_hash: Some(owner.clone()),
            name: None,
            is_live: false,
            created_at_block: 1,
            created_at_tx: vec![0x82; 32],
            extra: IdentityExtra::DidCkb,
        },
    );
    batch.commit().unwrap();
    seed_block_headers_at(&store, &[(5, 1_700_000_000_000), (7, 1_700_000_001_000)]);
    let mut header = store.get_block_header(7).unwrap().unwrap();
    header.dao[8..16].copy_from_slice(&10_200_000_000_000_000u64.to_le_bytes());
    let mut tip = StoreBatch::new(&store);
    tip.put_block_header(7, &header);
    tip.commit().unwrap();
    store
        .update_sync_status(|s| {
            s.tip_block_number = 7;
            s.tip_block_hash = header.hash.clone();
        })
        .unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store.clone(),
        chain.path,
        Some(chain.cleanup),
    ))
    .await;
    Fixture {
        app,
        store,
        owner: format!("0x{}", hex::encode(owner)),
        hash,
        balance,
        occupied,
    }
}
async fn get(app: &axum::Router, path: &str) -> (StatusCode, serde_json::Value) {
    let r = app
        .clone()
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = r.status();
    let body = r.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&body)
            .unwrap_or_else(|_| serde_json::json!({"body":String::from_utf8_lossy(&body)})),
    )
}

#[tokio::test]
async fn address_holdings_counts_all_four_classes_and_exact_capacity_partition() {
    let f = fixture().await;
    let before = f
        .store
        .get_cf(
            f.store.cf_cells(),
            &ckbadger_store::keys::encode_outpoint(&f.hash, 0),
        )
        .unwrap();
    let (status, json) = get(&f.app, &format!("/api/v1/addresses/{}/holdings", f.owner)).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["holdings"],
        serde_json::json!({"dao":2,"token":1,"object":2,"identity":3})
    );
    assert_eq!(json["liveCellsCount"], 11);
    assert_eq!(json["balance"], f.balance.to_string());
    assert_eq!(json["occupiedCapacity"], f.occupied.to_string());
    assert_eq!(json["depositCellsCount"], 1);
    assert_eq!(json["withdrawalRequestCellsCount"], 1);
    let number = |v: &serde_json::Value| v.as_str().unwrap().parse::<i128>().unwrap();
    // The balance in three parts, each true by its name (the lead's ruling, readability lane P1's
    // third round; review p-logic-chain MUST 3 and SHOULD 3): the whole capacity of its Nervos DAO
    // cells, what pays for the bytes of its other cells, and the rest of its other cells. The two
    // DAO cells are 1,000 CKB each and occupy 102 bytes each (8 capacity, a 53-byte lock, the DAO
    // type's 33 and its 8 bytes of data); the nine others are 1,000 CKB each.
    let dao_cells = 2 * 100_000_000_000i128;
    let dao_occupied = 2 * 102 * 100_000_000i128;
    let other_occupied = f.occupied - dao_occupied;
    assert_eq!(number(&json["daoCellsCapacity"]), dao_cells);
    assert_eq!(number(&json["otherCellsOccupiedCapacity"]), other_occupied);
    assert_eq!(
        number(&json["otherCellsFreeCapacity"]),
        9 * 100_000_000_000 - other_occupied
    );
    assert_eq!(
        number(&json["daoCellsCapacity"])
            + number(&json["otherCellsOccupiedCapacity"])
            + number(&json["otherCellsFreeCapacity"]),
        f.balance
    );
    // the old parts named a DAO cell's free part "DAO free" and the rest "free": gone
    assert!(json.get("freeCapacity").is_none(), "{json}");
    assert!(json.get("daoFreeCapacity").is_none(), "{json}");
    for (class, count) in [
        ("dao", 2),
        ("token", 2),
        ("object", 2),
        ("identity", 3),
        ("plain", 1),
        ("script", 1),
    ] {
        assert_eq!(json["classes"][class]["cellCount"], count);
    }
    assert_eq!(json["objectComposition"]["pureCkb"], 1);
    assert_eq!(json["objectComposition"]["centralizedMixture"], 1);
    assert_eq!(json["objectCollections"].as_array().unwrap().len(), 2);
    assert_eq!(
        f.store
            .get_cf(
                f.store.cf_cells(),
                &ckbadger_store::keys::encode_outpoint(&f.hash, 0)
            )
            .unwrap(),
        before
    );
}

#[tokio::test]
async fn address_cells_filter_before_paging_and_preserve_identity_evidence() {
    let f = fixture().await;
    let path = format!("/api/v1/addresses/{}/cells?class=identity&limit=1", f.owner);
    let (s, one) = get(&f.app, &path).await;
    assert_eq!(s, StatusCode::OK, "{one}");
    assert_eq!(one["data"][0]["display"]["standard"], "did_ckb");
    let cursor = one["nextCursor"].as_str().unwrap();
    let (s, two) = get(&f.app, &format!("{path}&cursor={cursor}")).await;
    assert_eq!(s, StatusCode::OK, "{two}");
    assert_eq!(two["data"][0]["display"]["name"], "holder.bit");
    assert_eq!(two["data"][0]["expiresAt"], 1_900_000_000u64);
    assert_eq!(two["data"][0]["heldSinceBlock"], 7); // current outpoint, not mint at 1
    let (s, three) = get(
        &f.app,
        &format!("{path}&cursor={}", two["nextCursor"].as_str().unwrap()),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{three}");
    assert_eq!(three["data"][0]["display"]["standard"], "dotbit");
    assert!(three["nextCursor"].is_null());
    let (s, wrong) = get(
        &f.app,
        &format!(
            "/api/v1/addresses/{}/cells?class=object&cursor={cursor}",
            f.owner
        ),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{wrong}");
}

#[tokio::test]
async fn address_holdings_rejects_orphan_live_index_and_inconsistent_aggregate() {
    let f = fixture().await;
    let mut batch = StoreBatch::new(&f.store);
    batch.put_cell_by_lock(&hex::decode(&f.owner[2..]).unwrap(), 7, &[0xee; 32], 0);
    batch.commit().unwrap();
    let (s, error) = get(&f.app, &format!("/api/v1/addresses/{}/holdings", f.owner)).await;
    assert_eq!(s, StatusCode::INTERNAL_SERVER_ERROR, "{error}");
    assert!(error.to_string().contains("eeeeeeee"), "{error}");
}

#[tokio::test]
async fn address_holdings_rejects_missing_known_metadata_and_never_reports_zero() {
    let f = fixture().await;
    f.store
        .delete_cf(
            f.store.cf_identity_data(),
            &ckbadger_store::keys::encode_identity_data_key(IdentityStandard::DidCkb, &[0x61; 20]),
        )
        .unwrap();
    let (s, error) = get(&f.app, &format!("/api/v1/addresses/{}/holdings", f.owner)).await;
    assert_eq!(s, StatusCode::INTERNAL_SERVER_ERROR, "{error}");
    assert!(
        error.to_string().contains("missing indexed identity"),
        "{error}"
    );
}

#[tokio::test]
async fn address_identity_held_since_follows_self_updates_but_not_transfer_or_remint() {
    for (same_owner, linked, expected) in [(true, true, 2), (false, true, 7), (true, false, 7)] {
        let f = fixture().await;
        let current = f.store.get_cell(&f.hash, 8, &f.store).unwrap().unwrap();
        let mut previous = current.cell.clone();
        if !same_owner {
            // A different lock: its args name another owner.
            previous.lock_args = vec![0x88; 20];
        }
        let mut b = StoreBatch::new(&f.store);
        // Consumed by the fixture's transaction at (7, 0), or by another one
        // at (4, 0).
        if linked {
            seed_tx_at(&mut b, &f.hash, 7, 0);
        } else {
            seed_tx_at(&mut b, &[0xa2; 32], 4, 0);
        }
        b.put_consumed_cell(&[0xa1; 32], 0, &previous, 2, if linked { 7 } else { 4 }, 0);
        b.put_item_outpoint(
            ckbadger_store::ItemById::DidCkb,
            &[0xa1; 32],
            0,
            &[0x61; 20],
        );
        b.commit().unwrap();
        let (s, j) = get(
            &f.app,
            &format!("/api/v1/addresses/{}/cells?class=identity&limit=1", f.owner),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{j}");
        assert_eq!(j["data"][0]["heldSinceBlock"], expected, "{j}");
    }
}

/// Review 15 / 27: the identity rows of a page resolve every predecessor's
/// consumer with one `tx_index` read for the page, not one per row.
#[tokio::test]
async fn address_identity_histories_resolve_consumers_once_per_page() {
    let f = fixture().await;
    let mut b = StoreBatch::new(&f.store);
    // The fixture's transaction at (7, 0) consumed an earlier incarnation of
    // the did:ckb (output 8) and of the .bit Cell (output 9).
    seed_tx_at(&mut b, &f.hash, 7, 0);
    for (previous, output, id, item) in [
        (
            [0xa1u8; 32],
            8i16,
            vec![0x61u8; 20],
            ckbadger_store::ItemById::DidCkb,
        ),
        (
            [0xa3; 32],
            9,
            vec![0x62; 32],
            ckbadger_store::ItemById::BitCell,
        ),
    ] {
        let current = f
            .store
            .get_cell(&f.hash, output, &f.store)
            .unwrap()
            .unwrap();
        b.put_consumed_cell(&previous, 0, &current.cell, 2, 7, 0);
        b.put_item_outpoint(item, &previous, 0, &id);
    }
    b.commit().unwrap();
    f.store.reset_read_call_counters();
    let (s, j) = get(
        &f.app,
        &format!("/api/v1/addresses/{}/cells?class=identity&limit=3", f.owner),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{j}");
    let held: Vec<_> = j["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["heldSinceBlock"].clone())
        .collect();
    assert_eq!(held.iter().filter(|block| **block == 2).count(), 2, "{j}");
    assert_eq!(f.store.multi_gets(ckbadger_store::CF_TX_INDEX), 1, "{j}");
}

#[tokio::test]
async fn address_dao_rows_use_current_lock_owned_cells_including_transferred_requests() {
    let f = fixture().await;
    let (s, j) = get(
        &f.app,
        &format!("/api/v1/addresses/{}/cells?class=dao", f.owner),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{j}");
    assert!(j["total"].is_null(), "class-filtered pages omit total: {j}");
    assert_eq!(j["data"][0]["dao"]["status"], "deposited");
    assert_eq!(j["data"][1]["dao"]["status"], "withdrawing");
    assert_eq!(
        j["data"][1]["dao"]["lockScriptHash"],
        format!("0x{}", "88".repeat(32))
    );
    assert_eq!(j["data"][1]["lockScriptHash"], f.owner);
}

#[tokio::test]
async fn address_transaction_cycles_are_nullable_with_explicit_status() {
    let store = test_store();
    let lock = [0x42; 32];
    for (i, cycles) in [None, Some(0), Some(-1), Some(123)].into_iter().enumerate() {
        let hash = [i as u8 + 1; 32];
        let height = i as i64 + 1;
        seed_committed_activity(&store, &lock, &hash, height, 0, 100, 0);
        let mut tx = store.get_tx_index(height, 0).unwrap().unwrap();
        tx.cycles = cycles;
        let mut b = StoreBatch::new(&store);
        b.put_tx_index(height, 0, &tx);
        b.commit().unwrap();
    }
    store
        .update_sync_status(|s| s.tip_block_number = 4)
        .unwrap();
    let app = create_router(test_config(store)).await;
    let (s, j) = get(
        &app,
        &format!("/api/v1/addresses/0x{}/transactions", hex::encode(lock)),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{j}");
    for row in j["data"].as_array().unwrap() {
        match row["blockNumber"].as_i64().unwrap() {
            4 => {
                assert_eq!(row["cycles"], 123);
                assert_eq!(row["cyclesStatus"], "complete");
            }
            3 => {
                assert!(row["cycles"].is_null());
                assert_eq!(row["cyclesStatus"], "failed");
            }
            _ => {
                assert!(row["cycles"].is_null());
                assert_eq!(row["cyclesStatus"], "pending");
            }
        }
    }
}

#[tokio::test]
async fn zero_amount_token_cells_keep_capacity_but_do_not_create_positive_balance_holdings() {
    let f = fixture().await;
    let mut zero = f
        .store
        .get_cell(&f.hash, 4, &f.store)
        .unwrap()
        .unwrap()
        .cell;
    let token = script(ProtocolScript::Sudt, &[0x31; 32]);
    zero.type_args = Some(vec![0x31; 32]);
    zero.udt_amount = Some(0);
    let mut metadata = f
        .store
        .get_token(
            f.store
                .get_cell(&f.hash, 4, &f.store)
                .unwrap()
                .unwrap()
                .type_script_hash()
                .as_ref()
                .unwrap(),
        )
        .unwrap()
        .unwrap();
    metadata.type_args = vec![0x31; 32];
    let owner = hex::decode(&f.owner[2..]).unwrap();
    let mut balance = f.store.get_addr_balance(&owner).unwrap().unwrap();
    balance.balance += i128::from(zero.capacity);
    balance.used_capacity += i128::from(zero.occupied_capacity());
    balance.live_cells_count += 1;
    let mut b = StoreBatch::new(&f.store);
    b.put_cell(&[0xc1; 32], 0, &zero, 7);
    b.put_cell_by_lock(&owner, 7, &[0xc1; 32], 0);
    b.put_token(token.calc_script_hash().as_slice(), &metadata);
    b.put_addr_balance(&owner, &balance);
    b.commit().unwrap();
    let (s, j) = get(&f.app, &format!("/api/v1/addresses/{}/holdings", f.owner)).await;
    assert_eq!(s, StatusCode::OK, "{j}");
    assert_eq!(j["classes"]["token"]["cellCount"], 3);
    assert_eq!(
        j["holdings"]["token"], 1,
        "zero token amounts have no positive balance holding"
    );
    let (s, tokens) = get(&f.app, &format!("/api/v1/addresses/{}/tokens", f.owner)).await;
    assert_eq!(s, StatusCode::OK, "{tokens}");
    assert_eq!(tokens["data"].as_array().unwrap().len(), 1);
    assert_eq!(tokens["data"][0]["balance"], "14");
}

#[tokio::test]
async fn sparse_class_page_counts_full_owner_set_without_node_reads_for_summary() {
    let f = fixture().await;
    let owner = hex::decode(&f.owner[2..]).unwrap();
    let plain = f
        .store
        .get_cell(&f.hash, 0, &f.store)
        .unwrap()
        .unwrap()
        .cell;
    let mut balance = f.store.get_addr_balance(&owner).unwrap().unwrap();
    let mut b = StoreBatch::new(&f.store);
    for n in 0..2048i16 {
        b.put_cell(&[0xa3; 32], n, &plain, 1);
        b.put_cell_by_lock(&owner, 1, &[0xa3; 32], n);
    }
    balance.balance += i128::from(plain.capacity) * 2048;
    balance.used_capacity += i128::from(plain.occupied_capacity()) * 2048;
    balance.live_cells_count += 2048;
    b.put_addr_balance(&owner, &balance);
    b.commit().unwrap();
    // The summary needs only indexed domain/payload evidence, not raw node data.
    let app = create_router(test_config(f.store.clone())).await;
    let start = std::time::Instant::now();
    let (s, j) = get(&app, &format!("/api/v1/addresses/{}/holdings", f.owner)).await;
    eprintln!("D3 2059-cell streaming summary: {:?}", start.elapsed());
    assert_eq!(s, StatusCode::OK, "{j}");
    assert_eq!(j["liveCellsCount"], 2059);
    let (s, j) = get(
        &f.app,
        &format!("/api/v1/addresses/{}/cells?class=identity&limit=1", f.owner),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{j}");
    assert!(
        j["total"].is_null(),
        "class-filtered pages omit total so they need not scan all live cells: {j}"
    );
    assert_eq!(j["data"].as_array().unwrap().len(), 1);
    assert!(j["nextCursor"].is_string());

    // Unfiltered pages use the address balance aggregate for total and still
    // page without a full owner scan for the row set.
    let (s, all) = get(
        &f.app,
        &format!("/api/v1/addresses/{}/cells?limit=1", f.owner),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{all}");
    assert_eq!(all["total"], 2059);
    assert_eq!(all["data"].as_array().unwrap().len(), 1);
    assert!(all["nextCursor"].is_string());
}

#[tokio::test]
async fn address_holdings_rejects_inconsistent_persisted_balance() {
    let f = fixture().await;
    let owner = hex::decode(&f.owner[2..]).unwrap();
    let mut balance = f.store.get_addr_balance(&owner).unwrap().unwrap();
    balance.balance += 1;
    f.store.put_addr_balance_direct(&owner, &balance).unwrap();
    let (s, j) = get(&f.app, &format!("/api/v1/addresses/{}/holdings", f.owner)).await;
    assert_eq!(s, StatusCode::INTERNAL_SERVER_ERROR, "{j}");
    assert!(j.to_string().contains("aggregate disagrees"), "{j}");
}

/// RE-PINNED 2026-12-06 by the owner's ruling (round 3 after the gate's
/// question; his answer "2 按你的建议", the recommendation "我建议算较早的，因为
/// 持有人一直没变"): this test pinned the refusal of a cell whose creating
/// transaction consumed two cells of its did:ckb id ("multiple predecessors
/// in one transaction"). An id that can have several cells
/// (`several_live_cells_an_id`) can have two consumed by one transaction, and
/// a cell made from cells of its own holder is held since the EARLIEST of
/// their starts: here both were created at block 2, so the did:ckb cell
/// (created at 7) is held since 2. An id that keeps one cell a transaction
/// (a `.cell` name) still refuses a second predecessor
/// (`a_cell_from_its_holders_cells_is_held_since_the_earliest`, the unit
/// test of `identity_held_since`).
#[tokio::test]
async fn address_identity_history_reads_two_predecessors_of_its_holder_from_the_earlier() {
    let f = fixture().await;
    let cell = f
        .store
        .get_cell(&f.hash, 8, &f.store)
        .unwrap()
        .unwrap()
        .cell;
    let mut b = StoreBatch::new(&f.store);
    seed_tx_at(&mut b, &f.hash, 7, 0);
    for hash in [[0xb1; 32], [0xb2; 32]] {
        b.put_consumed_cell(&hash, 0, &cell, 2, 7, 0);
        b.put_item_outpoint(ckbadger_store::ItemById::DidCkb, &hash, 0, &[0x61; 20]);
    }
    b.commit().unwrap();
    let (s, j) = get(
        &f.app,
        &format!(
            "/api/v1/addresses/{}/cells?class=identity&limit=10",
            f.owner
        ),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{j}");
    let did = j["data"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["outputIndex"] == 8))
        .unwrap_or_else(|| panic!("the did:ckb cell: {j}"));
    assert_eq!(did["heldSinceBlock"], 2, "{did}");
}

#[tokio::test]
async fn address_named_dotcell_rights_do_not_add_physical_identity_cells_or_capacity() {
    let f = fixture().await;
    let owner = hex::decode(&f.owner[2..]).unwrap();
    let id = ckbadger_store::types::derive_dotcell_id("named");
    let mut b = StoreBatch::new(&f.store);
    b.put_identity(
        &id,
        &IdentityEntry {
            unread: None,
            standard: IdentityStandard::DotCell,
            owner_lock_hash: None,
            name: Some("named.cell".into()),
            is_live: true,
            created_at_block: 1,
            created_at_tx: vec![0xdd; 32],
            extra: IdentityExtra::DotCell {
                label: "named".into(),
                namespace_args: [0; 20],
                first_byte: 1,
                expired_at: 1_950_000_000,
                owner: ckbadger_store::types::ParticipantId::LockPrefix(
                    owner[..20].try_into().unwrap(),
                ),
                manager: ckbadger_store::types::ParticipantId::LockPrefix([0; 20]),
                next_id: [0; 20],
                records_hash: [0; 32],
                records: vec![],
                parent_id: None,
            },
        },
    );
    b.put_dotcell_name_by_owner(&owner[..20], &id);
    b.commit().unwrap();
    let (s, j) = get(&f.app, &format!("/api/v1/addresses/{}/holdings", f.owner)).await;
    assert_eq!(s, StatusCode::OK, "{j}");
    assert_eq!(j["holdings"]["identity"], 3);
    assert_eq!(j["balance"], f.balance.to_string());
    let (s, names) = get(
        &f.app,
        &format!("/api/v1/addresses/{}/dotcell-names", f.owner),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{names}");
    assert_eq!(names["data"][0]["name"], "named.cell");
}

/// Every row of an address page names the cell's own lock and type script
/// hashes, whichever class it falls in: the script hashes are derived from
/// the payload's fields, and a row must show exactly the hash ckb-types
/// computes for that script (plain, unknown typed, DAO, token, object and
/// identity rows).
#[tokio::test]
async fn address_cell_rows_name_their_own_lock_and_type_script_hashes() {
    let f = fixture().await;
    let (s, j) = get(
        &f.app,
        &format!("/api/v1/addresses/{}/cells?limit=100", f.owner),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{j}");
    let hex_hash = |script: &packed::Script| {
        format!("0x{}", hex::encode(script.calc_script_hash().as_slice()))
    };
    let mut mnft_id = vec![0x45; 24];
    mnft_id.extend_from_slice(&7u32.to_be_bytes());
    let unknown = packed::Script::new_builder()
        .code_hash([0x99; 32].pack())
        .hash_type(2u8.into())
        .build();
    let expected: Vec<(i64, &str, Option<String>)> = vec![
        (0, "plain", None),
        (1, "script", Some(hex_hash(&unknown))),
        (2, "dao", Some(hex_hash(&script(ProtocolScript::Dao, &[])))),
        (3, "dao", Some(hex_hash(&script(ProtocolScript::Dao, &[])))),
        (
            4,
            "token",
            Some(hex_hash(&script(ProtocolScript::Sudt, &[0x30; 32]))),
        ),
        (
            5,
            "token",
            Some(hex_hash(&script(ProtocolScript::Sudt, &[0x30; 32]))),
        ),
        (
            6,
            "object",
            Some(hex_hash(&script(ProtocolScript::SporeNft, &[0x41; 32]))),
        ),
        (
            7,
            "object",
            Some(hex_hash(&script(ProtocolScript::MnftToken, &mnft_id))),
        ),
        (
            8,
            "identity",
            Some(hex_hash(&script(ProtocolScript::DidCkb, &[0x61; 20]))),
        ),
        (
            9,
            "identity",
            Some(hex_hash(&script(ProtocolScript::BitCell, &[0x62; 32]))),
        ),
        (
            10,
            "identity",
            Some(hex_hash(&script(
                ProtocolScript::DotbitAccount,
                &[0x63; 20],
            ))),
        ),
    ];
    let rows = j["data"].as_array().unwrap();
    assert_eq!(rows.len(), expected.len(), "{j}");
    for (index, class, type_hash) in expected {
        let row = rows
            .iter()
            .find(|row| row["outputIndex"] == index)
            .unwrap_or_else(|| panic!("row {index} missing: {j}"));
        assert_eq!(row["class"], class, "row {index}: {row}");
        assert_eq!(row["lockScriptHash"], f.owner, "row {index}: {row}");
        match type_hash {
            Some(hash) => assert_eq!(row["typeScriptHash"], hash, "row {index}: {row}"),
            None => assert!(row["typeScriptHash"].is_null(), "row {index}: {row}"),
        }
    }
}

#[tokio::test]
async fn address_producer_wire_contract_preserves_required_nullable_fields() {
    let f = fixture().await;
    let (s, cells) = get(&f.app, &format!("/api/v1/addresses/{}/cells", f.owner)).await;
    assert_eq!(s, StatusCode::OK, "{cells}");
    for cell in cells["data"].as_array().unwrap() {
        for key in [
            "txHash",
            "outputIndex",
            "capacity",
            "occupiedCapacity",
            "lockScriptHash",
            "typeScriptHash",
            "typeCodeHash",
            "typeHashType",
            "dataSize",
            "createdAtBlock",
            "class",
            "typeCellType",
            "display",
            "expiresAt",
            "heldSinceBlock",
            "dao",
        ] {
            assert!(cell.get(key).is_some(), "missing {key}: {cell}");
        }
        assert!(cell.get("commonKnowledgeSize").is_none());
    }
    assert!(cells["data"][0]["typeScriptHash"].is_null());
    assert!(cells["data"][0]["display"].is_null());
    let (s, holdings) = get(&f.app, &format!("/api/v1/addresses/{}/holdings", f.owner)).await;
    assert_eq!(s, StatusCode::OK, "{holdings}");
    eprintln!("D3_CELLS_JSON={cells}");
    eprintln!("D3_HOLDINGS_JSON={holdings}");
}

/// Seal kinds (A0-2): an address's cells class each cell as its cell page
/// does. Every live cell of the fixture — plain, an unregistered type, a
/// Nervos DAO deposit and a withdrawal request, two sUDT cells, a Spore in a
/// cluster, an mNFT, did:ckb, a .bit cell and a .bit account — is served on
/// `/addresses/{a}/cells` (both orders) with the `typeCellType` of
/// `/cells/{tx}/{i}`, from the one `transaction_structure::cell_type`, and
/// with its `display`. The one difference in `display` is the mNFT's
/// collection, documented in `docs/API.md` (AddressCell): a current holding
/// names its class's current name and composition, where the cell page keeps
/// only the class id its bytes prove. The display kind, which classes the
/// cell, is the same for every kind.
#[tokio::test]
async fn address_cells_serve_the_cell_detail_class_of_every_kind() {
    let f = fixture().await;
    // The cell page proves each cell's canonical location: the creating
    // transaction's rows, as the indexer writes them beside its outputs.
    let mut b = StoreBatch::new(&f.store);
    b.put_tx_hash_map(&f.hash, 7, 0);
    b.put_tx_index(
        7,
        0,
        &TxIndexEntry {
            tx_hash: f.hash.clone().try_into().unwrap(),
            is_cellbase: false,
            timestamp: 1_700_000_001_000,
            inputs_count: 0,
            outputs_count: 11,
            fee: 0,
            tx_size: 1000,
            cycles: None,
            semantic_tags: 0,
        },
    );
    b.commit().unwrap();
    let (s, j) = get(
        &f.app,
        &format!("/api/v1/addresses/{}/cells?limit=100", f.owner),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{j}");
    let expected = [
        (0, "plain", None),
        (1, "typed", None),
        (2, "nervos-dao", None),
        (3, "nervos-dao", None),
        (4, "sudt", Some("token")),
        (5, "sudt", Some("token")),
        (6, "spore", Some("object")),
        (7, "m-nft", Some("object")),
        (8, "did-ckb", Some("identity")),
        (9, "bit-cell", Some("identity")),
        (10, "bit-account", Some("identity")),
    ];
    let rows = j["data"].as_array().unwrap();
    assert_eq!(rows.len(), expected.len(), "{j}");
    for (index, type_cell_type, display_kind) in expected {
        let row = rows
            .iter()
            .find(|row| row["outputIndex"] == index)
            .unwrap_or_else(|| panic!("row {index} missing: {j}"));
        let (s, cell) = get(
            &f.app,
            &format!("/api/v1/cells/0x{}/{index}", hex::encode(&f.hash)),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "cell {index}: {cell}");
        assert_eq!(row["typeCellType"], type_cell_type, "row {index}: {row}");
        assert_eq!(
            row["typeCellType"], cell["typeCellType"],
            "row {index} ({type_cell_type})"
        );
        assert_eq!(
            row["display"]["kind"].as_str(),
            display_kind,
            "row {index}: {row}"
        );
        assert_eq!(
            row["display"]["kind"], cell["display"]["kind"],
            "row {index} ({type_cell_type})"
        );
        if type_cell_type == "m-nft" {
            let mut holding = row["display"].clone();
            assert_eq!(holding["collectionName"], "Current mNFT group", "{row}");
            assert_eq!(holding["compositionTier"], "centralized_mixture", "{row}");
            assert!(
                cell["display"]["collectionName"].is_null()
                    && cell["display"]["compositionTier"].is_null(),
                "{cell}"
            );
            holding["collectionName"] = serde_json::Value::Null;
            holding["compositionTier"] = serde_json::Value::Null;
            assert_eq!(holding, cell["display"], "row {index}");
        } else {
            assert_eq!(
                row["display"], cell["display"],
                "row {index} ({type_cell_type})"
            );
        }
    }
    let token = rows.iter().find(|row| row["outputIndex"] == 4).unwrap();
    assert_eq!(token["display"]["amount"], "5", "{token}");
    assert_eq!(token["display"]["symbol"], "EXACT", "{token}");
    let spore = rows.iter().find(|row| row["outputIndex"] == 6).unwrap();
    assert_eq!(spore["display"]["collectionName"], "Spore group", "{spore}");
    let account = rows.iter().find(|row| row["outputIndex"] == 10).unwrap();
    assert_eq!(account["display"]["name"], "original.bit", "{account}");
    // The capacity order serves the same rows through the same descriptor.
    let (s, dao) = get(
        &f.app,
        &format!(
            "/api/v1/addresses/{}/cells?class=dao&order=capacity",
            f.owner
        ),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{dao}");
    let dao = dao["data"].as_array().unwrap();
    assert_eq!(dao.len(), 2, "{dao:?}");
    for row in dao {
        assert_eq!(row["typeCellType"], "nervos-dao", "{row}");
        assert!(row["display"].is_null(), "{row}");
    }
}

#[tokio::test]
async fn address_holdings_does_not_include_completed_original_depositor_history() {
    let f = fixture().await;
    let mut old = f
        .store
        .get_dao_deposit(&ckbadger_store::keys::encode_outpoint(&f.hash, 2))
        .unwrap()
        .unwrap();
    old.status = 2;
    old.withdraw_request_tx = Some(vec![0xf1; 32]);
    old.withdraw_request_output_index = Some(0);
    old.withdraw_request_block = Some(7);
    old.withdraw_request_ar = Some(10_100_000_000_000_000);
    old.withdraw_request_occupied_capacity = Some(old.occupied_capacity);
    old.withdraw_tx = Some(vec![0xf2; 32]);
    old.withdraw_block = Some(8);
    old.withdraw_to_output_index = Some(0);
    old.compensation = Some(898_000_000);
    let mut b = StoreBatch::new(&f.store);
    b.put_dao_deposit(&ckbadger_store::keys::encode_outpoint(&[0xf0; 32], 0), &old);
    b.commit().unwrap();
    let (s, j) = get(&f.app, &format!("/api/v1/addresses/{}/holdings", f.owner)).await;
    assert_eq!(s, StatusCode::OK, "{j}");
    assert_eq!(j["holdings"]["dao"], 2);
    assert_eq!(j["daoUnclaimedCompensation"], "2694000000");
}

/// A type hash byte outside 0..=255 is never truncated to a byte: the store
/// refuses to write such a payload, naming the outpoint, and stages nothing
/// (it refuses to read one too: `ckbadger-store` `types::tests`), so holdings
/// can never be handed one.
#[tokio::test]
async fn address_holdings_cell_with_noncanonical_type_hash_byte_is_never_stored() {
    let f = fixture().await;
    let mut invalid = f
        .store
        .get_cell(&f.hash, 1, &f.store)
        .unwrap()
        .unwrap()
        .cell;
    invalid.type_hash_type = Some(257);
    let mut b = StoreBatch::new(&f.store);
    let error = b
        .put_cell_payload_by_outpoint(&[0xf3; 32], 0, &invalid)
        .expect_err("type hash_type 257 must not be stored")
        .to_string();
    assert!(
        error.contains("type hash_type 257 is not a byte"),
        "{error}"
    );
    assert!(error.contains(&hex::encode([0xf3; 32])), "{error}");
    assert!(b.is_empty(), "nothing staged");
}

#[tokio::test]
async fn address_dotcell_ring_root_is_script_infrastructure_not_an_identity() {
    let f = fixture().await;
    let owner = hex::decode(&f.owner[2..]).unwrap();
    let t = script(ProtocolScript::DotCellAccount, &[0x33; 20]);
    let mut root = f
        .store
        .get_cell(&f.hash, 1, &f.store)
        .unwrap()
        .unwrap()
        .cell;
    root.type_code_hash = Some(t.code_hash().as_slice().to_vec().try_into().unwrap());
    root.type_hash_type = Some(1);
    root.type_args = Some(vec![0x33; 20]);
    root.data_size = 144;
    let mut balance = f.store.get_addr_balance(&owner).unwrap().unwrap();
    balance.balance += i128::from(root.capacity);
    balance.used_capacity += i128::from(root.occupied_capacity());
    balance.live_cells_count += 1;
    let mut b = StoreBatch::new(&f.store);
    b.put_cell(&[0xf4; 32], 0, &root, 7);
    b.put_cell_by_lock(&owner, 7, &[0xf4; 32], 0);
    b.put_item_outpoint(
        ckbadger_store::ItemById::DotCell,
        &[0xf4; 32],
        0,
        &ckbadger_store::types::derive_dotcell_id(""),
    );
    b.put_dotcell_ring(
        &[0x33; 20],
        &ckbadger_store::types::DotCellRingRoot {
            unread: None,
            root_tx_hash: vec![0xf4; 32],
            root_output_index: 0,
            first_id: [0; 20],
            created_at_block: 7,
        },
    );
    b.put_addr_balance(&owner, &balance);
    b.commit().unwrap();
    let (s, j) = get(&f.app, &format!("/api/v1/addresses/{}/holdings", f.owner)).await;
    assert_eq!(s, StatusCode::OK, "{j}");
    assert_eq!(j["classes"]["script"]["cellCount"], 2);
    assert_eq!(j["holdings"]["identity"], 3);
}

/// What the store records of a live `.bit` AccountCell that names no account
/// (the DAS root AccountCell): the indexer's marker, or (a lost row) nothing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RootAccountCellRecord {
    NoAccountMarker,
    Nothing,
}

/// An address holding the DAS root AccountCell beside one plain cell, as the
/// indexer leaves them on both sync paths: the root cell (account hash, the
/// all-zero account id, a next id, `expired_at = u64::MAX`, no name) gets no
/// account id row, only the protocol infrastructure row
/// (`object_outpoints`, `PROTOCOL_INFRASTRUCTURE_OUTPUT`). Block 7, one transaction, its
/// canonical rows written so the cell page can place the cells.
async fn das_root_account_cell_fixture(
    record: RootAccountCellRecord,
) -> (axum::Router, String, Vec<u8>, i128) {
    let store = test_store();
    seed_genesis_baseline(&store);
    let lock = packed::Script::new_builder()
        .code_hash([0x11; 32].pack())
        .hash_type(1u8.into())
        .args([0x22; 20].pack())
        .build();
    let owner = lock.calc_script_hash().as_slice().to_vec();
    let mut root_data = vec![0x11; 32];
    root_data.extend_from_slice(&[0; 20]);
    root_data.extend_from_slice(&[0x22; 20]);
    root_data.extend_from_slice(&u64::MAX.to_le_bytes());
    let account_type = script(ProtocolScript::DotbitAccount, &[]);
    let kinds = [(None, vec![]), (Some(account_type), root_data)];
    let outputs: Vec<_> = kinds
        .iter()
        .map(|(t, _)| {
            packed::CellOutput::new_builder()
                .capacity(100_000_000_000u64.pack())
                .lock(lock.clone())
                .type_(t.clone().pack())
                .build()
        })
        .collect();
    let tx = TransactionBuilder::default()
        .outputs(outputs)
        .outputs_data(
            kinds
                .iter()
                .map(|(_, d)| Bytes::copy_from_slice(d).pack())
                .collect::<Vec<_>>(),
        )
        .build();
    let hash = tx.hash().as_slice().to_vec();
    let chain = seed_ckb_chain(&[BlockBuilder::default()
        .number(7u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1000).pack())
        .transaction(tx)
        .build()]);
    let mut batch = StoreBatch::new(&store);
    let mut occupied = 0i128;
    for (i, (t, data)) in kinds.iter().enumerate() {
        let cell = LiveCellInfo {
            capacity: 100_000_000_000,
            lock_code_hash: [0x11; 32],
            lock_hash_type: 1,
            lock_args: vec![0x22; 20],
            type_code_hash: (t.as_ref().map(|s| s.code_hash().as_slice().to_vec()))
                .map(|hash| hash.try_into().unwrap()),
            type_hash_type: t.as_ref().map(|s| i16::from(s.hash_type().as_slice()[0])),
            type_args: t.as_ref().map(|s| s.args().raw_data().to_vec()),
            data_size: data.len() as i32,
            udt_amount: None,
            data_hash: Some(ckb_hash::blake2b_256(data).to_vec().try_into().unwrap()),
        };
        occupied += i128::from(cell.occupied_capacity());
        batch.put_cell(&hash, i as i16, &cell, 7);
        batch.put_cell_by_lock(&owner, 7, &hash, i as i16);
    }
    if record == RootAccountCellRecord::NoAccountMarker {
        // The DAS root AccountCell is protocol infrastructure: its own kind
        // (store layout 15).
        batch.put_protocol_infrastructure_outpoint(&hash, 1);
    }
    batch.put_addr_balance(
        &owner,
        &AddressBalance {
            balance: 200_000_000_000,
            used_capacity: occupied,
            live_cells_count: 2,
            total_cells_count: 2,
            txs_count: 1,
            cellbase_txs_count: 0,
            first_seen_block: 7,
            first_seen_tx_idx: 0,
            last_activity_block: 7,
            last_activity_tx_idx: 0,
        },
    );
    batch.put_tx_hash_map(&hash, 7, 0);
    batch.put_tx_index(
        7,
        0,
        &TxIndexEntry {
            tx_hash: hash.clone().try_into().unwrap(),
            is_cellbase: false,
            timestamp: 1_700_000_001_000,
            inputs_count: 0,
            outputs_count: 2,
            fee: 0,
            tx_size: 1000,
            cycles: None,
            semantic_tags: 0,
        },
    );
    batch.commit().unwrap();
    seed_block_headers_at(&store, &[(7, 1_700_000_001_000)]);
    let mut header = store.get_block_header(7).unwrap().unwrap();
    header.dao[8..16].copy_from_slice(&10_200_000_000_000_000u64.to_le_bytes());
    let mut tip = StoreBatch::new(&store);
    tip.put_block_header(7, &header);
    tip.commit().unwrap();
    store
        .update_sync_status(|s| {
            s.tip_block_number = 7;
            s.tip_block_hash = header.hash.clone();
        })
        .unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store.clone(),
        chain.path,
        Some(chain.cleanup),
    ))
    .await;
    (app, format!("0x{}", hex::encode(owner)), hash, occupied)
}

/// The DAS root AccountCell on the address routes (lane "rvom harvest, no
/// re-sync", round 3, item 1; the reader's finding 1, mainnet data today):
/// the indexer records that it names no account (the marker), so it is no
/// item, and the address lists it as the ordinary cell it is, as the cell
/// page and the transaction detail do (A3: no display). Both routes answered
/// 500 "missing indexed identity outpoint".
#[tokio::test]
async fn address_routes_list_the_das_root_account_cell_as_the_ordinary_cell_it_is() {
    let (app, owner, hash, occupied) =
        das_root_account_cell_fixture(RootAccountCellRecord::NoAccountMarker).await;
    let (s, j) = get(&app, &format!("/api/v1/addresses/{owner}/holdings")).await;
    assert_eq!(s, StatusCode::OK, "{j}");
    assert_eq!(
        j["holdings"],
        serde_json::json!({"dao":0,"token":0,"object":0,"identity":0}),
        "{j}"
    );
    assert_eq!(j["liveCellsCount"], 2, "{j}");
    assert_eq!(j["balance"], "200000000000", "{j}");
    assert_eq!(j["occupiedCapacity"], occupied.to_string(), "{j}");
    assert_eq!(j["classes"]["plain"]["cellCount"], 1, "{j}");
    assert_eq!(j["classes"]["script"]["cellCount"], 1, "{j}");
    assert_eq!(j["classes"]["identity"]["cellCount"], 0, "{j}");

    let (s, j) = get(&app, &format!("/api/v1/addresses/{owner}/cells?limit=100")).await;
    assert_eq!(s, StatusCode::OK, "{j}");
    let rows = j["data"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{j}");
    let root = rows
        .iter()
        .find(|row| row["outputIndex"] == 1)
        .unwrap_or_else(|| panic!("the root AccountCell's row: {j}"));
    assert_eq!(root["class"], "script", "{root}");
    assert_eq!(root["typeCellType"], "bit-account", "{root}");
    assert!(root["display"].is_null(), "{root}");
    assert!(root["expiresAt"].is_null(), "{root}");
    assert!(root["heldSinceBlock"].is_null(), "{root}");
    assert_eq!(root["dataSize"], 80, "{root}");
    // the cell page says the same of it
    let (s, cell) = get(&app, &format!("/api/v1/cells/0x{}/1", hex::encode(&hash))).await;
    assert_eq!(s, StatusCode::OK, "{cell}");
    assert!(cell["display"].is_null(), "{cell}");
    assert_eq!(cell["typeCellType"], root["typeCellType"], "{cell}");
    // and the address's identities are none
    let (s, j) = get(
        &app,
        &format!("/api/v1/addresses/{owner}/cells?class=identity"),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{j}");
    assert_eq!(j["data"], serde_json::json!([]), "{j}");
}

/// A live `.bit` AccountCell whose out point the store holds neither an
/// account id nor the no-account marker for has lost a row of the indexer's:
/// still an error, naming the out point (round 3, item 1).
#[tokio::test]
async fn address_routes_refuse_a_bit_account_cell_with_neither_its_account_nor_the_marker() {
    let (app, owner, hash, _) = das_root_account_cell_fixture(RootAccountCellRecord::Nothing).await;
    for path in [
        format!("/api/v1/addresses/{owner}/holdings"),
        format!("/api/v1/addresses/{owner}/cells?limit=100"),
    ] {
        let (s, error) = get(&app, &path).await;
        assert_eq!(s, StatusCode::INTERNAL_SERVER_ERROR, "{path}: {error}");
        let message = error["message"].as_str().unwrap_or_default();
        // Re-pinned in re-sync round C: the record is the one every item
        // protocol's out point has (`recorded_protocol_item`); its words
        // name the item id and the unindexed-protocol marker.
        assert!(
            message.contains(&format!("0x{}:1", hex::encode(&hash)))
                && message.contains("neither its item id nor the unindexed-protocol marker"),
            "{path}: {error}"
        );
    }
}

#[tokio::test]
async fn address_clusterless_spore_uses_no_fabricated_onchain_collection() {
    let f = fixture_with_cluster(false).await;
    let (s, j) = get(&f.app, &format!("/api/v1/addresses/{}/holdings", f.owner)).await;
    assert_eq!(s, StatusCode::OK, "{j}");
    let group = j["objectCollections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["standard"] == "spore")
        .unwrap();
    assert!(group["id"].is_null());
    assert!(group["name"].is_null());
    assert_eq!(group["itemCount"], 1);
    let (s, j) = get(
        &f.app,
        &format!("/api/v1/addresses/{}/cells?class=object&limit=1", f.owner),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{j}");
    assert!(j["data"][0]["display"]["collectionId"].is_null());
}

/// Consistency round C14 (A6): the Holdings section opens one collection in place, so the
/// object cells page filters by the collection the holdings summary grouped them under —
/// before paging, read path only.
#[tokio::test]
async fn address_object_cells_filter_by_collection_before_paging() {
    let f = fixture().await;
    let cluster = format!("0x{}", hex::encode([0x40u8; 32]));
    let class = format!("0x{}", hex::encode([0x45u8; 24]));
    let (s, summary) = get(&f.app, &format!("/api/v1/addresses/{}/holdings", f.owner)).await;
    assert_eq!(s, StatusCode::OK, "{summary}");
    let ids: Vec<_> = summary["objectCollections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["id"].as_str().unwrap().to_string())
        .collect();
    assert!(ids.contains(&cluster) && ids.contains(&class), "{summary}");

    let path = |collection: &str| {
        format!(
            "/api/v1/addresses/{}/cells?class=object&collection={collection}&limit=1",
            f.owner
        )
    };
    let (s, spore) = get(&f.app, &path(&cluster)).await;
    assert_eq!(s, StatusCode::OK, "{spore}");
    let rows = spore["data"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{spore}");
    assert_eq!(rows[0]["display"]["standard"], "spore");
    assert_eq!(rows[0]["display"]["collectionId"], cluster.as_str());
    // The class's only object is not the first object cell of the owner: the filter applies
    // before the page is cut, so it is found on page one and nothing follows it.
    let (s, mnft) = get(&f.app, &path(&class)).await;
    assert_eq!(s, StatusCode::OK, "{mnft}");
    let rows = mnft["data"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{mnft}");
    assert_eq!(rows[0]["display"]["standard"], "m-nft");
    assert_eq!(rows[0]["display"]["collectionId"], class.as_str());
    assert!(mnft["nextCursor"].is_null(), "{mnft}");
    assert!(spore["nextCursor"].is_null(), "{spore}");

    // A collection nobody here holds is an empty page, not an error.
    let (s, none_held) = get(&f.app, &path(&format!("0x{}", hex::encode([0x77u8; 32])))).await;
    assert_eq!(s, StatusCode::OK, "{none_held}");
    assert!(none_held["data"].as_array().unwrap().is_empty());

    // The filter names a collection of objects: it needs class=object and a hex id (or none).
    for bad in [
        format!(
            "/api/v1/addresses/{}/cells?collection={cluster}&limit=1",
            f.owner
        ),
        format!(
            "/api/v1/addresses/{}/cells?class=token&collection={cluster}",
            f.owner
        ),
        format!(
            "/api/v1/addresses/{}/cells?class=object&collection=0xzz",
            f.owner
        ),
        format!(
            "/api/v1/addresses/{}/cells?class=object&collection=",
            f.owner
        ),
    ] {
        let (s, j) = get(&f.app, &bad).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{bad}: {j}");
    }
}

#[tokio::test]
async fn address_object_cells_collection_cursor_stays_in_its_collection() {
    let f = fixture().await;
    let cluster = format!("0x{}", hex::encode([0x40u8; 32]));
    let class = format!("0x{}", hex::encode([0x45u8; 24]));
    // A cursor from the unfiltered object page cannot continue a collection page, and one
    // collection's cursor cannot continue another's.
    let (s, all) = get(
        &f.app,
        &format!("/api/v1/addresses/{}/cells?class=object&limit=1", f.owner),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{all}");
    let cursor = all["nextCursor"]
        .as_str()
        .expect("two objects, one per page");
    for collection in [&cluster, &class] {
        let (s, j) = get(
            &f.app,
            &format!(
                "/api/v1/addresses/{}/cells?class=object&collection={collection}&cursor={cursor}",
                f.owner
            ),
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{j}");
    }
}

#[tokio::test]
async fn address_object_cells_collection_none_lists_clusterless_spores() {
    let f = fixture_with_cluster(false).await;
    let (s, j) = get(
        &f.app,
        &format!(
            "/api/v1/addresses/{}/cells?class=object&collection=none",
            f.owner
        ),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{j}");
    let rows = j["data"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{j}");
    assert_eq!(rows[0]["display"]["standard"], "spore");
    assert!(rows[0]["display"]["collectionId"].is_null());
}

/// A phase-0 DAO deposit cell `hash:index` of `capacity` under `owner`.
fn put_dao_deposit_cell(
    batch: &mut StoreBatch,
    owner: &[u8],
    dao: &packed::Script,
    hash: &[u8],
    index: i16,
    capacity: u64,
) {
    let used = (8 + 33 + 20 + 33 + 8) as i64 * 100_000_000;
    let cell = LiveCellInfo {
        capacity: capacity as i64,
        lock_code_hash: [0x11; 32],
        lock_hash_type: 1,
        lock_args: vec![0x23; 20],
        type_code_hash: Some(dao.code_hash().as_slice().to_vec().try_into().unwrap()),
        type_hash_type: Some(1),
        type_args: Some(vec![]),
        data_size: 8,
        udt_amount: None,
        data_hash: Some(
            (ckb_hash::blake2b_256([0u8; 8]).to_vec())
                .try_into()
                .unwrap(),
        ),
    };
    batch.put_cell(hash, index, &cell, 7);
    batch.put_cell_by_lock(owner, 7, hash, index);
    batch.put_dao_deposit(
        &ckbadger_store::keys::encode_outpoint(hash, index),
        &DaoDepositCacheEntry {
            capacity: capacity as i64,
            occupied_capacity: used,
            deposit_block_number: 7,
            deposit_timestamp: 1_700_000_001_000,
            lock_script_hash: owner.to_vec(),
            deposit_ar: 10_000_000_000_000_000,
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
            deposit_chain_time_ms: 1_700_000_001_000,
        },
    );
}

/// Three phase-0 DAO deposits of 500, 2,000 and 1,200 CKB under one lock.
async fn dao_capacity_fixture() -> (axum::Router, Arc<CkbadgerStore>, Vec<u8>, packed::Script) {
    let store = test_store();
    seed_genesis_baseline(&store);
    let lock = packed::Script::new_builder()
        .code_hash([0x11; 32].pack())
        .hash_type(1u8.into())
        .args([0x23; 20].pack())
        .build();
    let owner = lock.calc_script_hash().as_slice().to_vec();
    let dao = script(ProtocolScript::Dao, &[]);
    let capacities: [u64; 3] = [50_000_000_000, 200_000_000_000, 120_000_000_000];
    let outputs: Vec<_> = capacities
        .iter()
        .map(|capacity| {
            packed::CellOutput::new_builder()
                .capacity(capacity.pack())
                .lock(lock.clone())
                .type_(Some(dao.clone()).pack())
                .build()
        })
        .collect();
    let tx = TransactionBuilder::default()
        .outputs(outputs)
        .outputs_data(
            capacities
                .iter()
                .map(|_| Bytes::from(vec![0u8; 8]).pack())
                .collect::<Vec<_>>(),
        )
        .build();
    let hash = tx.hash().as_slice().to_vec();
    let chain = seed_ckb_chain(&[BlockBuilder::default()
        .number(7u64.pack())
        .epoch(EpochNumberWithFraction::new(1, 0, 1000).pack())
        .transaction(tx)
        .build()]);
    let used = (8 + 33 + 20 + 33 + 8) as i64 * 100_000_000;
    let mut batch = StoreBatch::new(&store);
    for (i, capacity) in capacities.iter().enumerate() {
        put_dao_deposit_cell(&mut batch, &owner, &dao, &hash, i as i16, *capacity);
    }
    batch.put_addr_balance(
        &owner,
        &AddressBalance {
            balance: capacities.iter().map(|c| i128::from(*c)).sum(),
            used_capacity: 3 * i128::from(used),
            live_cells_count: 3,
            total_cells_count: 3,
            txs_count: 1,
            cellbase_txs_count: 0,
            first_seen_block: 7,
            first_seen_tx_idx: 0,
            last_activity_block: 7,
            last_activity_tx_idx: 0,
        },
    );
    batch.commit().unwrap();
    seed_block_headers_at(&store, &[(7, 1_700_000_001_000)]);
    let mut header = store.get_block_header(7).unwrap().unwrap();
    header.dao[8..16].copy_from_slice(&10_000_000_000_000_000u64.to_le_bytes());
    let mut tip = StoreBatch::new(&store);
    tip.put_block_header(7, &header);
    tip.commit().unwrap();
    store
        .update_sync_status(|s| {
            s.tip_block_number = 7;
            s.tip_block_hash = header.hash.clone();
        })
        .unwrap();
    let app = create_router(test_config_with_ckb_db_path(
        store.clone(),
        store.clone(),
        chain.path,
        Some(chain.cleanup),
    ))
    .await;
    (app, store, owner, dao)
}

/// BA-34: an address's DAO cells page by capacity, largest first, when the
/// list spans pages (the frontend may only sort a complete set). The order is
/// for the DAO class; anything else is refused.
#[tokio::test]
async fn address_dao_cells_page_by_capacity_largest_first() {
    let (app, _, owner, _) = dao_capacity_fixture().await;
    let owner = format!("0x{}", hex::encode(owner));
    let capacities = |json: &serde_json::Value| -> Vec<String> {
        json["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["capacity"].as_str().unwrap().to_string())
            .collect()
    };
    let (s, first) = get(
        &app,
        &format!("/api/v1/addresses/{owner}/cells?class=dao&order=capacity&limit=2"),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{first}");
    assert_eq!(
        capacities(&first),
        vec!["200000000000", "120000000000"],
        "{first}"
    );
    let cursor = first["nextCursor"]
        .as_str()
        .expect("a second page")
        .to_string();
    let (s, second) = get(
        &app,
        &format!(
            "/api/v1/addresses/{owner}/cells?class=dao&order=capacity&limit=2&cursor={cursor}"
        ),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{second}");
    assert_eq!(capacities(&second), vec!["50000000000"], "{second}");
    assert!(second["nextCursor"].is_null(), "{second}");

    let (s, j) = get(
        &app,
        &format!("/api/v1/addresses/{owner}/cells?order=capacity"),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{j}");
    let (s, j) = get(
        &app,
        &format!("/api/v1/addresses/{owner}/cells?class=dao&order=sideways"),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{j}");
}

/// The capacity order is computed once per (owner, canonical tip) and paged
/// from memory: a DAO cell indexed after the first page, at the same tip,
/// shows on no page of that tip — the owner's cells were walked once — and
/// shows (first, as the largest) once the tip moves.
#[tokio::test]
async fn address_dao_capacity_order_walks_the_owner_once_per_tip() {
    let (app, store, owner, dao) = dao_capacity_fixture().await;
    let path = |cursor: Option<&str>| {
        format!(
            "/api/v1/addresses/0x{}/cells?class=dao&order=capacity&limit=2{}",
            hex::encode(&owner),
            cursor.map_or(String::new(), |c| format!("&cursor={c}"))
        )
    };
    let capacities = |json: &serde_json::Value| -> Vec<String> {
        json["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["capacity"].as_str().unwrap().to_string())
            .collect()
    };
    let (s, first) = get(&app, &path(None)).await;
    assert_eq!(s, StatusCode::OK, "{first}");
    assert_eq!(capacities(&first), vec!["200000000000", "120000000000"]);

    // A 3,000 CKB deposit lands in the owner index; the tip header does not move.
    let mut batch = StoreBatch::new(&store);
    put_dao_deposit_cell(&mut batch, &owner, &dao, &[0x5e; 32], 0, 300_000_000_000);
    batch.commit().unwrap();

    let cursor = first["nextCursor"].as_str().unwrap().to_string();
    let (s, second) = get(&app, &path(Some(&cursor))).await;
    assert_eq!(s, StatusCode::OK, "{second}");
    assert_eq!(capacities(&second), vec!["50000000000"], "{second}");
    assert!(second["nextCursor"].is_null(), "{second}");
    let (s, again) = get(&app, &path(None)).await;
    assert_eq!(s, StatusCode::OK, "{again}");
    assert_eq!(
        capacities(&again),
        capacities(&first),
        "same tip, same walk"
    );

    // The tip moves: the next first page walks the owner again.
    seed_block_headers_at(&store, &[(8, 1_700_000_002_000)]);
    let (s, moved) = get(&app, &path(None)).await;
    assert_eq!(s, StatusCode::OK, "{moved}");
    assert_eq!(
        capacities(&moved),
        vec!["300000000000", "200000000000"],
        "{moved}"
    );
}

/// Lane "amount fail fast", round 2: a chain the indexer's own writers wrote,
/// in which one address owns cells of tokens whose data is too short for an
/// amount, as three mainnet addresses do (three live xUDT cells by `data1`
/// with 0 bytes of data, 2026-11-22). Blocks 0 and 1 are bulk-synced (the
/// blocks as the node's molecule blocks), the live path takes the store over
/// and writes block 2.
///
/// The holder owns, of token `WITH_ROW` (the canonical xUDT by `data1`): a
/// cell of 1,000 units (which gives the token its row), a cell of 0 bytes and
/// one of 8, and from the live writer another of 0 bytes; of token `NO_ROW`
/// (the same pair, other args: no amount ever moved in it, so it has no row):
/// cells of 0 and 8 bytes, and from the live writer one of 15; of an sUDT
/// token without a row: a cell of 8 bytes; and one plain cell.
mod short_data_token_chain {
    use crate::common::*;
    use ckbadger_indexer::rpc::{
        BlockResponseWithCycles, BlockView as RpcBlock, CellInput, CellOutput, HeaderView,
        OutPoint, Script, TransactionView,
    };
    use ckbadger_indexer::sync::live_test_support::{restart, write_live_batch};

    const GENESIS_C: u64 = 3_360_000_000_000_000_000;
    const SECONDARY_EPOCH_REWARD: u64 = 61_369_863_013_698;
    const AR_BASE: u64 = 10_000_000_000_000_000;
    const SECP_CODE_HASH: &str =
        "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";
    /// `CellbaseWitness { lock: secp256k1 / args 0x8211…, message }`.
    const CELLBASE_WITNESS: &str = "0x7a0000000c00000055000000490000001000000030000000310000009bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce801140000008211f1b938a107cd53b6302cc752a6fc3965638d210000000000000020302e3131332e3020283832383731613320323032342d30312d303929";
    const T0: u64 = 1_790_038_800_000;
    const FUND: u64 = 100_000;
    const FUNDER: u8 = 0x21;
    const HOLDER: u8 = 0x31;

    /// The three tokens: by their type script.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Token {
        /// Canonical xUDT by `data1`, with a cell that holds an amount: the
        /// indexer wrote its token row.
        Minted,
        /// Canonical xUDT by `data1`: no cell of it ever held an amount, and
        /// it has no token row.
        Unminted,
        /// sUDT by `type`: no cell of it ever held an amount, and it has no
        /// token row.
        UnmintedSudt,
    }

    impl Token {
        fn script(self) -> Script {
            let (code_hash, hash_type, args) = match self {
                Token::Minted => (
                    ckbadger_indexer::parser::udt::XUDT_CODE_HASH_DATA1,
                    "data1",
                    [0x5a; 32],
                ),
                Token::Unminted => (
                    ckbadger_indexer::parser::udt::XUDT_CODE_HASH_DATA1,
                    "data1",
                    [0x5b; 32],
                ),
                Token::UnmintedSudt => (
                    ckbadger_indexer::parser::udt::SUDT_CODE_HASH,
                    "type",
                    [0x5c; 32],
                ),
            };
            Script {
                code_hash: code_hash.to_string(),
                hash_type: hash_type.to_string(),
                args: format!("0x{}", hex::encode(args)),
            }
        }

        /// The token's type script hash, `0x`-prefixed.
        pub(super) fn type_hash(self) -> String {
            let script = self.script();
            let hash_type = ckbadger_common::hash_type_from_label(&script.hash_type).unwrap();
            format!(
                "0x{}",
                hex::encode(compute_script_hash(
                    &hex::decode(&script.code_hash[2..]).unwrap(),
                    hash_type,
                    &hex::decode(&script.args[2..]).unwrap(),
                ))
            )
        }

        /// The standard's name in a cell's `noAmountReason`, and its
        /// `typeCellType` / `display.standard`.
        pub(super) fn names(self) -> (&'static str, &'static str) {
            match self {
                Token::Minted | Token::Unminted => ("xUDT", "xudt"),
                Token::UnmintedSudt => ("sUDT", "sudt"),
            }
        }
    }

    /// One cell of the holder: where it is, its token (none for the plain
    /// cell), its data length, and the amount its data holds.
    #[derive(Clone, Debug)]
    pub(super) struct HeldCell {
        pub tx_hash: String,
        pub index: u32,
        pub token: Option<Token>,
        pub data_len: usize,
        pub amount: Option<u128>,
    }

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

    /// The funder's lock script hash, `0x`-prefixed: the lock every
    /// transaction of the chain spends from.
    pub(super) fn funder() -> String {
        script_hash(&secp(FUNDER))
    }

    /// The holder's lock script hash, `0x`-prefixed: the address the two
    /// routes are asked for.
    pub(super) fn holder() -> String {
        format!(
            "0x{}",
            hex::encode(compute_script_hash(
                &hex::decode(&SECP_CODE_HASH[2..]).unwrap(),
                1,
                &[HOLDER; 20]
            ))
        )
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

    /// A cell of `token` for the holder, with `data_len` bytes of data:
    /// `amount` in the first 16 where they fit, filler otherwise.
    fn token_cell(token: Token, data_len: usize, amount: u128) -> (CellOutput, String) {
        let mut data = amount.to_le_bytes().to_vec();
        data.resize(data_len.max(16), 0xD7);
        if data_len < 16 {
            data = vec![0xD7; data_len];
        }
        (
            CellOutput {
                capacity: format!("0x{:x}", 400u64 * 100_000_000),
                lock: secp(HOLDER),
                type_: Some(token.script()),
            },
            format!("0x{}", hex::encode(data)),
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
        block_at(number, T0 + number * 600_000, parent, cellbase_outputs, txs)
    }

    /// [`block`] at a time of its own.
    fn block_at(
        number: u64,
        timestamp_ms: u64,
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
            timestamp: format!("0x{timestamp_ms:x}"),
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
        /// The holder's cells, in owner-index order (creation block, then out
        /// point).
        pub held: Vec<HeldCell>,
        _dirs: (tempfile::TempDir, tempfile::TempDir),
        _chain: TestCkbChain,
    }

    /// The chain of the short-data tests, written by the indexer, and the
    /// API over its stores: a token cell with 16 bytes of data or more holds
    /// 1,000 units.
    pub(super) async fn synced() -> Chain {
        // Block 1, bulk-synced: the cells of each kind.
        let bulk_cells = [
            (Some(Token::Minted), 16),
            (Some(Token::Minted), 0),
            (Some(Token::Minted), 8),
            (Some(Token::Unminted), 0),
            (Some(Token::Unminted), 8),
            (Some(Token::UnmintedSudt), 8),
            (None, 0),
        ];
        // Block 2, written by the live path.
        let live_cells = [(Some(Token::Minted), 0), (Some(Token::Unminted), 15)];
        let holding_1000 = |cells: &[(Option<Token>, usize)]| -> Vec<(Option<Token>, usize, u128)> {
            cells
                .iter()
                .map(|(token, data_len)| (*token, *data_len, 1000))
                .collect()
        };
        synced_with(&holding_1000(&bulk_cells), &holding_1000(&live_cells)).await
    }

    /// A chain written by the indexer, and the API over its stores. Block 1
    /// creates `bulk_cells` for the holder and is written by the bulk sync
    /// (with the genesis block); block 2 creates `live_cells` and is written
    /// by the live path after its take-over. A cell is its token (none: a
    /// plain cell), its data length and the amount in its data.
    pub(super) async fn synced_with(
        bulk_cells: &[(Option<Token>, usize, u128)],
        live_cells: &[(Option<Token>, usize, u128)],
    ) -> Chain {
        synced_spending(bulk_cells, &[], live_cells).await
    }

    /// [`synced_with`], where block 2's transaction (the live path's) also
    /// consumes the cells of `bulk_cells` at the places `live_spends`: cells
    /// the bulk sync wrote, read back from the store by the live path.
    pub(super) async fn synced_spending(
        bulk_cells: &[(Option<Token>, usize, u128)],
        live_spends: &[usize],
        live_cells: &[(Option<Token>, usize, u128)],
    ) -> Chain {
        synced_chain(bulk_cells, vec![], live_spends, live_cells, vec![]).await
    }

    /// A cell of the holder's with this type script and data (400 CKB), for
    /// a chain that needs a cell the three tokens' specs cannot say.
    pub(super) fn holder_cell(type_: Script, data: String) -> (CellOutput, String) {
        (
            CellOutput {
                capacity: format!("0x{:x}", 400u64 * 100_000_000),
                lock: secp(HOLDER),
                type_: Some(type_),
            },
            data,
        )
    }

    /// An xUDT whose args carry its extension scripts (flags 0x1): the one
    /// extension names the Unique Cell of [`unique_cell_type`] by its args,
    /// which binds that cell's token info to the token.
    pub(super) fn extension_xudt() -> Script {
        fn molecule_table(items: &[Vec<u8>]) -> Vec<u8> {
            let header = 4 + 4 * items.len();
            let total = header + items.iter().map(Vec::len).sum::<usize>();
            let mut out = u32::try_from(total).unwrap().to_le_bytes().to_vec();
            let mut offset = header;
            for item in items {
                out.extend_from_slice(&u32::try_from(offset).unwrap().to_le_bytes());
                offset += item.len();
            }
            for item in items {
                out.extend_from_slice(item);
            }
            out
        }
        let unique_args = [0x9au8; 20];
        // Molecule `Bytes`: the header is the content length.
        let mut args_bytes = u32::try_from(unique_args.len())
            .unwrap()
            .to_le_bytes()
            .to_vec();
        args_bytes.extend_from_slice(&unique_args);
        let extension = molecule_table(&[vec![0xcc; 32], vec![1], args_bytes]);
        let mut args = vec![0xa7u8; 32];
        args.extend_from_slice(&1u32.to_le_bytes());
        args.extend_from_slice(&molecule_table(&[extension]));
        Script {
            code_hash: ckbadger_indexer::parser::udt::XUDT_CODE_HASH_TYPE_MAINNET.to_string(),
            hash_type: "type".to_string(),
            args: format!("0x{}", hex::encode(args)),
        }
    }

    /// The Unique Cell by its registered pair (the mainnet binary by `data1`),
    /// with the args [`extension_xudt`] names.
    pub(super) fn unique_cell_type() -> Script {
        Script {
            code_hash: "0x2c8c11c985da60b0a330c61a85507416d6382c130ba67f0c47ab071e00aec628"
                .to_string(),
            hash_type: "data1".to_string(),
            args: format!("0x{}", "9a".repeat(20)),
        }
    }

    /// The did:ckb type script (the mainnet deployment, by `type`) with
    /// these type args.
    pub(super) fn did_ckb_type(args: &[u8]) -> Script {
        Script {
            code_hash: "0x4a06164dc34dccade5afe3e847a97b6db743e79f5477fa3295acf02849c5984a"
                .to_string(),
            hash_type: "type".to_string(),
            args: format!("0x{}", hex::encode(args)),
        }
    }

    /// An sUDT whose OWNER is the funder: its args are the hash of the
    /// funder's lock. The live block's transaction spends the funder's
    /// change, so it runs the script in owner mode, where `simple_udt.c`
    /// returns success before it reads an amount: a node serves it whatever
    /// its outputs hold.
    pub(super) fn owner_mode_sudt() -> Script {
        Script {
            code_hash: ckbadger_indexer::parser::udt::SUDT_CODE_HASH.to_string(),
            hash_type: "type".to_string(),
            args: script_hash(&secp(FUNDER)),
        }
    }

    /// The type script hash of a script, `0x`-prefixed.
    pub(super) fn script_hash(script: &Script) -> String {
        let hash_type = ckbadger_common::hash_type_from_label(&script.hash_type).unwrap();
        format!(
            "0x{}",
            hex::encode(compute_script_hash(
                &hex::decode(&script.code_hash[2..]).unwrap(),
                hash_type,
                &hex::decode(&script.args[2..]).unwrap(),
            ))
        )
    }

    /// [`synced_spending`], with more cells of the holder's after each
    /// block's cells and before its change (`bulk_extra` in block 1,
    /// `live_extra` in block 2), each of 400 CKB. `live_spends` counts
    /// block 1's cells and then its extra ones.
    pub(super) async fn synced_chain(
        bulk_cells: &[(Option<Token>, usize, u128)],
        bulk_extra: Vec<(CellOutput, String)>,
        live_spends: &[usize],
        live_cells: &[(Option<Token>, usize, u128)],
        live_extra: Vec<(CellOutput, String)>,
    ) -> Chain {
        synced_chain_to(
            bulk_cells,
            bulk_extra,
            live_spends,
            live_cells,
            live_extra,
            false,
        )
        .await
    }

    /// [`synced_chain`]; with `a_later_day`, the live path writes a third
    /// block besides, a day after block 2 (its cellbase alone), so that the
    /// day of blocks 1 and 2 is a complete one: a route that serves complete
    /// days only (a token's history) then serves it.
    pub(super) async fn synced_chain_to(
        bulk_cells: &[(Option<Token>, usize, u128)],
        bulk_extra: Vec<(CellOutput, String)>,
        live_spends: &[usize],
        live_cells: &[(Option<Token>, usize, u128)],
        live_extra: Vec<(CellOutput, String)>,
        a_later_day: bool,
    ) -> Chain {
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

        let outputs = |cells: &[(Option<Token>, usize, u128)],
                       extra: Vec<(CellOutput, String)>,
                       change_ckb: u64| {
            let mut outputs: Vec<(CellOutput, String)> = cells
                .iter()
                .map(|(token, data_len, amount)| match token {
                    Some(token) => token_cell(*token, *data_len, *amount),
                    None => plain(400, HOLDER),
                })
                .collect();
            outputs.extend(extra);
            outputs.push(plain(change_ckb, FUNDER));
            outputs
        };
        let bulk_count = bulk_cells.len() + bulk_extra.len();
        let live_count = live_cells.len() + live_extra.len();

        let (genesis, genesis_hash) = block(0, [0; 32], vec![plain(FUND, FUNDER)], vec![]);
        let first_change = FUND - 400 * bulk_count as u64 - 1;
        let first = tx(
            vec![input(&genesis.block.transactions[0], 0)],
            outputs(bulk_cells, bulk_extra, first_change),
            "0x",
        );
        let (b1, b1_hash) = block(
            1,
            genesis_hash,
            vec![plain(1_000, FUNDER)],
            vec![first.clone()],
        );
        let mut second_inputs = vec![input(&first, bulk_count as u32)];
        second_inputs.extend(live_spends.iter().map(|place| input(&first, *place as u32)));
        let second = tx(
            second_inputs,
            outputs(
                live_cells,
                live_extra,
                first_change + 400 * live_spends.len() as u64 - 400 * live_count as u64 - 1,
            ),
            "0x",
        );
        let (b2, b2_hash) = block(2, b1_hash, vec![plain(1_000, FUNDER)], vec![second.clone()]);
        let later = a_later_day.then(|| {
            block_at(
                3,
                T0 + 2 * 600_000 + 86_400_000,
                b2_hash,
                vec![plain(1_000, FUNDER)],
                vec![],
            )
            .0
        });

        ckbadger_indexer::sync::bulk_build_node_blocks_into_stores_for_test(
            &domain,
            &append,
            &[genesis.clone(), b1.clone()],
        )
        .unwrap();
        // The live path takes the store over (the startup steps of a new
        // indexer on the store the bulk sync left) and writes the next block.
        let indexer = restart(domain.clone(), append.clone(), "mainnet").unwrap();
        write_live_batch(&indexer, vec![b2.clone()]).await.unwrap();
        if let Some(later) = &later {
            write_live_batch(&indexer, vec![later.clone()])
                .await
                .unwrap();
        }
        drop(indexer);

        let held: Vec<HeldCell> = [(&first, bulk_cells), (&second, live_cells)]
            .into_iter()
            .flat_map(|(tx, cells)| {
                cells
                    .iter()
                    .enumerate()
                    // a cell of block 1 that block 2 consumed is held no more
                    .filter(move |(index, _)| {
                        !(std::ptr::eq(cells, bulk_cells) && live_spends.contains(index))
                    })
                    .map(|(index, (token, data_len, amount))| HeldCell {
                        tx_hash: tx.hash.clone(),
                        index: index as u32,
                        token: *token,
                        data_len: *data_len,
                        amount: (token.is_some() && *data_len >= 16).then_some(*amount),
                    })
            })
            .collect();

        let chain = seed_ckb_chain(
            &[genesis, b1, b2]
                .iter()
                .chain(later.iter())
                .map(node_block)
                .collect::<Vec<_>>(),
        );
        let app = create_router(test_config_with_ckb_db_path(
            domain,
            append,
            chain.path.clone(),
            Some(chain.cleanup.clone()),
        ))
        .await;
        Chain {
            app,
            held,
            _dirs: (domain_dir, append_dir),
            _chain: chain,
        }
    }
}

/// The reason a token cell's `display` gives for holding no amount (the one
/// `read_udt_amount`): its standard and its data length.
fn no_amount_reason(standard: &str, data_len: usize) -> String {
    format!(
        "{standard} data is {data_len} byte{}; an amount is its first 16 bytes (u128 LE)",
        if data_len == 1 { "" } else { "s" }
    )
}

/// A cell of a token whose data is too short for an amount is a live cell of
/// its owner that holds no amount: the chain admits it (an owner-mode cell,
/// for one), the indexer records it with no amount, and the one rule
/// (`UdtParser::recorded_amount`) reads "none recorded, 0 to 15 bytes" as
/// exactly that. `/holdings` and `/cells` refused the whole address for it
/// ("token cell missing indexed amount"; for a token no amount ever moved in,
/// "missing indexed token metadata"), as they do for three mainnet addresses
/// that each own a 0-byte xUDT cell.
///
/// On the store the indexer's own writers wrote: `/holdings` counts the cell
/// and its capacity in the token class and in the address's balance, and
/// counts no token for it; `/cells` lists it in the token class with the
/// `display` its own cell detail serves, no amount and the reason why. Of
/// tokens with a row and without one, written by the bulk sync and by the
/// live path, 0, 8 and 15 bytes.
#[tokio::test]
async fn an_address_owning_token_cells_too_short_for_an_amount_is_served_with_them() {
    use short_data_token_chain::{holder, synced, Token};
    let chain = synced().await;
    let app = &chain.app;
    let owner = holder();
    let token_cells = chain
        .held
        .iter()
        .filter(|cell| cell.token.is_some())
        .count();
    assert_eq!((chain.held.len(), token_cells), (9, 8));

    let (status, holdings) = get(app, &format!("/api/v1/addresses/{owner}/holdings")).await;
    assert_eq!(status, StatusCode::OK, "{holdings}");
    assert_eq!(holdings["liveCellsCount"], 9, "{holdings}");
    assert_eq!(holdings["classes"]["token"]["cellCount"], 8, "{holdings}");
    assert_eq!(holdings["classes"]["plain"]["cellCount"], 1, "{holdings}");
    // Each cell is 400 CKB: the token class holds its eight cells' capacity,
    // and the address's balance is its nine cells'.
    assert_eq!(
        holdings["classes"]["token"]["capacity"],
        (8 * 400 * 100_000_000u64).to_string(),
        "{holdings}"
    );
    assert_eq!(
        holdings["balance"],
        (9 * 400 * 100_000_000u64).to_string(),
        "{holdings}"
    );
    // One token is held with a balance: the 1,000 units of the token with a
    // row. A cell that holds no amount is no holding of a token.
    assert_eq!(holdings["holdings"]["token"], 1, "{holdings}");
    let (status, tokens) = get(app, &format!("/api/v1/addresses/{owner}/tokens")).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    assert_eq!(
        tokens["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|token| (
                token["typeScriptHash"].as_str().unwrap().to_string(),
                token["balance"].as_str().unwrap().to_string()
            ))
            .collect::<Vec<_>>(),
        vec![(Token::Minted.type_hash(), "1000".to_string())],
        "{tokens}"
    );

    for path in [
        format!("/api/v1/addresses/{owner}/cells?limit=100"),
        format!("/api/v1/addresses/{owner}/cells?class=token&limit=100"),
    ] {
        let (status, cells) = get(app, &path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {cells}");
        let rows = cells["data"].as_array().unwrap();
        let expected: Vec<_> = chain
            .held
            .iter()
            .filter(|cell| cell.token.is_some() || !path.contains("class=token"))
            .collect();
        // Every cell of the filter is on the one page. The whole list carries
        // the address's count of live cells; a class page carries no total
        // (the route does not scan the owner's whole set to count a filter):
        // its count is the class's in `/holdings`, asserted above.
        assert_eq!(rows.len(), expected.len(), "{path}: {cells}");
        assert_eq!(cells["hasMore"], false, "{path}: {cells}");
        if !path.contains("class=token") {
            assert_eq!(cells["total"], expected.len(), "{path}: {cells}");
        }
        for (row, cell) in rows.iter().zip(expected) {
            let at = format!("{path}: {}:{}", cell.tx_hash, cell.index);
            assert_eq!(
                (row["txHash"].as_str(), row["outputIndex"].as_u64()),
                (Some(cell.tx_hash.as_str()), Some(u64::from(cell.index))),
                "{at}"
            );
            assert_eq!(row["dataSize"], cell.data_len, "{at}");
            let Some(token) = cell.token else {
                assert_eq!(row["class"], "plain", "{at}");
                assert!(row["display"].is_null(), "{at}: {row}");
                continue;
            };
            let (standard, cell_type) = token.names();
            assert_eq!(row["class"], "token", "{at}");
            assert_eq!(row["typeCellType"], cell_type, "{at}");
            assert_eq!(row["typeScriptHash"], token.type_hash(), "{at}");
            let display = &row["display"];
            assert_eq!(display["kind"], "token", "{at}: {row}");
            assert_eq!(display["standard"], cell_type, "{at}: {row}");
            assert_eq!(display["id"], token.type_hash(), "{at}: {row}");
            match cell.amount {
                Some(amount) => {
                    assert_eq!(display["amount"], amount.to_string(), "{at}: {row}");
                    assert!(display["noAmountReason"].is_null(), "{at}: {row}");
                }
                None => {
                    assert!(display["amount"].is_null(), "{at}: {row}");
                    assert_eq!(
                        display["noAmountReason"],
                        no_amount_reason(standard, cell.data_len),
                        "{at}: {row}"
                    );
                }
            }
            // What the row says of the cell is what the cell's own detail
            // says of it: one `display`, one `typeCellType`.
            let (status, detail) = get(
                app,
                &format!("/api/v1/cells/{}/{}", cell.tx_hash, cell.index),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{at}: {detail}");
            assert_eq!(row["display"], detail["display"], "{at}");
            assert_eq!(row["typeCellType"], detail["typeCellType"], "{at}");
        }
    }
}

/// A token cell whose data holds an amount and for which none is recorded is
/// no cell that holds none: the indexer lost the amount. Both routes refuse
/// the address, naming the cell and saying so in the rule's words
/// (`UdtParser::recorded_amount`). Only a hand-made payload holds that state:
/// a sync stops before it writes one, and the append-only store refuses to
/// rewrite a payload the indexer wrote. Here the hand-made fixture's store,
/// with one more cell of its token: 16 bytes of data, no amount recorded.
#[tokio::test]
async fn an_address_owning_a_token_cell_whose_amount_is_lost_is_refused_with_the_cells_place() {
    let f = fixture().await;
    let mut lost = f
        .store
        .get_cell(&f.hash, 4, &f.store)
        .unwrap()
        .unwrap()
        .cell;
    assert_eq!((lost.data_size, lost.udt_amount), (16, Some(5)));
    lost.udt_amount = None;
    let owner = hex::decode(&f.owner[2..]).unwrap();
    let mut balance = f.store.get_addr_balance(&owner).unwrap().unwrap();
    balance.balance += i128::from(lost.capacity);
    balance.used_capacity += i128::from(lost.occupied_capacity());
    balance.live_cells_count += 1;
    let mut b = StoreBatch::new(&f.store);
    b.put_cell(&[0xc1; 32], 0, &lost, 7);
    b.put_cell_by_lock(&owner, 7, &[0xc1; 32], 0);
    b.put_addr_balance(&owner, &balance);
    b.commit().unwrap();
    for route in ["holdings", "cells"] {
        let (status, error) = get(&f.app, &format!("/api/v1/addresses/{}/{route}", f.owner)).await;
        assert_eq!(
            status,
            StatusCode::INTERNAL_SERVER_ERROR,
            "{route}: {error}"
        );
        let message = error["message"].as_str().unwrap_or_default();
        for part in [
            format!("address {} cell 0x{}:0", f.owner, "c1".repeat(32)),
            "the amount written when the cell was created is lost".to_string(),
            "data_size=16".to_string(),
        ] {
            assert!(
                message.contains(&part),
                "{route}: the error names {part}: {error}"
            );
        }
    }
}

/// Lane "token row and delta order" (A): a NEW token whose first cell carries
/// the amount zero, met by the LIVE path. A token has its row from its first
/// cell that carries an amount, zero included: the bulk sync writes it so,
/// and every route that reads an indexed cell with an amount asks for the
/// row. The live path wrote a row from a transfer only, and an amount of zero
/// is no transfer, so the cell's page, its transaction's detail, its owner's
/// two address routes and the token's own page answered 500 or 404 until an
/// amount moved. Here block 2, written by the live path after its take-over,
/// creates a 16-byte cell holding zero of an xUDT and of an sUDT the chain
/// has never seen; each route answers 200 and states the cell and the token.
#[tokio::test]
async fn a_new_tokens_zero_amount_cell_written_by_the_live_path_is_served_by_every_route() {
    use short_data_token_chain::{synced_with, Token};
    let chain = synced_with(
        &[(None, 0, 0)],
        &[
            (Some(Token::Unminted), 16, 0),
            (Some(Token::UnmintedSudt), 16, 0),
        ],
    )
    .await;
    assert_every_route_serves_the_zero_cells_of_new_tokens(&chain, 2).await;
}

/// Lane "token row and delta order", round 2 (1): the same, in the usual
/// live batch: block 2 also mints 1,000 units of ANOTHER token (a mint is a
/// transfer), so the live token writer has transfers to write and each new
/// token's row is the work of its step for a token no transfer of the batch
/// touches. That step had no test: without it this address and these cells
/// answered 500 again.
#[tokio::test]
async fn a_new_tokens_zero_amount_cell_beside_another_tokens_transfer_is_served_by_every_route() {
    use short_data_token_chain::{synced_with, Token};
    let chain = synced_with(
        &[(None, 0, 0)],
        &[
            (Some(Token::Minted), 16, 1000),
            (Some(Token::Unminted), 16, 0),
            (Some(Token::UnmintedSudt), 16, 0),
        ],
    )
    .await;
    // the other token moved in block 2: it is held, with its 1,000 units
    let (status, tokens) = get(
        &chain.app,
        &format!(
            "/api/v1/addresses/{}/tokens",
            short_data_token_chain::holder()
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    assert_eq!(tokens["data"][0]["balance"], "1000", "{tokens}");
    assert_every_route_serves_the_zero_cells_of_new_tokens(&chain, 3).await;
}

/// What the two tests above ask of a chain whose block 2, written by the live
/// path, creates 16-byte cells holding zero of tokens the chain has never
/// seen: every route that reads such a cell or its token answers 200 and
/// states them. `token_cells` is how many token cells the holder owns.
async fn assert_every_route_serves_the_zero_cells_of_new_tokens(
    chain: &short_data_token_chain::Chain,
    token_cells: usize,
) {
    use short_data_token_chain::holder;
    let app = &chain.app;
    let owner = holder();
    let zero_cells: Vec<_> = chain
        .held
        .iter()
        .filter(|cell| cell.amount == Some(0))
        .collect();
    assert_eq!(
        zero_cells
            .iter()
            .map(|cell| (cell.data_len, cell.amount))
            .collect::<Vec<_>>(),
        vec![(16, Some(0)), (16, Some(0))]
    );

    // Every route first, so that one failure names all that refuse.
    let mut paths = vec![
        format!("/api/v1/addresses/{owner}/holdings"),
        format!("/api/v1/addresses/{owner}/cells"),
    ];
    for cell in &zero_cells {
        for path in [
            format!("/api/v1/cells/{}/{}", cell.tx_hash, cell.index),
            format!("/api/v1/transactions/{}/detail", cell.tx_hash),
            format!("/api/v1/tokens/{}", cell.token.unwrap().type_hash()),
        ] {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    let mut refused = Vec::new();
    for path in &paths {
        let (status, body) = get(app, path).await;
        if status != StatusCode::OK {
            refused.push(format!("{} {path}: {body}", status.as_u16()));
        }
    }
    assert!(
        refused.is_empty(),
        "{} of {} routes refuse a new token's zero-amount cell the live path wrote:\n{}",
        refused.len(),
        paths.len(),
        refused.join("\n")
    );

    for cell in &zero_cells {
        let token = cell.token.unwrap();
        let (_, standard) = token.names();
        let at = format!("{}:{} ({standard})", cell.tx_hash, cell.index);
        let zero_of_the_token = |display: &serde_json::Value, at: &str| {
            assert_eq!(display["kind"], "token", "{at}: {display}");
            assert_eq!(display["standard"], standard, "{at}: {display}");
            assert_eq!(display["id"], token.type_hash(), "{at}: {display}");
            assert_eq!(display["amount"], "0", "{at}: {display}");
            assert!(display["noAmountReason"].is_null(), "{at}: {display}");
        };

        let (status, detail) = get(
            app,
            &format!("/api/v1/cells/{}/{}", cell.tx_hash, cell.index),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "the cell {at}: {detail}");
        zero_of_the_token(&detail["display"], &format!("the cell {at}"));
        assert_eq!(
            detail["dataAnalysis"]["token"]["rawAmount"], "0",
            "the cell {at}: {detail}"
        );

        let (status, tx) = get(
            app,
            &format!("/api/v1/transactions/{}/detail", cell.tx_hash),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "the transaction of {at}: {tx}");
        zero_of_the_token(
            &tx["outputs"][cell.index as usize]["display"],
            &format!("the transaction's output {at}"),
        );

        let (status, token_page) = get(app, &format!("/api/v1/tokens/{}", token.type_hash())).await;
        assert_eq!(status, StatusCode::OK, "the token of {at}: {token_page}");
        assert_eq!(token_page["standard"], standard, "{token_page}");
        assert_eq!(token_page["totalSupply"], "0", "{token_page}");
        assert_eq!(token_page["holdersCount"], 0, "{token_page}");
        assert_eq!(token_page["transfersCount"], 0, "{token_page}");
    }

    let (status, holdings) = get(app, &format!("/api/v1/addresses/{owner}/holdings")).await;
    assert_eq!(status, StatusCode::OK, "{holdings}");
    assert_eq!(
        holdings["classes"]["token"]["cellCount"], token_cells,
        "{holdings}"
    );
    // an amount of zero is a token cell and no holding of a token
    assert_eq!(
        holdings["holdings"]["token"],
        token_cells - zero_cells.len(),
        "{holdings}"
    );

    let (status, cells) = get(
        app,
        &format!("/api/v1/addresses/{owner}/cells?class=token&limit=100"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cells}");
    let rows: Vec<_> = cells["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["display"]["amount"] == "0")
        .collect();
    assert_eq!(rows.len(), zero_cells.len(), "{cells}");
    assert_eq!(
        cells["data"].as_array().unwrap().len(),
        token_cells,
        "{cells}"
    );
    for (row, cell) in rows.iter().zip(&zero_cells) {
        assert_eq!(
            (row["txHash"].as_str(), row["outputIndex"].as_u64()),
            (Some(cell.tx_hash.as_str()), Some(u64::from(cell.index))),
            "{row}"
        );
        assert_eq!(row["display"]["amount"], "0", "{row}");
        assert_eq!(
            row["display"]["id"],
            cell.token.unwrap().type_hash(),
            "{row}"
        );
    }
}

/// Lane "token row and delta order" (A.3), what the refusal of a lost token
/// row must not stop: the hand-over. The bulk sync writes a token's row from
/// its first cell that carries an amount, zero included; the live path, in a
/// process of its own on that store, consumes those very cells (it reads
/// each from the store, with its token's row) and goes on. Block 1 (bulk)
/// creates a zero-amount cell of an xUDT and of an sUDT; block 2 (live)
/// consumes both and creates one more of the xUDT. Each token keeps the row
/// its first cell gave it, and the routes serve what is left.
#[tokio::test]
async fn the_live_path_consumes_a_zero_amount_cell_the_bulk_sync_wrote_and_its_token_keeps_its_row()
{
    use short_data_token_chain::{holder, synced_spending, Token};
    // `synced_spending` unwraps the live batch: a stop is this test's failure.
    let chain = synced_spending(
        &[
            (Some(Token::Unminted), 16, 0),
            (Some(Token::UnmintedSudt), 16, 0),
            (None, 0, 0),
        ],
        &[0, 1],
        &[(Some(Token::Unminted), 16, 0)],
    )
    .await;
    let app = &chain.app;
    let owner = holder();
    assert_eq!(
        chain
            .held
            .iter()
            .map(|cell| (cell.token, cell.amount))
            .collect::<Vec<_>>(),
        vec![(None, None), (Some(Token::Unminted), Some(0))],
        "the plain cell of block 1 and the zero cell of block 2 are what the holder owns"
    );
    for token in [Token::Unminted, Token::UnmintedSudt] {
        let (status, page) = get(app, &format!("/api/v1/tokens/{}", token.type_hash())).await;
        assert_eq!(status, StatusCode::OK, "{token:?}: {page}");
        assert_eq!(page["totalSupply"], "0", "{token:?}: {page}");
    }
    let (status, cells) = get(app, &format!("/api/v1/addresses/{owner}/cells")).await;
    assert_eq!(status, StatusCode::OK, "{cells}");
    assert_eq!(cells["data"].as_array().unwrap().len(), 2, "{cells}");
    let (status, holdings) = get(app, &format!("/api/v1/addresses/{owner}/holdings")).await;
    assert_eq!(status, StatusCode::OK, "{holdings}");
    assert_eq!(holdings["classes"]["token"]["cellCount"], 1, "{holdings}");
}

/// Lane "token row and delta order", round 2 (5): what the API answers for a
/// token whose Unique Cell is created, by the live path, in a block where
/// another token moves and its own does not. Block 1 (the bulk sync) issues
/// token T, an xUDT whose extension names a Unique Cell, to the holder: its
/// row, unnamed. Block 2 (the live path) consumes T's cell and creates it
/// again for the holder with the same amount, creates the Unique Cell (name
/// "RGB++ Protocol", symbol "RGB++", decimals 8) and mints 1,000 units of
/// another token. `/tokens/{T}` then states what the chain says of T: the
/// live writer handed a stored row its on-chain metadata only for a transfer
/// of that token (or in a batch without any transfer), so T stayed unnamed.
///
/// Lane "token metadata one rule", sentence 4 (its test 4, through the API):
/// the Unique Cell is T's, named by T's extension, so it names no other
/// token. The other token, B, is the one xUDT type that transaction mints
/// (T is among its inputs); `/tokens/{B}` states no name, symbol or
/// decimals and no metadata. Both paths bound T's cell to B too, as a
/// co-occurrence, and the API served B as "RGB++ Protocol".
#[tokio::test]
async fn a_token_named_by_a_unique_cell_beside_another_tokens_transfer_is_served_with_its_name() {
    use short_data_token_chain::{
        extension_xudt, holder_cell, script_hash, synced_chain, unique_cell_type, Token,
    };
    let amount = format!("0x{}", hex::encode(1_000_000u128.to_le_bytes()));
    let chain = synced_chain(
        &[],
        vec![holder_cell(extension_xudt(), amount.clone())],
        &[0],
        &[(Some(Token::Minted), 16, 1000)],
        vec![
            holder_cell(
                unique_cell_type(),
                // decimals 8, "RGB++ Protocol", "RGB++": the real mainnet payload
                "0x080e5247422b2b2050726f746f636f6c055247422b2b".to_string(),
            ),
            holder_cell(extension_xudt(), amount),
        ],
    )
    .await;
    let token = script_hash(&extension_xudt());
    let (status, page) = get(&chain.app, &format!("/api/v1/tokens/{token}")).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["totalSupply"], "1000000", "{page}");
    // T did not move in block 2: its one transfer is its issuance
    assert_eq!(page["transfersCount"], 1, "{page}");
    assert_eq!(
        (&page["name"], &page["symbol"], &page["decimals"]),
        (
            &serde_json::json!("RGB++ Protocol"),
            &serde_json::json!("RGB++"),
            &serde_json::json!(8)
        ),
        "the token's name, symbol and decimals are its Unique Cell's: {page}"
    );

    let other = Token::Minted.type_hash();
    let (status, page) = get(&chain.app, &format!("/api/v1/tokens/{other}")).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["totalSupply"], "1000", "{page}");
    assert_eq!(
        (
            &page["name"],
            &page["symbol"],
            &page["decimals"],
            &page["metadata"]
        ),
        (
            &serde_json::Value::Null,
            &serde_json::Value::Null,
            &serde_json::Value::Null,
            &serde_json::Value::Null
        ),
        "T's Unique Cell names T and no other token: {page}"
    );
}

/// Lane "rvom harvest, re-sync set", round A, P2d, through the API: a cell
/// under the did:ckb type script whose type args are no id this index holds
/// (33 bytes here; an id is 20 to 32) is an ordinary cell. Block 1 (the bulk
/// sync) creates a did:ckb item of a 32-byte id and such a cell for the
/// holder; block 2 (the live path) spends the cell and creates another.
/// Both sync paths stopped at the cell. Now the transaction detail of both
/// blocks, the cell page of each cell and the holder's cells answer 200:
/// the cell is under the did:ckb script (`cellType` / `typeCellType`
/// `did-ckb`), has no display (it is no item), and is a `script` cell of
/// its holder; the item beside it is displayed as before.
#[tokio::test]
async fn a_did_ckb_typed_cell_whose_type_args_are_no_id_is_served_as_an_ordinary_cell() {
    use short_data_token_chain::{did_ckb_type, holder, holder_cell, synced_chain};
    let data = || "0x646964".to_string();
    let item_id = [0x16u8; 32];
    let chain = synced_chain(
        // a plain cell first, so that `held` names each block's transaction
        &[(None, 0, 0)],
        vec![
            holder_cell(did_ckb_type(&item_id), data()),
            holder_cell(did_ckb_type(&[0x18; 33]), data()),
        ],
        // block 2 spends block 1's cell with 33 bytes of type args
        &[2],
        &[(None, 0, 0)],
        vec![holder_cell(did_ckb_type(&[0x19; 33]), data())],
    )
    .await;
    let (first, second) = (&chain.held[0].tx_hash, &chain.held[1].tx_hash);
    let item_hex = format!("0x{}", hex::encode(item_id));

    // Block 1's transaction: the item (output 1) and the cell (output 2).
    let (status, tx) = get(&chain.app, &format!("/api/v1/transactions/{first}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{tx}");
    let item = &tx["outputs"][1];
    assert_eq!(
        (
            &item["cellType"],
            &item["display"]["kind"],
            &item["display"]["id"]
        ),
        (
            &serde_json::json!("did-ckb"),
            &serde_json::json!("identity"),
            &serde_json::json!(item_hex)
        ),
        "the did:ckb item is displayed as before: {tx}"
    );
    let cell = &tx["outputs"][2];
    assert_eq!(
        cell["type"]["args"],
        format!("0x{}", "18".repeat(33)),
        "{tx}"
    );
    assert_eq!(
        (&cell["cellType"], &cell["display"], &cell["status"]),
        (
            &serde_json::json!("did-ckb"),
            &serde_json::Value::Null,
            &serde_json::json!("consumed")
        ),
        "the cell is under the did:ckb script and is no item: {tx}"
    );

    // Block 2's transaction: the spent cell (input 1) and the new one (output 1).
    let (status, tx) = get(&chain.app, &format!("/api/v1/transactions/{second}/detail")).await;
    assert_eq!(status, StatusCode::OK, "{tx}");
    for (side, cell) in [("input", &tx["inputs"][1]), ("output", &tx["outputs"][1])] {
        assert_eq!(
            (&cell["cellType"], &cell["display"]),
            (&serde_json::json!("did-ckb"), &serde_json::Value::Null),
            "{side}: the cell is under the did:ckb script and is no item: {tx}"
        );
    }

    // The cell page of each: the spent one, the live one, and the item.
    for (what, tx_hash, index, displayed) in [
        ("the spent cell", first, 2, false),
        ("the live cell", second, 1, false),
        ("the item", first, 1, true),
    ] {
        let (status, cell) = get(&chain.app, &format!("/api/v1/cells/{tx_hash}/{index}")).await;
        assert_eq!(status, StatusCode::OK, "{what}: {cell}");
        assert_eq!(cell["typeCellType"], "did-ckb", "{what}: {cell}");
        assert_eq!(!cell["display"].is_null(), displayed, "{what}: {cell}");
    }

    // The holder's cells: the live cell is a cell under a script, the item
    // an identity.
    let (status, cells) = get(
        &chain.app,
        &format!("/api/v1/addresses/{}/cells?limit=100", holder()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cells}");
    let row = |tx_hash: &str, index: u64| {
        cells["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["txHash"] == tx_hash && row["outputIndex"] == index)
            .unwrap_or_else(|| panic!("no row {tx_hash}:{index}: {cells}"))
    };
    let live = row(second, 1);
    assert_eq!(
        (&live["class"], &live["typeCellType"], &live["display"]),
        (
            &serde_json::json!("script"),
            &serde_json::json!("did-ckb"),
            &serde_json::Value::Null
        ),
        "{cells}"
    );
    let item = row(first, 1);
    assert_eq!(
        (&item["class"], &item["display"]["id"]),
        (&serde_json::json!("identity"), &serde_json::json!(item_hex)),
        "{cells}"
    );
    let (status, holdings) = get(
        &chain.app,
        &format!("/api/v1/addresses/{}/holdings", holder()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{holdings}");
}

/// Lane "token row and delta order", round 5: what the API answers over a
/// store the LIVE path wrote for sums above u128. Block 2 (the live path)
/// mints two cells of `u128::MAX` of a new sUDT to the holder, in owner mode
/// (`owner_mode_sudt`). The live sync stopped at that block; now every route
/// that reads the changed rows answers 200 with the exact decimal strings:
/// the token (its supply, 2 × u128::MAX), its holders, its transfers, the
/// holder's tokens, activities and holdings, the transaction, each cell
/// (whose own amount is u128::MAX), and the token's other routes (its
/// activities, activity feed, transactions, history, supply events,
/// distribution, capacity chart, and the token list).
///
/// Round 6 (C4): the routes that were held to 200 only are held to their
/// exact strings (the transaction's detail, the holder's holdings and
/// cells); the transaction's activity is asked and exact; and the live path
/// writes a third block a day later, so that the mint's day is a complete
/// one and the token's history serves its `daily[].supply` above u128.
#[tokio::test]
async fn sums_above_u128_written_by_the_live_path_are_served_exactly_by_every_route() {
    use short_data_token_chain::{
        holder, holder_cell, owner_mode_sudt, script_hash, synced_chain_to,
    };
    const ONCE_MAX: &str = "340282366920938463463374607431768211455";
    const TWICE_MAX: &str = "680564733841876926926749214863536422910";
    let max = format!("0x{}", hex::encode(u128::MAX.to_le_bytes()));
    // … and a block a day later, so that the mint's day is a complete one
    let chain = synced_chain_to(
        &[],
        vec![],
        &[],
        &[],
        vec![
            holder_cell(owner_mode_sudt(), max.clone()),
            holder_cell(owner_mode_sudt(), max),
        ],
        true,
    )
    .await;
    let app = &chain.app;
    let owner = holder();
    let funder = short_data_token_chain::funder();
    let token = script_hash(&owner_mode_sudt());
    // the holder's two token cells, by the cells route (it refuses with the
    // others below if the store is not served)
    let (status, listed) = get(app, &format!("/api/v1/addresses/{owner}/cells?class=token")).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the holder's token cells of a store the live path wrote: {listed}"
    );
    let cells: Vec<(String, u64)> = listed["data"]
        .as_array()
        .expect("the holder's token cells")
        .iter()
        .map(|row| {
            (
                row["txHash"].as_str().unwrap().to_string(),
                row["outputIndex"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(cells.len(), 2, "the holder's two token cells: {listed}");
    let tx_hash = cells[0].0.clone();

    // Every route first, so that one failure names all that refuse.
    let mut paths = vec![
        format!("/api/v1/tokens/{token}"),
        format!("/api/v1/tokens/{token}/holders?limit=10"),
        format!("/api/v1/tokens/{token}/transfers"),
        format!("/api/v1/addresses/{owner}/tokens"),
        format!("/api/v1/addresses/{owner}/activities"),
        format!("/api/v1/addresses/{owner}/holdings"),
        format!("/api/v1/addresses/{owner}/cells"),
        format!("/api/v1/transactions/{tx_hash}/detail"),
    ];
    let activity_path = format!("/api/v1/transactions/{tx_hash}/activity");
    for (cell_tx, index) in &cells {
        paths.push(format!("/api/v1/cells/{cell_tx}/{index}"));
    }
    // the token's other routes (paths[10..])
    for route in [
        "activities",
        "activity-feed",
        "transactions",
        "history",
        "supply-events",
        "distribution",
        "charts/capacity-history",
    ] {
        paths.push(format!("/api/v1/tokens/{token}/{route}"));
    }
    paths.push("/api/v1/tokens".to_string());
    paths.push(activity_path.clone());
    let mut answers = std::collections::HashMap::new();
    let mut refused = Vec::new();
    for path in &paths {
        let (status, body) = get(app, path).await;
        if status != StatusCode::OK {
            refused.push(format!("{} {path}: {body}", status.as_u16()));
        }
        answers.insert(path.clone(), body);
    }
    assert!(
        refused.is_empty(),
        "{} of {} routes refuse a sum above u128 the live path wrote:\n{}",
        refused.len(),
        paths.len(),
        refused.join("\n")
    );

    // the token's other routes: every sum they state is the exact string
    let of_token = |route: &str| &answers[&format!("/api/v1/tokens/{token}/{route}")];
    let exact = |route: &str, answer: &serde_json::Value, pointer: &str| {
        assert_eq!(
            answer.pointer(pointer),
            Some(&serde_json::json!(TWICE_MAX)),
            "{route} {pointer}: {answer}"
        );
    };
    for (route, pointer) in [
        ("activities", "/data/0/transfers/0/amount"),
        ("activity-feed", "/data/0/items/0/amount"),
        ("activity-feed", "/data/0/participants/1/itemDeltas/0/delta"),
        ("transactions", "/data/0/activity/items/0/amount"),
        ("supply-events", "/data/0/amount"),
        ("supply-events", "/data/0/supplyAfter"),
        ("distribution", "/totalSupply"),
        ("distribution", "/largestHolderBalance"),
        ("distribution", "/buckets/6/balance"),
    ] {
        exact(route, of_token(route), pointer);
    }
    exact(
        "the token list",
        &answers["/api/v1/tokens"],
        "/data/0/totalSupply",
    );
    let history = of_token("history");
    assert_eq!(
        (&history["mintCount"], &history["transfersCount"]),
        (&serde_json::json!(1), &serde_json::json!(1)),
        "the token's history: {history}"
    );
    // the mint's day is complete (block 3 is a day later): the day's supply
    // above u128 is the exact string
    assert_eq!(
        (&history["completeThrough"], &history["daily"]),
        (
            &serde_json::json!("2026-09-22"),
            &serde_json::json!([{
                "date": "2026-09-22",
                "supply": TWICE_MAX,
                "capacity": "80000000000",
                "occupiedCapacity": "28400000000",
                "freeCapacity": "51600000000",
            }])
        ),
        "the token's history, its one complete day: {history}"
    );

    // the transaction's activity: the item moved and the party's delta
    let activity = &answers[&activity_path];
    assert_eq!(
        activity["items"],
        serde_json::json!([{
            "kind": "token",
            "typeScriptHash": token,
            "amount": TWICE_MAX,
            "movement": "mint",
            "parties": 1,
            "decimals": null,
            "symbol": null,
        }]),
        "the transaction's activity, its item: {activity}"
    );
    let parties: Vec<(&str, &str, Vec<&str>)> = activity["participants"]
        .as_array()
        .expect("the activity's parties")
        .iter()
        .map(|party| {
            (
                party["lockHash"].as_str().unwrap(),
                party["ckbDelta"].as_str().unwrap(),
                party["itemDeltas"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|delta| delta["delta"].as_str().unwrap())
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        parties,
        vec![
            (funder.as_str(), "-80100000000", vec![]),
            (owner.as_str(), "80000000000", vec![TWICE_MAX]),
        ],
        "the transaction's activity, its parties: {activity}"
    );

    // the transaction's detail: each token output states its own amount
    let detail = &answers[&paths[7]];
    let outputs: Vec<(&str, &str, Option<&str>)> = detail["outputs"]
        .as_array()
        .expect("the transaction's outputs")
        .iter()
        .map(|output| {
            (
                output["cellType"].as_str().unwrap(),
                output["capacity"].as_str().unwrap(),
                output["display"]["amount"].as_str(),
            )
        })
        .collect();
    assert_eq!(
        (
            detail["fee"].as_str(),
            detail["inputsCapacity"].as_str(),
            outputs
        ),
        (
            Some("100000000"),
            Some("9999900000000"),
            vec![
                ("sudt", "40000000000", Some(ONCE_MAX)),
                ("sudt", "40000000000", Some(ONCE_MAX)),
                ("plain", "9919800000000", None),
            ]
        ),
        "the transaction's detail: {detail}"
    );

    // the holder's holdings: two token cells of one token, their capacity
    let holdings = &answers[&paths[5]];
    assert_eq!(
        (
            &holdings["balance"],
            &holdings["classes"]["token"],
            &holdings["holdings"],
            &holdings["liveCellsCount"],
        ),
        (
            &serde_json::json!("80000000000"),
            &serde_json::json!({
                "capacity": "80000000000",
                "cellCount": 2,
                "occupiedCapacity": "28400000000",
            }),
            &serde_json::json!({"dao": 0, "identity": 0, "object": 0, "token": 1}),
            &serde_json::json!(2),
        ),
        "the holder's holdings: {holdings}"
    );

    // the holder's cells: each states its own amount
    let listed_cells = &answers[&paths[6]];
    let rows: Vec<(&str, u64, &str, &str, &str, &str)> = listed_cells["data"]
        .as_array()
        .expect("the holder's cells")
        .iter()
        .map(|row| {
            (
                row["txHash"].as_str().unwrap(),
                row["outputIndex"].as_u64().unwrap(),
                row["class"].as_str().unwrap(),
                row["capacity"].as_str().unwrap(),
                row["display"]["id"].as_str().unwrap(),
                row["display"]["amount"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        (listed_cells["total"].as_u64(), rows),
        (
            Some(2),
            vec![
                (
                    tx_hash.as_str(),
                    0,
                    "token",
                    "40000000000",
                    token.as_str(),
                    ONCE_MAX
                ),
                (
                    tx_hash.as_str(),
                    1,
                    "token",
                    "40000000000",
                    token.as_str(),
                    ONCE_MAX
                ),
            ]
        ),
        "the holder's cells: {listed_cells}"
    );
    let page = &answers[&paths[0]];
    assert_eq!(page["totalSupply"], TWICE_MAX, "the token: {page}");
    assert_eq!(page["holdersCount"], 1, "the token: {page}");
    assert_eq!(page["transfersCount"], 1, "the token: {page}");
    let holders = &answers[&paths[1]];
    assert_eq!(
        holders["data"][0]["balance"], TWICE_MAX,
        "holders: {holders}"
    );
    let transfers = &answers[&paths[2]];
    assert_eq!(
        transfers["data"][0]["amount"], TWICE_MAX,
        "transfers: {transfers}"
    );
    let tokens = &answers[&paths[3]];
    assert_eq!(
        tokens["data"][0]["balance"], TWICE_MAX,
        "the holder's tokens: {tokens}"
    );
    let activities = &answers[&paths[4]];
    let deltas: Vec<&str> = activities["data"]
        .as_array()
        .expect("the holder's activities")
        .iter()
        .flat_map(|row| row["itemDeltas"].as_array().cloned().unwrap_or_default())
        .filter(|delta| delta["kind"] == "token")
        .map(|delta| delta["delta"].as_str().unwrap_or_default().to_string())
        .map(|delta| {
            if delta == TWICE_MAX {
                TWICE_MAX
            } else {
                "another"
            }
        })
        .collect();
    assert_eq!(
        deltas,
        vec![TWICE_MAX],
        "the holder's one token delta, + 2 × u128::MAX: {activities}"
    );
    for ((cell_tx, index), path) in cells.iter().zip(&paths[8..]) {
        let detail = &answers[path];
        assert_eq!(
            detail["display"]["amount"], ONCE_MAX,
            "the cell {cell_tx}:{index} holds its own amount: {detail}"
        );
    }
}
