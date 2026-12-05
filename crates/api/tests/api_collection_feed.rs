//! Collection feeds — `/spore/clusters/{id}`, `/assets/objects/{id}` and
//! `/assets/identities/{id}` `…/activity-feed` and `…/transactions`:
//! paging at the source (ID-COL-1) and the collection-perspective row context
//! `collectionContext` (OB-C13).

use crate::common::*;
use ckbadger_store::types::{
    IdentityCollectionAggregate, IdentityStandard, ItemDelta, ItemKind,
    ObjectCollectionActivityEntry, ParticipantDelta, ParticipantId, DOTBIT_SENTINEL_COLLECTION,
};

/// The header hash `seed_block_headers_at` writes for `block`.
fn header_hash(block: i64) -> Vec<u8> {
    vec![(block % 251) as u8; 32]
}

fn seeded_hash(tag: u8, seed: u32) -> [u8; 32] {
    let mut hash = [tag; 32];
    hash[..4].copy_from_slice(&seed.to_be_bytes());
    hash
}

/// The `.bit` account row the indexer writes with every account (re-sync
/// round E, round 2, F1: an identity collection's items are the ids its
/// standard has a row of, so a seeded feed writes it as a sync does).
fn put_dotbit_account_row(batch: &mut StoreBatch, account: &[u8], block: i64, tx_hash: &[u8]) {
    batch.put_identity(
        account,
        &ckbadger_store::types::IdentityEntry {
            unread: None,
            standard: IdentityStandard::DotBit,
            owner_lock_hash: Some(vec![0x11; 32]),
            name: None,
            is_live: true,
            created_at_block: block,
            created_at_tx: tx_hash.to_vec(),
            extra: ckbadger_store::types::IdentityExtra::DotBit {
                expired_at: None,
                registered_at: None,
                status: None,
            },
        },
    );
}

fn identity_delta(id: &[u8], standard: IdentityStandard, delta: i8) -> ItemDelta {
    ItemDelta {
        item_id: id.to_vec(),
        kind: ItemKind::Identity(standard),
        magnitude: 1.into(),
        negative: delta < 0,
    }
}

fn participant(lock: u8, item_deltas: Vec<ItemDelta>) -> ParticipantDelta {
    ParticipantDelta {
        id: ParticipantId::lock(&[lock; 32]).unwrap(),
        ckb_delta: 0,
        used_delta: 0,
        item_deltas,
        tags: 0,
        roles: 0,
    }
}

/// One committed transaction of a collection feed fixture.
struct FeedTx {
    block: i64,
    tx_idx: i32,
    hash: [u8; 32],
    outputs: i16,
    participants: Vec<ParticipantDelta>,
    protocol_actions: Vec<ProtocolAction>,
    /// The recognised type codes that ran, as the indexer records them on the row (C7).
    recognized_type_codes: Vec<ckbadger_store::types::TypeCode>,
}

/// A plain output payload owned by `lock` (no type script).
fn plain_cell(lock: u8) -> LiveCellInfo {
    let code = [0x41; 32];
    let args = vec![lock; 20];
    LiveCellInfo {
        capacity: 200_00000000,
        lock_code_hash: code,
        lock_hash_type: 1,
        lock_args: args,
        type_code_hash: None,
        type_hash_type: None,
        type_args: None,
        data_size: 0,
        udt_amount: None,
        data_hash: None,
    }
}

/// Location, index row, `TxActions` and output payloads of `tx` — what the
/// canonical feed projections read for one row.
fn put_feed_tx(batch: &mut StoreBatch, tx: &FeedTx) {
    let timestamp = 1_700_000_000_000 + tx.block * 1_000;
    for output in 0..tx.outputs {
        batch
            .put_cell_payload_by_outpoint(&tx.hash, output, &plain_cell(0x11))
            .unwrap();
    }
    batch.put_tx_hash_map(&tx.hash, tx.block, tx.tx_idx);
    batch.put_tx_index(
        tx.block,
        tx.tx_idx,
        &TxIndexEntry {
            tx_hash: tx.hash,
            is_cellbase: false,
            timestamp,
            inputs_count: 1,
            outputs_count: tx.outputs,
            fee: 1_000,
            tx_size: 300,
            cycles: Some(1_000),
            semantic_tags: 0,
        },
    );
    batch.put_tx_actions(&TxActions {
        tx_hash: tx.hash.to_vec(),
        block_hash: header_hash(tx.block),
        block_number: tx.block,
        tx_index: tx.tx_idx,
        timestamp,
        is_cellbase: false,
        protocol_actions: tx.protocol_actions.clone(),
        type_calls: vec![],
        lock_calls: vec![],
        recognized_type_codes: tx.recognized_type_codes.clone(),
        participants: tx.participants.clone(),
    });
}

fn collection_activity(tx: &FeedTx, actions: Vec<AssetAction>) -> ObjectCollectionActivityEntry {
    ObjectCollectionActivityEntry {
        tx_hash: tx.hash.to_vec(),
        block_hash: header_hash(tx.block),
        timestamp_ms: 1_700_000_000_000 + tx.block * 1_000,
        actions,
    }
}

/// A `.bit` collection whose history is `n` registrations, two per block,
/// each minting one account to lock `0x11…`. Returns the rows newest first as
/// `(block, tx_index, tx_hash)`.
fn seed_dotbit_registrations(store: &Arc<CkbadgerStore>, n: u32) -> Vec<(i64, i32, String)> {
    let blocks: Vec<(i64, i64)> = (0..=i64::from(n / 2 + 1))
        .map(|block| (block, 1_700_000_000_000 + block * 1_000))
        .collect();
    seed_block_headers_at(store, &blocks);
    let mut batch = StoreBatch::new(store.as_ref());
    let mut rows = Vec::new();
    for seed in 0..n {
        let account = &seeded_hash(0xA0, seed)[..20];
        let tx = FeedTx {
            block: 1 + i64::from(seed / 2),
            tx_idx: (seed % 2) as i32,
            hash: seeded_hash(0xB0, seed),
            outputs: 1,
            participants: vec![participant(
                0x11,
                vec![identity_delta(account, IdentityStandard::DotBit, 1)],
            )],
            protocol_actions: vec![],
            // the account's cell's .bit AccountCell type script ran (0x96… by type), as the
            // indexer records the recognised codes that ran (C7)
            recognized_type_codes: vec![ckbadger_store::types::TypeCode {
                code_hash: [0x96; 32],
                hash_type: 1,
            }],
        };
        put_feed_tx(&mut batch, &tx);
        batch.put_dotbit_account_outpoint(&tx.hash, 0, account);
        batch.put_dotbit_outpoint_by_account_id(account, &tx.hash, 0, AssetAction::Mint);
        put_dotbit_account_row(&mut batch, account, tx.block, &tx.hash);
        batch.put_identity_collection_activity(
            &DOTBIT_SENTINEL_COLLECTION,
            tx.block,
            tx.tx_idx,
            &collection_activity(&tx, vec![AssetAction::Mint]),
        );
        rows.push((tx.block, tx.tx_idx, format!("0x{}", hex::encode(tx.hash))));
    }
    batch.put_identity_collection_aggregate(
        &DOTBIT_SENTINEL_COLLECTION,
        &IdentityCollectionAggregate {
            unread_count: 0,
            name: Some(".bit".to_string()),
            standard: IdentityStandard::DotBit,
            total_count: i64::from(n),
            live_count: i64::from(n),
            holders_count: 1,
            activities_count: i64::from(n),
        },
    );
    batch.commit().unwrap();
    rows.sort_by_key(|(block, index, _)| std::cmp::Reverse((*block, *index)));
    rows
}

/// A router over `store` with no warmup and no background loops, so the
/// store's read counters see only the request under test.
fn quiet_router(store: Arc<CkbadgerStore>) -> axum::Router {
    router_from_state(test_app_state(test_config(store)))
}

/// ID-COL-1: the `.bit` collection page (653,018 activities) never answered
/// because the feed read the collection's entire history before paging. A
/// page's store reads must depend on `limit`, not on how long the history is.
#[tokio::test]
async fn collection_feed_page_reads_do_not_grow_with_collection_history() {
    let mut reads = Vec::new();
    for n in [30, 2_100] {
        let store = test_store();
        seed_dotbit_registrations(&store, n);
        let app = quiet_router(store.clone());
        for route in ["activity-feed", "transactions"] {
            store.reset_read_call_counters();
            let (status, page) =
                get_json(&app, &format!("/assets/identities/dotbit/{route}?limit=10")).await;
            assert_eq!(status, StatusCode::OK, "{route} n={n}: {page}");
            assert_eq!(page["data"].as_array().unwrap().len(), 10, "{page}");
            assert_eq!(page["total"], n, "{route} n={n}");
            reads.push((route, n, store.read_call_counts()));
        }
    }
    // the third read's T SHOULD-2, carried to C7: the .bit accounts' rows name their AccountCell
    // code (0x96), the row's own (`recognizedTypes`, no cell read per item)
    let store = test_store();
    seed_dotbit_registrations(&store, 2);
    let app = quiet_router(store);
    let (status, feed) = get_json(&app, "/assets/identities/dotbit/activity-feed?limit=10").await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    for row in feed["data"].as_array().unwrap() {
        assert_eq!(
            row["recognizedTypes"],
            serde_json::json!([{
                "typeCodeHash": format!("0x{}", "96".repeat(32)),
                "typeHashType": "type",
                "scriptName": null,
                "scriptNameBy": null,
            }]),
            "{row}"
        );
    }
    for route in ["activity-feed", "transactions"] {
        let counts: Vec<_> = reads
            .iter()
            .filter(|(r, _, _)| *r == route)
            .map(|(_, n, counts)| (*n, *counts))
            .collect();
        assert_eq!(
            counts[0].1, counts[1].1,
            "{route}: page-1 (get_cf, multi_get_cf) reads grew with history: {counts:?}"
        );
    }
}

/// Walking every page from `nextCursor` yields the whole history newest
/// first, with no duplicate and no gap, and the last page has no cursor.
#[tokio::test]
async fn collection_feed_cursor_walks_the_history_without_gaps() {
    let store = test_store();
    let expected = seed_dotbit_registrations(&store, 35);
    let app = quiet_router(store);
    for route in ["activity-feed", "transactions"] {
        let hash_key = if route == "transactions" {
            "hash"
        } else {
            "txHash"
        };
        let mut seen = Vec::new();
        let mut cursor: Option<String> = None;
        let mut pages = 0;
        loop {
            let path = match &cursor {
                Some(cursor) => {
                    format!("/assets/identities/dotbit/{route}?limit=10&cursor={cursor}")
                }
                None => format!("/assets/identities/dotbit/{route}?limit=10"),
            };
            let (status, page) = get_json(&app, &path).await;
            assert_eq!(status, StatusCode::OK, "{path}: {page}");
            pages += 1;
            for row in page["data"].as_array().unwrap() {
                seen.push(row[hash_key].as_str().unwrap().to_string());
            }
            assert_eq!(page["hasMore"], !page["nextCursor"].is_null(), "{page}");
            match page["nextCursor"].as_str() {
                Some(next) => cursor = Some(next.to_string()),
                None => break,
            }
            assert!(pages < 10, "{route}: cursor never ends");
        }
        assert_eq!(pages, 4, "{route}");
        let expected: Vec<_> = expected.iter().map(|(_, _, hash)| hash.clone()).collect();
        assert_eq!(seen, expected, "{route}: pages must tile the history");
    }
}

fn object_delta(id: &[u8], delta: i8) -> ItemDelta {
    ItemDelta {
        item_id: id.to_vec(),
        kind: ItemKind::Object,
        magnitude: 1.into(),
        negative: delta < 0,
    }
}

fn spore_entry(cluster: &[u8]) -> ObjectEntry {
    ObjectEntry {
        unread: None,
        standard: ObjectStandard::Spore,
        collection_id: Some(cluster.to_vec()),
        token_id: None,
        owner_lock_hash: Some(vec![0x22; 32]),
        name: None,
        description: None,
        is_live: true,
        created_at_block: 1,
        created_at_tx: vec![0x99; 32],
        extra: ObjectExtra::Spore {
            content_type: "image/png".to_string(),
            content_length: 10,
            media_profile: Default::default(),
        },
    }
}

fn cluster_entry(name: &str) -> ObjectEntry {
    ObjectEntry {
        unread: None,
        standard: ObjectStandard::SporeCluster,
        collection_id: None,
        token_id: None,
        owner_lock_hash: Some(vec![0x11; 32]),
        name: Some(name.to_string()),
        description: None,
        is_live: true,
        created_at_block: 0,
        created_at_tx: vec![0x98; 32],
        extra: ObjectExtra::SporeCluster,
    }
}

fn row_of<'a>(page: &'a serde_json::Value, key: &str, hash: &[u8; 32]) -> &'a serde_json::Value {
    let hash = format!("0x{}", hex::encode(hash));
    page["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row[key] == hash.as_str())
        .unwrap_or_else(|| panic!("row {hash} missing: {page}"))
}

const NERVAPE: [u8; 32] = [0xCA; 32];
const OTHER_CLUSTER: [u8; 32] = [0xCB; 32];
/// Block 18,883,769's shape: one transaction moves Nervape spores (12
/// transferred, 1 burned) and mints one spore of another cluster.
const MIXED_TX: [u8; 32] = [0xF9; 32];

fn nervape_spore(n: u8) -> [u8; 32] {
    let mut id = [0x51; 32];
    id[31] = n;
    id
}
const OTHER_SPORE: [u8; 32] = [0x85; 32];

fn seed_two_cluster_transaction(store: &Arc<CkbadgerStore>) {
    seed_two_cluster_transaction_with(store, Vec::new());
}

/// [`seed_two_cluster_transaction`] with `extra` parties after its three (who change no object).
fn seed_two_cluster_transaction_with(store: &Arc<CkbadgerStore>, extra: Vec<ParticipantDelta>) {
    seed_block_headers_at(store, &[(0, 1_700_000_000_000), (5, 1_700_000_005_000)]);
    let mut batch = StoreBatch::new(store.as_ref());
    for (cluster, name, total) in [(NERVAPE, "Nervape", 13), (OTHER_CLUSTER, "Other", 1)] {
        batch.put_spore(&cluster, &cluster_entry(name));
        batch.put_cluster_aggregate(
            &cluster,
            &ClusterAggregate {
                name: Some(name.to_string()),
                total_count: total,
                live_count: total,
                ..Default::default()
            },
        );
    }
    // the clusters' and the spores' creating transactions, as the indexer records them
    seed_creating_tx(
        &mut batch,
        0,
        7,
        [0x98; 32],
        [0x4b; 32],
        &[&NERVAPE, &OTHER_CLUSTER],
    );
    let minted: Vec<[u8; 32]> = (0..13u8).map(nervape_spore).chain([OTHER_SPORE]).collect();
    let minted: Vec<&[u8]> = minted.iter().map(|id| id.as_slice()).collect();
    seed_creating_tx(&mut batch, 0, 8, [0x99; 32], [0x4a; 32], &minted);
    let mut sender = Vec::new();
    let mut receiver = Vec::new();
    for n in 0..13u8 {
        let id = nervape_spore(n);
        batch.put_spore(&id, &spore_entry(&NERVAPE));
        batch.put_spore_by_cluster(&NERVAPE, &id);
        sender.push(object_delta(&id, -1));
        // Spores 0..12 move to the receiver; spore 12 is burned.
        if n < 12 {
            receiver.push(object_delta(&id, 1));
            batch.put_item_outpoint(
                ckbadger_store::ItemById::Spore,
                &MIXED_TX,
                i16::from(n),
                &id,
            );
        }
    }
    batch.put_spore(&OTHER_SPORE, &spore_entry(&OTHER_CLUSTER));
    batch.put_spore_by_cluster(&OTHER_CLUSTER, &OTHER_SPORE);
    batch.put_item_outpoint(ckbadger_store::ItemById::Spore, &MIXED_TX, 12, &OTHER_SPORE);
    let tx = FeedTx {
        block: 5,
        tx_idx: 3,
        hash: MIXED_TX,
        outputs: 13,
        participants: [
            participant(0x31, sender),
            participant(0x32, receiver),
            participant(0x33, vec![object_delta(&OTHER_SPORE, 1)]),
        ]
        .into_iter()
        .chain(extra)
        .collect(),
        protocol_actions: vec![],
        recognized_type_codes: vec![],
    };
    put_feed_tx(&mut batch, &tx);
    batch.put_object_collection_activity(
        &NERVAPE,
        5,
        3,
        &collection_activity(&tx, vec![AssetAction::Transfer, AssetAction::Burn]),
    );
    batch.put_object_collection_activity(
        &OTHER_CLUSTER,
        5,
        3,
        &collection_activity(&tx, vec![AssetAction::Mint]),
    );
    batch.commit().unwrap();
}

/// OB-C13: a Nervape collection row read "Object mint" because the frontend
/// labelled it from the transaction's first item delta — another cluster's
/// mint. Each collection feed row now says what the transaction did to the
/// items of THAT collection, computed once by the API.
#[tokio::test]
async fn collection_feed_rows_carry_their_own_collection_context() {
    let store = test_store();
    seed_two_cluster_transaction(&store);
    let app = quiet_router(store);
    let nervape_items: Vec<_> = (0..13u8)
        .map(|n| {
            serde_json::json!({
                "id": format!("0x{}", hex::encode(nervape_spore(n))),
                "change": if n < 12 { "transferred" } else { "burned" },
            })
        })
        .collect();
    for (prefix, cluster, expected) in [
        (
            "spore/clusters",
            NERVAPE,
            serde_json::json!({
                "action": "mixed", "minted": 0, "burned": 1, "transferred": 12, "remadeSameLock": 0, "updated": 0, "unread": 0,
                "items": nervape_items,
            }),
        ),
        (
            "assets/objects",
            NERVAPE,
            serde_json::json!({
                "action": "mixed", "minted": 0, "burned": 1, "transferred": 12, "remadeSameLock": 0, "updated": 0, "unread": 0,
                "items": nervape_items,
            }),
        ),
        (
            "assets/objects",
            OTHER_CLUSTER,
            serde_json::json!({
                "action": "mint", "minted": 1, "burned": 0, "transferred": 0, "remadeSameLock": 0, "updated": 0, "unread": 0,
                "items": [{"id": format!("0x{}", hex::encode(OTHER_SPORE)), "change": "minted"}],
            }),
        ),
    ] {
        let base = format!("/{prefix}/0x{}", hex::encode(cluster));
        for (route, key) in [("activity-feed", "txHash"), ("transactions", "hash")] {
            let (status, page) = get_json(&app, &format!("{base}/{route}")).await;
            assert_eq!(status, StatusCode::OK, "{base}/{route}: {page}");
            assert_eq!(
                row_of(&page, key, &MIXED_TX)["collectionContext"],
                expected,
                "{base}/{route}"
            );
        }
    }
}

fn drawn_locks(row: &serde_json::Value) -> Vec<String> {
    row["participants"]
        .as_array()
        .unwrap_or_else(|| panic!("a row draws its parties: {row}"))
        .iter()
        .map(|p| p["lockHash"].as_str().unwrap().to_string())
        .collect()
}

fn locks_of(locks: &[u8]) -> Vec<String> {
    locks
        .iter()
        .map(|lock| format!("0x{}", hex::encode([*lock; 32])))
        .collect()
}

/// Polish lane S (closing P1-3): a collection's row drew the five largest CKB changes of a large
/// transaction, whoever moved its objects. The two-cluster transaction with six more parties
/// (0x60 to 0x65, moving `1_000 + i` CKB each way and no object; 0x31, 0x32 and 0x33 move objects
/// and no CKB): Nervape's row draws first the two parties whose Nervape spores moved (0x31 gave
/// 13, 0x32 got 12), the other cluster's row the one that got its spore (0x33), each then the
/// largest CKB changes to five; the global feed's row draws the five largest CKB changes.
#[tokio::test]
async fn a_collection_row_draws_the_parties_whose_holding_of_its_items_changed() {
    let store = test_store();
    let extra = (0x60..=0x65u8)
        .map(|lock| ParticipantDelta {
            ckb_delta: if lock % 2 == 0 { -1 } else { 1 } * (100_000_000_000 + i128::from(lock)),
            ..participant(lock, vec![])
        })
        .collect();
    seed_two_cluster_transaction_with(&store, extra);
    let app = quiet_router(store);
    for (prefix, cluster, drawn) in [
        ("spore/clusters", NERVAPE, [0x31, 0x32, 0x63, 0x64, 0x65]),
        ("assets/objects", NERVAPE, [0x31, 0x32, 0x63, 0x64, 0x65]),
        (
            "assets/objects",
            OTHER_CLUSTER,
            [0x33, 0x62, 0x63, 0x64, 0x65],
        ),
    ] {
        let path = format!("/{prefix}/0x{}/activity-feed", hex::encode(cluster));
        let (status, page) = get_json(&app, &path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {page}");
        let row = row_of(&page, "txHash", &MIXED_TX);
        assert_eq!(row["participantCount"], 9, "{path}: {row}");
        assert_eq!(drawn_locks(row), locks_of(&drawn), "{path}: {row}");
    }
    let (status, global) = get_json(&app, "/activities").await;
    assert_eq!(status, StatusCode::OK, "{global}");
    let row = row_of(&global, "txHash", &MIXED_TX);
    assert_eq!(
        drawn_locks(row),
        locks_of(&[0x61, 0x62, 0x63, 0x64, 0x65]),
        "{row}"
    );
}

/// R12 on the asset feeds: the participants' object deltas of a collection
/// feed row name each spore's own cluster (the same seam as `/activities`), so
/// the Nervape row shows the other cluster's mint under "Other", not Nervape.
#[tokio::test]
async fn collection_feed_object_deltas_name_their_own_cluster() {
    let store = test_store();
    seed_two_cluster_transaction(&store);
    let app = quiet_router(store);
    let (status, page) = get_json(
        &app,
        &format!("/spore/clusters/0x{}/activity-feed", hex::encode(NERVAPE)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let row = row_of(&page, "txHash", &MIXED_TX);
    let deltas: Vec<_> = row["participants"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["itemDeltas"].as_array().unwrap().iter().cloned())
        .collect();
    assert_eq!(deltas.len(), 13 + 12 + 1, "{row}");
    for delta in &deltas {
        let (cluster, name) = if delta["objectId"] == format!("0x{}", hex::encode(OTHER_SPORE)) {
            (OTHER_CLUSTER, "Other")
        } else {
            (NERVAPE, "Nervape")
        };
        assert_eq!(
            delta["collection"],
            serde_json::json!({"id": format!("0x{}", hex::encode(cluster)), "name": name}),
            "{delta}"
        );
        assert_eq!(delta["class"], "object", "{delta}");
        assert_eq!(delta["composition"], "unknown", "{delta}");
    }
}

/// Re-sync round E, round 4, J3: an id an item delta of the standard names
/// and that has no `identity_data` row is the store contradicting itself:
/// the feed answers an error naming the transaction and the id (the skip is
/// the `.cell` ring root's alone, by its id: round 6, L5). Seeded: two
/// accounts registered by one transaction, the second without its row.
#[tokio::test]
async fn an_identity_a_delta_names_with_no_row_is_an_error_naming_it() {
    let store = test_store();
    seed_block_headers_at(
        store.as_ref(),
        &[(0, 1_700_000_000_000), (7, 1_700_000_007_000)],
    );
    let (kept, lost) = ([0x2E; 20], [0x2F; 20]);
    let hash = [0xE8; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    let tx = FeedTx {
        block: 7,
        tx_idx: 1,
        hash,
        outputs: 2,
        participants: vec![participant(
            0x11,
            vec![
                identity_delta(&kept, IdentityStandard::DotBit, 1),
                identity_delta(&lost, IdentityStandard::DotBit, 1),
            ],
        )],
        protocol_actions: vec![],
        recognized_type_codes: vec![],
    };
    put_feed_tx(&mut batch, &tx);
    for (index, account) in [(0i16, &kept), (1, &lost)] {
        batch.put_dotbit_account_outpoint(&hash, index, account);
        batch.put_dotbit_outpoint_by_account_id(account, &hash, index, AssetAction::Mint);
    }
    put_dotbit_account_row(&mut batch, &kept, 7, &hash);
    batch.put_identity_collection_activity(
        &DOTBIT_SENTINEL_COLLECTION,
        7,
        1,
        &collection_activity(&tx, vec![AssetAction::Mint]),
    );
    batch.put_identity_collection_aggregate(
        &DOTBIT_SENTINEL_COLLECTION,
        &IdentityCollectionAggregate {
            unread_count: 0,
            name: Some(".bit".to_string()),
            standard: IdentityStandard::DotBit,
            total_count: 2,
            live_count: 2,
            holders_count: 1,
            activities_count: 1,
        },
    );
    batch.commit().unwrap();
    let app = quiet_router(store);
    for route in ["activity-feed", "transactions"] {
        let (status, body) = get_json(&app, &format!("/assets/identities/dotbit/{route}")).await;
        let message = body["message"].as_str().unwrap_or_default();
        assert!(
            status == StatusCode::INTERNAL_SERVER_ERROR
                && message.contains(&hex::encode(hash))
                && message.contains(&hex::encode(lost))
                && message.contains("no identity row"),
            "{route}: {status} {body}"
        );
    }
}

/// Re-sync round E, round 6, L5: the skip is what the chain makes, by name.
/// An output whose by-id out-point row names an id with no `identity_data`
/// row is, by the writers, only the `.cell` ring root; any other is the store
/// contradicting itself, though no item delta names it: a renewal's account
/// whose row is lost answers an error naming the transaction and the id (it
/// answered 200 without the item, beside the other account the transaction
/// renewed). Seeded: one transaction renews two accounts (no item delta), the
/// second without its row.
#[tokio::test]
async fn a_renewal_whose_account_has_no_row_is_an_error_naming_it() {
    let store = test_store();
    seed_block_headers_at(
        store.as_ref(),
        &[(0, 1_700_000_000_000), (7, 1_700_000_007_000)],
    );
    let (kept, account) = ([0x2B; 20], [0x2C; 20]);
    let renew_tx = [0xE9; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    let tx = FeedTx {
        block: 7,
        tx_idx: 1,
        hash: renew_tx,
        outputs: 2,
        participants: vec![participant(0x11, vec![])],
        protocol_actions: vec![],
        recognized_type_codes: vec![],
    };
    put_feed_tx(&mut batch, &tx);
    for (index, id) in [(0i16, &kept), (1, &account)] {
        batch.put_dotbit_account_outpoint(&renew_tx, index, id);
        batch.put_dotbit_outpoint_by_account_id(id, &renew_tx, index, AssetAction::Renew);
    }
    put_dotbit_account_row(&mut batch, &kept, 0, &[0xE6; 32]);
    batch.put_identity_collection_activity(
        &DOTBIT_SENTINEL_COLLECTION,
        7,
        1,
        &collection_activity(&tx, vec![AssetAction::Renew, AssetAction::Renew]),
    );
    batch.put_identity_collection_aggregate(
        &DOTBIT_SENTINEL_COLLECTION,
        &IdentityCollectionAggregate {
            unread_count: 0,
            name: Some(".bit".to_string()),
            standard: IdentityStandard::DotBit,
            total_count: 2,
            live_count: 2,
            holders_count: 1,
            activities_count: 1,
        },
    );
    batch.commit().unwrap();
    let app = quiet_router(store);
    for route in ["activity-feed", "transactions"] {
        let (status, body) = get_json(&app, &format!("/assets/identities/dotbit/{route}")).await;
        let message = body["message"].as_str().unwrap_or_default();
        assert!(
            status == StatusCode::INTERNAL_SERVER_ERROR
                && message.contains(&hex::encode(renew_tx))
                && message.contains(&hex::encode(account))
                && message.contains("no identity row"),
            "{route}: {status} {body}"
        );
    }
}

/// A `.bit` renewal keeps the account with its owner (no item delta); from
/// the collection's side the account was updated.
#[tokio::test]
async fn identity_collection_renewal_is_an_update() {
    let store = test_store();
    seed_block_headers_at(
        store.as_ref(),
        &[(0, 1_700_000_000_000), (7, 1_700_000_007_000)],
    );
    let account = [0x2D; 20];
    let renew_tx = [0xE7; 32];
    let mut batch = StoreBatch::new(store.as_ref());
    let tx = FeedTx {
        block: 7,
        tx_idx: 1,
        hash: renew_tx,
        outputs: 1,
        participants: vec![participant(0x11, vec![])],
        protocol_actions: vec![],
        recognized_type_codes: vec![],
    };
    put_feed_tx(&mut batch, &tx);
    batch.put_dotbit_account_outpoint(&renew_tx, 0, &account);
    batch.put_dotbit_outpoint_by_account_id(&account, &renew_tx, 0, AssetAction::Renew);
    put_dotbit_account_row(&mut batch, &account, 0, &[0xE6; 32]);
    batch.put_identity_collection_activity(
        &DOTBIT_SENTINEL_COLLECTION,
        7,
        1,
        &collection_activity(&tx, vec![AssetAction::Renew]),
    );
    batch.put_identity_collection_aggregate(
        &DOTBIT_SENTINEL_COLLECTION,
        &IdentityCollectionAggregate {
            unread_count: 0,
            name: Some(".bit".to_string()),
            standard: IdentityStandard::DotBit,
            total_count: 1,
            live_count: 1,
            holders_count: 1,
            activities_count: 1,
        },
    );
    batch.commit().unwrap();
    let app = quiet_router(store);
    for (route, key) in [("activity-feed", "txHash"), ("transactions", "hash")] {
        let (status, page) = get_json(&app, &format!("/assets/identities/dotbit/{route}")).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(
            row_of(&page, key, &renew_tx)["collectionContext"],
            serde_json::json!({
                "action": "update", "minted": 0, "burned": 0, "transferred": 0, "remadeSameLock": 0, "updated": 1, "unread": 0,
                "items": [{"id": format!("0x{}", hex::encode(account)), "change": "updated"}],
            }),
            "{route}"
        );
    }
}

/// Lane M, fourth fix round (READ-M4 M4-1): a classified item's transfer
/// (Spore, m-NFT: no recorded action, a cell created and consumed) is told
/// from a cell remade under its holder's lock by the holders' item deltas the
/// route already reads: a transfer a holder GAINED (an arrival) is
/// `transferred`; a created cell no holder gained (the indexer writes no delta
/// for an id on both sides of one lock) is `remadeSameLock`, its row action
/// `remake`. Seeded: a cluster's spore handed on, one remade, both in one
/// transaction; an m-NFT class's token remade into two cells under its lock,
/// and another handed on in two cells to one new holder.
#[tokio::test]
async fn collection_feed_tells_a_transfer_from_a_cell_remade_under_its_lock() {
    const CLUSTER: [u8; 32] = [0xC7; 32];
    const CLASS: [u8; 24] = [0xAB; 24];
    let spore = |n: u8| {
        let mut id = [0x61; 32];
        id[31] = n;
        id
    };
    let token = |n: u32| {
        let mut id = CLASS.to_vec();
        id.extend_from_slice(&n.to_be_bytes());
        id
    };
    let (handed, remade, both_handed, both_remade) = (spore(1), spore(2), spore(3), spore(4));
    let store = test_store();
    seed_block_headers_at(&store, &[(0, 1_700_000_000_000), (5, 1_700_000_005_000)]);
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_spore(&CLUSTER, &cluster_entry("Remakes"));
    batch.put_cluster_aggregate(
        &CLUSTER,
        &ClusterAggregate {
            name: Some("Remakes".to_string()),
            total_count: 4,
            live_count: 4,
            ..Default::default()
        },
    );
    batch.put_mnft_collection_aggregate(
        &CLASS,
        &MnftCollectionAggregate {
            name: Some("Class".to_string()),
            standard: ObjectStandard::MnftToken,
            total_count: 4,
            live_count: 4,
            activities_count: 4,
            ..Default::default()
        },
    );
    seed_creating_tx(&mut batch, 0, 7, [0x98; 32], [0x4b; 32], &[&CLUSTER]);
    let spores = [handed, remade, both_handed, both_remade];
    let spore_ids: Vec<&[u8]> = spores.iter().map(|id| id.as_slice()).collect();
    seed_creating_tx(&mut batch, 0, 8, [0x99; 32], [0x4a; 32], &spore_ids);
    for id in &spores {
        batch.put_spore(id, &spore_entry(&CLUSTER));
        batch.put_spore_by_cluster(&CLUSTER, id);
    }
    let txs = [
        // the spore handed to another lock: its old holder departs, its new one arrives
        (
            1,
            [0xE1; 32],
            1,
            vec![
                participant(0x31, vec![object_delta(&handed, -1)]),
                participant(0x32, vec![object_delta(&handed, 1)]),
            ],
        ),
        // the spore remade under its lock: no delta
        (2, [0xE2; 32], 1, vec![participant(0x31, vec![])]),
        // both in one transaction
        (
            3,
            [0xE3; 32],
            2,
            vec![
                participant(0x31, vec![object_delta(&both_handed, -1)]),
                participant(0x32, vec![object_delta(&both_handed, 1)]),
            ],
        ),
        // the m-NFT token remade into two cells under its holder's lock: on both sides, no delta
        (4, [0xE4; 32], 2, vec![participant(0x31, vec![])]),
        // another token handed on in two cells to one new holder: the builder writes an arrival a
        // cell, two (fifth round, READ-M5 M5-1 c: the fixture wrote one)
        (
            5,
            [0xE5; 32],
            2,
            vec![
                participant(0x31, vec![object_delta(&token(2), -1)]),
                participant(
                    0x32,
                    vec![object_delta(&token(2), 1), object_delta(&token(2), 1)],
                ),
            ],
        ),
        // a token split between its holder and another: the holder on both sides (no delta), the
        // other arriving, no departure (READ-M5 M5-1 a)
        (
            6,
            [0xE6; 32],
            2,
            vec![
                participant(0x31, vec![]),
                participant(0x32, vec![object_delta(&token(3), 1)]),
            ],
        ),
        // one holder's cell of a token going to another holder who spends and re-creates its own
        // cell of it: a departure, no arrival (READ-M5 M5-1 b)
        (
            7,
            [0xE7; 32],
            2,
            vec![
                participant(0x31, vec![object_delta(&token(4), -1)]),
                participant(0x32, vec![]),
            ],
        ),
    ];
    for (tx_idx, hash, outputs, participants) in &txs {
        let tx = FeedTx {
            block: 5,
            tx_idx: *tx_idx,
            hash: *hash,
            outputs: *outputs,
            participants: participants.clone(),
            protocol_actions: vec![],
            recognized_type_codes: vec![],
        };
        put_feed_tx(&mut batch, &tx);
        let collection: &[u8] = if *tx_idx <= 3 { &CLUSTER } else { &CLASS };
        batch.put_object_collection_activity(
            collection,
            5,
            *tx_idx,
            &collection_activity(&tx, vec![AssetAction::Transfer]),
        );
    }
    batch.put_item_outpoint(ckbadger_store::ItemById::Spore, &[0xE1; 32], 0, &handed);
    batch.put_item_outpoint(ckbadger_store::ItemById::Spore, &[0xE2; 32], 0, &remade);
    batch.put_item_outpoint(
        ckbadger_store::ItemById::Spore,
        &[0xE3; 32],
        0,
        &both_handed,
    );
    batch.put_item_outpoint(
        ckbadger_store::ItemById::Spore,
        &[0xE3; 32],
        1,
        &both_remade,
    );
    for n in [1, 2, 3, 4] {
        batch.put_mnft(
            &token(n),
            &ObjectEntry {
                unread: None,
                standard: ObjectStandard::MnftToken,
                collection_id: Some(CLASS.to_vec()),
                token_id: Some(token(n)),
                owner_lock_hash: Some(vec![0x22; 32]),
                name: None,
                description: None,
                is_live: true,
                created_at_block: 1,
                created_at_tx: vec![0x97; 32],
                extra: ObjectExtra::MnftToken {
                    token_index: n,
                    characteristic: vec![0; 8],
                    configure: 0,
                    state: 0,
                },
            },
        );
        batch.put_mnft_by_collection(&CLASS, &token(n));
    }
    for output in 0..2 {
        batch.put_mnft_token_outpoint(&[0xE4; 32], output, &token(1));
        batch.put_mnft_token_outpoint(&[0xE5; 32], output, &token(2));
        batch.put_mnft_token_outpoint(&[0xE6; 32], output, &token(3));
        batch.put_mnft_token_outpoint(&[0xE7; 32], output, &token(4));
    }
    batch.commit().unwrap();
    let app = quiet_router(store);
    let id = |id: &[u8]| format!("0x{}", hex::encode(id));
    let context = |action: &str, transferred: u32, remade: u32, items: serde_json::Value| {
        serde_json::json!({
            "action": action, "minted": 0, "burned": 0, "transferred": transferred,
            "remadeSameLock": remade, "updated": 0, "unread": 0, "items": items,
        })
    };
    let expected = [
        (
            "spore/clusters",
            CLUSTER.to_vec(),
            [0xE1; 32],
            context(
                "transfer",
                1,
                0,
                serde_json::json!([{"id": id(&handed), "change": "transferred"}]),
            ),
        ),
        (
            "spore/clusters",
            CLUSTER.to_vec(),
            [0xE2; 32],
            context(
                "remake",
                0,
                1,
                serde_json::json!([{"id": id(&remade), "change": "remadeSameLock"}]),
            ),
        ),
        (
            "spore/clusters",
            CLUSTER.to_vec(),
            [0xE3; 32],
            context(
                "mixed",
                1,
                1,
                serde_json::json!([
                    {"id": id(&both_handed), "change": "transferred"},
                    {"id": id(&both_remade), "change": "remadeSameLock"},
                ]),
            ),
        ),
        (
            "assets/objects",
            CLASS.to_vec(),
            [0xE4; 32],
            context(
                "remake",
                0,
                1,
                serde_json::json!([{"id": id(&token(1)), "change": "remadeSameLock"}]),
            ),
        ),
        (
            "assets/objects",
            CLASS.to_vec(),
            [0xE5; 32],
            context(
                "transfer",
                1,
                0,
                serde_json::json!([{"id": id(&token(2)), "change": "transferred"}]),
            ),
        ),
        // KNOWN WRONG WORD (READ-M5 M5-1 a): a split reads "minted" (the class page says "Issued 1")
        // of a transaction that issued nothing; the route reads the holders' deltas alone, and the
        // row's stored actions, which hold a transfer, are not read for it. Pinned as it stands; the
        // indexer's record of the action settles it (the re-sync set)
        (
            "assets/objects",
            CLASS.to_vec(),
            [0xE6; 32],
            serde_json::json!({
                "action": "mint", "minted": 1, "burned": 0, "transferred": 0,
                "remadeSameLock": 0, "updated": 0, "unread": 0,
                "items": [{"id": id(&token(3)), "change": "minted"}],
            }),
        ),
        // a holder lost it: a remake asks for no arrival AND no departure (READ-M5 M5-1 b)
        (
            "assets/objects",
            CLASS.to_vec(),
            [0xE7; 32],
            context(
                "transfer",
                1,
                0,
                serde_json::json!([{"id": id(&token(4)), "change": "transferred"}]),
            ),
        ),
    ];
    for (prefix, collection, hash, context) in expected {
        let base = format!("/{prefix}/0x{}", hex::encode(&collection));
        for (route, key) in [("activity-feed", "txHash"), ("transactions", "hash")] {
            let (status, page) = get_json(&app, &format!("{base}/{route}")).await;
            assert_eq!(status, StatusCode::OK, "{base}/{route}: {page}");
            assert_eq!(
                row_of(&page, key, &hash)["collectionContext"],
                context,
                "{base}/{route} 0x{}",
                hex::encode(hash)
            );
        }
    }
}
