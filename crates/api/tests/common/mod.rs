#![allow(dead_code, unused_imports)]

pub use axum::body::Body;
pub use axum::http::{Request, StatusCode};
pub use http_body_util::BodyExt;
pub use rocksdb::{ColumnFamilyDescriptor, Options, DB};
pub use std::sync::Arc;
pub use tower::ServiceExt;
pub use uuid::Uuid;
pub use wiremock::matchers::{body_partial_json, method};
pub use wiremock::{Mock, MockServer, ResponseTemplate};

pub use ckbadger_api::cache::{CacheBackend, InMemoryCache};
pub use ckbadger_api::consensus::{ConsensusCell, ConsensusParams};
pub use ckbadger_api::cycles::CyclesClient;
pub use ckbadger_api::routes::api_routes;
pub use ckbadger_api::utils::address::compute_script_hash;
pub use ckbadger_api::ws::WsManager;
pub use ckbadger_api::{
    create_router, dispatch_initial_warmup, AppConfig, AppState, CleanupPathGuard,
};
pub use ckbadger_common::{BackgroundTaskKind, BackgroundTaskState};
pub use ckbadger_indexer::db::{BatchWriter, EntityStatsOverlay};
pub use ckbadger_indexer::label_import::run_label_import_bundled;
pub use ckbadger_indexer::sync::types::{EntityDailyChanges, EntityDateKey, TokenDailyChanges};
pub use ckbadger_store::batch::StoreBatch;
pub use ckbadger_store::types::{
    AddrTxValue, AssetAction, CachedBlockHeader, ClusterAggregate, ClusterDailyDelta,
    CompositionTier, DailyBlockStats, DailyStats, DaoDailySnapshot, DaoDepositCacheEntry,
    DeepForkInfo, DobDecodedEntry, DobDecodedTrait, EpochStats, HourlyStats,
    IdentityCollectionAggregate, IdentityEntry, IdentityExtra, IdentityStandard, LiveCellInfo,
    MinerStats, MnftCollectionAggregate, MnftDailyDelta, ObjectCollectionActivityEntry,
    ObjectEntry, ObjectExtra, ObjectStandard, ProtocolAction, ReorgEvent, ScriptDailyDelta,
    ScriptFamilyInfo, ScriptInfo, ScriptReferenceInfo, ScriptVersionInfo, SporeDailyDelta,
    SporeMediaProfile, TokenDailyDelta, TokenInfo, TxActions, TxIndexEntry, TypeCallEntry,
};
pub use ckbadger_store::CkbadgerStore;

/// The `result` object of a mainnet `get_consensus` response (fixture shared
/// with the `consensus` unit tests).
pub fn mainnet_get_consensus_result() -> serde_json::Value {
    serde_json::from_str(include_str!("../fixtures/mainnet_get_consensus.json"))
        .expect("mainnet get_consensus fixture is valid JSON")
}

/// Mainnet consensus parameters, parsed by the production parser from the
/// fixture. Test configs hand them to the API up front — test wiring, so no
/// test depends on a live node; production reads them from `get_consensus`.
pub fn mainnet_consensus() -> ConsensusParams {
    ConsensusParams::from_get_consensus(&mainnet_get_consensus_result())
        .expect("mainnet get_consensus fixture parses")
}

/// The node's `get_consensus`, answering with `result`.
pub async fn mount_consensus_rpc(server: &MockServer, result: serde_json::Value) {
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({ "method": "get_consensus" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": result
        })))
        .mount(server)
        .await;
}

/// A `live_code_cells_by_type` value for a code cell under a type script that
/// is not Type ID, held by a secp256k1 one-key lock (args 0x01 x 20).
pub fn generic_code_cell_row(binary: &[u8]) -> ckbadger_store::LiveCodeCellValue {
    ckbadger_store::LiveCodeCellValue {
        binary: binary.try_into().expect("a fixture binary is 32 bytes"),
        native_type_id: false,
        lock: ckbadger_store::CodeCellLock {
            code_hash: [
                0x9b, 0xd7, 0xe0, 0x6f, 0x3e, 0xcf, 0x4b, 0xe0, 0xf2, 0xfc, 0xd2, 0x18, 0x8b, 0x23,
                0xf1, 0xb9, 0xfc, 0xc8, 0x8e, 0x5d, 0x4b, 0x65, 0xa8, 0x63, 0x7b, 0x17, 0x72, 0x3b,
                0xbd, 0xa3, 0xcc, 0xe8,
            ],
            hash_type: 1,
            args: vec![0x01; 20],
        },
    }
}

/// A `live_code_cells_by_type` value as the indexer writes it for a live code
/// cell: its binary, whether its type script is Type ID, its lock.
pub fn code_cell_row(
    binary: &[u8],
    native_type_id: bool,
    lock_code_hash: &[u8],
    lock_hash_type: u8,
    lock_args: &[u8],
) -> ckbadger_store::LiveCodeCellValue {
    ckbadger_store::LiveCodeCellValue {
        binary: binary.try_into().expect("a fixture binary is 32 bytes"),
        native_type_id,
        lock: ckbadger_store::CodeCellLock {
            code_hash: lock_code_hash
                .try_into()
                .expect("a fixture lock code hash is 32 bytes"),
            hash_type: lock_hash_type,
            args: lock_args.to_vec(),
        },
    }
}

/// A code cell's `cell_by_data_hash` value as the indexer writes it: the
/// creating transaction's index in its block and the block's timestamp.
pub fn code_cell_place(tx_index: u32, timestamp_ms: i64) -> ckbadger_store::CodeCellPlace {
    ckbadger_store::CodeCellPlace {
        tx_index,
        timestamp_ms: timestamp_ms
            .try_into()
            .expect("a fixture time is not negative"),
    }
}

pub fn test_store() -> Arc<CkbadgerStore> {
    Arc::new(CkbadgerStore::open_test_unified_temp().unwrap())
}

/// Seed a synced-chain genesis economic baseline into a domain store.
///
/// The indexer always derives this at block 0. Read-only handlers that report
/// genesis-derived economics (circulating supply, and the genesis burn-cell
/// tagging in the cell/tx builders) fail-fast if it is absent, so any test
/// whose endpoint touches those paths must seed it first. Values mirror mainnet
/// genesis: 33.6B issued, 8.4B burnt, 6/10 occupied ratio == 504e15 shannons.
pub fn seed_genesis_baseline(store: &Arc<CkbadgerStore>) {
    store
        .set_genesis_baseline(&ckbadger_store::GenesisBaseline {
            total_issuance: 3_360_000_000_000_000_000,
            burnt: 840_000_000_000_000_000,
            virtual_occupied: 504_000_000_000_000_000,
        })
        .unwrap();
}

/// Seed a complete canonical prefix through the indexed tip `number` at
/// 12:00 UTC+8 on `utc8_date`, with one-second intervals. Chain-time boundary
/// searches require every header from genesis; a sparse recent-window fixture
/// was never a valid persisted chain.
pub fn seed_tip_block_on_utc8_day(store: &CkbadgerStore, number: i64, utc8_date: &str) {
    let utc8 = chrono::FixedOffset::east_opt(ckbadger_common::CKB_UTC8_OFFSET).unwrap();
    let timestamp = chrono::NaiveDate::parse_from_str(utc8_date, "%Y-%m-%d")
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap()
        .and_local_timezone(utc8)
        .single()
        .unwrap()
        .timestamp_millis();
    let blocks: Vec<(i64, i64)> = (0..=number)
        .map(|n| (n, timestamp - (number - n) * 1_000))
        .collect();
    seed_block_headers_at(store, &blocks);
}

/// Seed explicit block headers `(number, raw timestamp_ms)` and calculate each
/// header's monotone chain time from the immediately preceding canonical row.
pub fn seed_block_headers_at(store: &CkbadgerStore, blocks: &[(i64, i64)]) {
    let mut sorted = blocks.to_vec();
    sorted.sort_by_key(|&(number, _)| number);
    let mut previous_chain_time_ms = sorted.first().and_then(|&(number, _)| {
        number
            .checked_sub(1)
            .filter(|previous| *previous >= 0)
            .and_then(|previous| {
                store
                    .get_block_header(previous)
                    .expect("read fixture predecessor")
                    .map(|header| header.chain_time_ms)
            })
    });
    // Each header in its block's journaled scope, as the live writer
    // commits it, so a test can roll the blocks back.
    ckbadger_store::commit_journaled(store, |batch| {
        for (number, timestamp) in sorted {
            let chain_time_ms =
                previous_chain_time_ms.map_or(timestamp, |prior| prior.max(timestamp));
            previous_chain_time_ms = Some(chain_time_ms);
            batch.at(number).put_block_header(
                number,
                &CachedBlockHeader {
                    hash: vec![(number % 251) as u8; 32],
                    timestamp,
                    epoch_number: 1,
                    epoch_index: 0,
                    epoch_length: 1800,
                    dao: vec![0; 32],
                    transactions_count: 1,
                    uncles_count: 0,
                    proposals_count: 0,
                    compact_target: 0x1a08a97e,
                    miner_lock_hash: None,
                    cycles: None,
                    chain_time_ms,
                },
            );
        }
    })
    .unwrap();
}

/// Milliseconds of an RFC 3339 instant (`2026-10-23T15:59:58Z`).
pub fn utc_ms(rfc3339: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(rfc3339)
        .unwrap()
        .timestamp_millis()
}

/// Sparse cumulative histories with testnet's genesis gap and a second gap
/// immediately before the incomplete tip day. Both chart value columns change
/// on May 22; the tip values must never appear in complete-day charts.
pub fn seed_sparse_daily_chart_history(store: &Arc<CkbadgerStore>) {
    seed_genesis_baseline(store);
    let burnt = store.get_genesis_baseline().unwrap().unwrap().burnt;
    seed_block_headers_at(
        store,
        &[
            (0, 1_589_276_230_000),
            (1, 1_590_137_711_584),
            (2, utc_ms("2020-05-25T04:00:00Z")),
        ],
    );
    for (date, knowledge, deposited, depositors) in [
        ("2020-05-12", 100_00000001, 123_00000001, 7),
        ("2020-05-22", 110_00000002, 120_00000002, 8),
        ("2020-05-25", 999_00000000, 999_00000000, 9),
    ] {
        let date_key = date.replace('-', "");
        store
            .put_daily_stats(
                &date_key,
                &DailyStats {
                    blocks_count: 1,
                    knowledge_size: Some(knowledge),
                    ..Default::default()
                },
            )
            .unwrap();
        let snapshot = DaoDailySnapshot {
            date: date.to_string(),
            total_deposited: deposited,
            depositors_count: depositors,
            new_deposits: 0,
            withdrawals: 0,
            compensation: 0,
            cumulative_deposit_amount: deposited,
            total_issuance: burnt + 1000_00000000,
            secondary_pool: 0,
            occupied_capacity: knowledge,
            cum_miner_secondary: 0,
            cum_dao_compensation: 0,
            cum_treasury: 0,
            unclaimed_compensation: 0,
            frozen_phase1_compensation: 0,
            cumulative_depositors: depositors,
            daily_depositor_addresses: 0,
            // the DAO cells' capacity, as the indexer's reducer writes it on every day
            // (lane exactness, part B1: the Supply chart reads it; a day's deposits that left were withdrawn)
            protocol_deposited: Some(deposited),
        };
        let key = ckbadger_store::keys::encode_stats_key(
            ckbadger_store::keys::STATS_PREFIX_DAO_DAILY_SNAPSHOT,
            date_key.as_bytes(),
        );
        store
            .put_cf(
                store.cf_stats_dao(),
                &key,
                &bincode::serialize(&snapshot).unwrap(),
            )
            .unwrap();
    }
}

pub fn test_append_only_store() -> Arc<CkbadgerStore> {
    Arc::new(CkbadgerStore::open_test_unified_temp().unwrap())
}

pub fn split_test_stores() -> (Arc<CkbadgerStore>, Arc<CkbadgerStore>) {
    let store = test_store();
    (store.clone(), store)
}

pub struct TestCkbDb {
    path: String,
    cleanup: Arc<CleanupPathGuard>,
}

pub fn test_ckb_db_path() -> TestCkbDb {
    let db_path = std::env::temp_dir().join(format!("ckbadger-api-test-ckb-db-{}", Uuid::new_v4()));
    let mut db_opts = Options::default();
    db_opts.create_if_missing(true);
    db_opts.create_missing_column_families(true);
    let cf_descriptors: Vec<ColumnFamilyDescriptor> = (0..=18)
        .map(|index| ColumnFamilyDescriptor::new(index.to_string(), Options::default()))
        .collect();
    let _db = DB::open_cf_descriptors(&db_opts, &db_path, cf_descriptors).unwrap();
    TestCkbDb {
        path: db_path.to_string_lossy().to_string(),
        cleanup: Arc::new(CleanupPathGuard::new(db_path)),
    }
}

pub fn test_config_with_append_only(
    store: Arc<CkbadgerStore>,
    append_only_store: Arc<CkbadgerStore>,
) -> AppConfig {
    let ckb_db = test_ckb_db_path();
    test_config_with_ckb_db_path(store, append_only_store, ckb_db.path, Some(ckb_db.cleanup))
}

/// A config over `store` as a synced indexer leaves it: every background
/// derivation (`ckbadger_indexer::derive`) is derived from the rows the test
/// seeded. Every `test_config*` builder derives; [`test_config_underived`]
/// is a store the indexer has not derived yet (endpoints that read a derived
/// aggregate answer 503).
pub fn test_config_with_ckb_db_path(
    store: Arc<CkbadgerStore>,
    append_only_store: Arc<CkbadgerStore>,
    ckb_db_path: String,
    ckb_db_cleanup: Option<Arc<CleanupPathGuard>>,
) -> AppConfig {
    if !store.is_secondary() {
        derive_like_the_indexer(&store);
    }
    underived_config(store, append_only_store, ckb_db_path, ckb_db_cleanup)
}

/// Derive `store` from scratch as the indexer does. A derivation that hits an
/// invariant violation stops the indexer (fail fast); what it leaves behind is
/// the aggregate's `Failed` marker, which is what the API then serves — so the
/// error must have recorded one.
pub fn derive_like_the_indexer(store: &CkbadgerStore) {
    use ckbadger_store::derive_ops::{
        DeriveState, BIT_CELL_BY_ACCOUNT, DAO_LIVE_AGG, OBJECT_COLLECTION_ACTIVITY_COUNT,
    };
    if let Err(error) = ckbadger_indexer::derive::rederive_to_completion(store) {
        let failed = [
            DAO_LIVE_AGG,
            OBJECT_COLLECTION_ACTIVITY_COUNT,
            BIT_CELL_BY_ACCOUNT,
        ]
        .iter()
        .any(|id| {
            matches!(
                store
                    .get_derive_meta(id.name)
                    .unwrap()
                    .map(|meta| meta.state),
                Some(DeriveState::Failed { .. })
            )
        });
        assert!(
            failed,
            "derivation failed without a Failed marker: {error:#}"
        );
    }
}

fn underived_config(
    store: Arc<CkbadgerStore>,
    append_only_store: Arc<CkbadgerStore>,
    ckb_db_path: String,
    ckb_db_cleanup: Option<Arc<CleanupPathGuard>>,
) -> AppConfig {
    AppConfig {
        append_only_store,
        store,
        network_store: Arc::new(arc_swap::ArcSwapOption::from(None)),
        crawler_enabled: false,
        ckb_rpc_url: "http://localhost:8114".to_string(),
        ckb_network: "mainnet".to_string(),
        metadata_path: None,
        consensus: Some(mainnet_consensus()),
        rate_limit_per_second: Some(1000),
        rate_limit_burst: Some(2000),
        slow_request_threshold_ms: 100,
        start_background_tasks: false,
        ckb_db_path,
        ckb_db_cleanup,
        dob_decode_dir: std::path::PathBuf::from("/tmp/ckbadger-test-media"),
        cycles_request_dir: None,
        // Tests drive the mirror explicitly (install a snapshot, or run one
        // refresh against wiremock); no background loop polls a node.
        pool_mirror_enabled: true,
        pool_poll_interval_ms: std::num::NonZeroU64::new(1000).unwrap(),
        pool_max_tracked_txs: std::num::NonZeroUsize::new(50_000).unwrap(),
        secondary_catch_up: None,
    }
}

/// A derived store's config (see [`test_config_with_ckb_db_path`]).
pub fn test_config(store: Arc<CkbadgerStore>) -> AppConfig {
    test_config_with_append_only(store.clone(), store)
}

/// A config over `store` before the indexer has derived its aggregates.
pub fn test_config_underived(store: Arc<CkbadgerStore>) -> AppConfig {
    let ckb_db = test_ckb_db_path();
    underived_config(store.clone(), store, ckb_db.path, Some(ckb_db.cleanup))
}

/// Build an [`AppConfig`] wired with a seeded network store (for `/network` endpoint tests).
pub fn test_config_with_network(
    store: Arc<CkbadgerStore>,
    network_store: Arc<CkbadgerStore>,
    crawler_enabled: bool,
) -> AppConfig {
    AppConfig {
        network_store: Arc::new(arc_swap::ArcSwapOption::from(Some(network_store))),
        crawler_enabled,
        ..test_config(store)
    }
}

pub fn test_app_state(config: AppConfig) -> Arc<AppState> {
    let script_roles = ckbadger_indexer::label_import::effective_script_roles(
        config.metadata_path.as_deref(),
        &config.ckb_network,
    )
    .unwrap();
    let pool_labels = Arc::new(
        ckbadger_indexer::pool_labels::PoolLabels::effective(
            config.metadata_path.as_deref(),
            &config.ckb_network,
        )
        .unwrap(),
    );
    let state = Arc::new(AppState {
        store: config.store,
        append_only_store: config.append_only_store,
        network_store: config.network_store,
        crawler_enabled: config.crawler_enabled,
        ws_manager: Arc::new(WsManager::new()),
        cache: CacheBackend::new(),
        node_rpc: ckbadger_api::utils::NodeRpc::new(config.ckb_rpc_url),
        ckb_network: config.ckb_network,
        script_roles,
        pool_labels,
        consensus: Arc::new(match config.consensus {
            Some(params) => ConsensusCell::preloaded(params),
            None => ConsensusCell::new(),
        }),
        cycles_client: CyclesClient::disabled(),
        ckb_store: None,
        ckb_db_cleanup: config.ckb_db_cleanup,
        mem_cache: InMemoryCache::new(),
        pipeline_pays: Arc::new(ckbadger_api::routes::PipelinePaysCache::new()),
        proposal_zones: Arc::new(ckbadger_api::routes::ProposalZoneCache::new()),
        pipeline_commitments: Arc::new(ckbadger_api::routes::PipelineCommitmentsCache::new()),
        activity_window: Default::default(),
        asset_cache_warmup_error: Arc::new(std::sync::RwLock::new(None)),
        background_tasks: Arc::new(std::sync::RwLock::new(Default::default())),
        dob_decode_dir: config.dob_decode_dir,
        spore_cache: Arc::new(arc_swap::ArcSwap::from_pointee(None)),
        token_cache: Arc::new(arc_swap::ArcSwap::from_pointee(None)),
        object_cache: Arc::new(arc_swap::ArcSwap::from_pointee(None)),
        pool_mirror: Arc::new(ckbadger_api::pool::PoolMirror::new(
            config.pool_mirror_enabled,
        )),
        pool_max_tracked_txs: config.pool_max_tracked_txs,
        dao_evidence: Arc::new(ckbadger_api::cache::TipMemo::new()),
        dao_capacity_memo: Arc::new(ckbadger_api::routes::DaoCapacityMemo::new()),
        fork_view: Arc::new(ckbadger_api::cache::TipMemo::new()),
        fiber_view: Arc::new(ckbadger_api::cache::TipMemo::new()),
        store_readiness: Arc::new(ckbadger_api::store_readiness::StoreReadiness::new()),
    });
    // The first catch-up production runs before it serves (on these primaries
    // a no-op advance), so routers over this state pass the readiness gate.
    state
        .store_readiness
        .run_round(&ckbadger_api::store_readiness::ProcessSecondaries::of(
            &state,
        ));
    state
        .store_readiness
        .check()
        .expect("test stores catch up on the first round");
    state
}

pub fn create_router_without_warmup(config: AppConfig) -> axum::Router {
    router_from_state(test_app_state(config))
}

/// Mount the route stack over a state the test still holds — so it can install
/// a tx-pool snapshot first — and warm the caches the way `create_router` does
/// for tests, so warmup-gated endpoints answer instead of returning 503.
pub async fn create_router_with_state(state: Arc<AppState>) -> axum::Router {
    dispatch_initial_warmup(state.clone(), false).await;
    router_from_state(state)
}

/// Mount the production route stack over a state the test still holds, so it
/// can install a tx-pool snapshot (or any other in-memory state) first.
pub fn router_from_state(state: Arc<AppState>) -> axum::Router {
    axum::Router::new()
        // Same store-readiness gate and read-view pin production mounts, so
        // integration tests exercise handlers behind both rather than a bare
        // router.
        .nest("/api/v1", ckbadger_api::api_v1_routes(&state))
        .layer(axum::middleware::from_fn(ckbadger_api::pin_read_view))
        .with_state(state)
}

/// A CKB-node-format RocksDB seeded with real blocks. Feed `path`/`cleanup` into
/// [`test_config_with_ckb_db_path`] so `create_router` opens it exactly the way
/// production does.
pub struct TestCkbChain {
    pub path: String,
    pub cleanup: Arc<CleanupPathGuard>,
}

/// Write `blocks` into a throwaway RocksDB laid out exactly like a CKB node's own
/// database, so the production `CkbChainReader` can read them back.
///
/// Column families mirror `ckb-db-schema`: `0` = index (number <-> hash), `1` =
/// block header (`packed::HeaderView`), `2` = block body (`packed::TransactionView`
/// keyed by `block_hash || tx_index_be`), `3` = block uncles
/// (`packed::UncleBlockVecView`), `5` = transaction info (`packed::TransactionInfo`
/// keyed by tx hash — what `get_transaction` resolves through), `7` = block
/// proposal ids (`packed::ProposalShortIdVec`). Storing the *packed view* forms
/// (not the bare `Header`/`UncleBlock`/`Transaction`) is what the node does and
/// what the reader parses back — in particular the body's stored `hash` field is
/// the hash the reader hands out, so a fixture may fake it to a real mainnet tx
/// hash.
pub fn seed_ckb_chain(blocks: &[ckb_types::core::BlockView]) -> TestCkbChain {
    use ckb_types::prelude::*;

    let db_path =
        std::env::temp_dir().join(format!("ckbadger-api-test-ckb-chain-{}", Uuid::new_v4()));
    let mut db_opts = Options::default();
    db_opts.create_if_missing(true);
    db_opts.create_missing_column_families(true);
    let cf_descriptors: Vec<ColumnFamilyDescriptor> = (0..=18)
        .map(|index| ColumnFamilyDescriptor::new(index.to_string(), Options::default()))
        .collect();

    {
        let db = DB::open_cf_descriptors(&db_opts, &db_path, cf_descriptors).unwrap();
        let cf_index = db.cf_handle("0").unwrap();
        let cf_header = db.cf_handle("1").unwrap();
        let cf_body = db.cf_handle("2").unwrap();
        let cf_uncle = db.cf_handle("3").unwrap();
        let cf_tx_info = db.cf_handle("5").unwrap();
        let cf_proposals = db.cf_handle("7").unwrap();
        for block in blocks {
            let hash: [u8; 32] = block.hash().unpack();
            let number = block.number();
            db.put_cf(&cf_index, number.to_le_bytes(), hash).unwrap();
            db.put_cf(&cf_index, hash, number.to_le_bytes()).unwrap();
            db.put_cf(&cf_header, hash, block.header().pack().as_slice())
                .unwrap();
            db.put_cf(&cf_uncle, hash, block.uncles().pack().as_slice())
                .unwrap();
            db.put_cf(&cf_proposals, hash, block.data().proposals().as_slice())
                .unwrap();
            for (index, tx) in block.transactions().iter().enumerate() {
                let mut key = Vec::with_capacity(36);
                key.extend_from_slice(&hash);
                key.extend_from_slice(&(index as u32).to_be_bytes());
                db.put_cf(&cf_body, key, tx.pack().as_slice()).unwrap();

                // `packed::TransactionInfo` is a 52-byte molecule struct laid
                // out as raw concatenation: block_number (u64 LE) + block_epoch
                // (u64 LE) + TransactionKey (block_hash 32 + index u32 BE) —
                // exactly what `get_transaction_with_block_number` parses back.
                let mut info = Vec::with_capacity(52);
                info.extend_from_slice(&number.to_le_bytes());
                info.extend_from_slice(&block.epoch().full_value().to_le_bytes());
                info.extend_from_slice(&hash);
                info.extend_from_slice(&(index as u32).to_be_bytes());
                let tx_hash: [u8; 32] = tx.hash().unpack();
                db.put_cf(&cf_tx_info, tx_hash, info).unwrap();
            }
        }
        // The reader attaches as a secondary instance, so everything must be in SST
        // files before it opens.
        for cf in [
            &cf_index,
            &cf_header,
            &cf_body,
            &cf_uncle,
            &cf_tx_info,
            &cf_proposals,
        ] {
            db.flush_cf(cf).unwrap();
        }
    }

    TestCkbChain {
        path: db_path.to_string_lossy().to_string(),
        cleanup: Arc::new(CleanupPathGuard::new(db_path)),
    }
}

/// Issue a GET against the router and parse the JSON body.
/// `path` is relative to the `/api/v1` mount (e.g. `/network/summary`).
/// Mirrors the inline `oneshot` + `to_bytes` + `from_slice` idiom used across `api_*.rs`.
pub async fn get_json(app: &axum::Router, path: &str) -> (StatusCode, serde_json::Value) {
    let request = Request::builder()
        .uri(format!("/api/v1{path}"))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    (status, json)
}

/// Every event `ckbadger_api` logs on this thread while the capture lives, as
/// the API's plain-text log lines (no ANSI), every level.
///
/// `#[tokio::test]` runs the router, its layers and every spawned request task
/// on the test's own thread, so the HTTP request log lands here; events
/// emitted on `spawn_blocking` threads do not.
///
/// One process-wide subscriber (installed by the first capture) formats every
/// `ckbadger_api` event and hands it to the emitting thread's capture, if any.
/// A per-thread default subscriber is not enough: a callsite another test's
/// thread registered first, under no subscriber, stays disabled for it.
pub struct LogCapture {
    buffer: Arc<std::sync::Mutex<Vec<u8>>>,
}

thread_local! {
    static THREAD_LOG_CAPTURE: std::cell::RefCell<Option<Arc<std::sync::Mutex<Vec<u8>>>>> =
        const { std::cell::RefCell::new(None) };
}

static LOG_CAPTURE_SUBSCRIBER: std::sync::Once = std::sync::Once::new();

/// Writes a formatted event to the emitting thread's capture; drops it on a
/// thread that captures nothing.
struct ThreadLogCaptureWriter;

impl std::io::Write for ThreadLogCaptureWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        THREAD_LOG_CAPTURE.with(|capture| {
            if let Some(buffer) = capture.borrow().as_ref() {
                buffer
                    .lock()
                    .expect("log capture poisoned")
                    .extend_from_slice(bytes);
            }
        });
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl LogCapture {
    pub fn start() -> Self {
        LOG_CAPTURE_SUBSCRIBER.call_once(|| {
            let subscriber = tracing_subscriber::fmt()
                .with_env_filter(tracing_subscriber::EnvFilter::new("ckbadger_api=trace"))
                .with_ansi(false)
                .with_writer(|| ThreadLogCaptureWriter)
                .finish();
            tracing::subscriber::set_global_default(subscriber)
                .expect("LogCapture installs the only global subscriber of an API test binary");
        });
        let buffer = Arc::new(std::sync::Mutex::new(Vec::new()));
        THREAD_LOG_CAPTURE.with(|capture| {
            let previous = capture.borrow_mut().replace(buffer.clone());
            assert!(previous.is_none(), "one LogCapture per thread at a time");
        });
        Self { buffer }
    }

    /// The captured lines containing every one of `needles`.
    pub fn lines_with(&self, needles: &[&str]) -> Vec<String> {
        let bytes = self.buffer.lock().expect("log capture poisoned");
        String::from_utf8_lossy(&bytes)
            .lines()
            .filter(|line| needles.iter().all(|needle| line.contains(needle)))
            .map(str::to_string)
            .collect()
    }

    /// The `name=<integer>` field of `line`.
    pub fn field(line: &str, name: &str) -> u64 {
        let key = format!(" {name}=");
        let start = line
            .find(&key)
            .unwrap_or_else(|| panic!("no {name} field in log line: {line}"))
            + key.len();
        line[start..]
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .and_then(|digits| digits.parse().ok())
            .unwrap_or_else(|| panic!("{name} is not an integer in log line: {line}"))
    }
}

impl Drop for LogCapture {
    fn drop(&mut self) {
        THREAD_LOG_CAPTURE.with(|capture| capture.borrow_mut().take());
    }
}

pub fn compute_blake2b_data_hash(data: &[u8]) -> Vec<u8> {
    let mut hasher = ckb_hash::new_blake2b();
    hasher.update(data);
    let mut hash = [0u8; 32];
    hasher.finalize(&mut hash);
    hash.to_vec()
}

pub fn pending_tx_hash_hex() -> String {
    format!("0x{}", "ab".repeat(32))
}

pub fn pending_previous_output_hash_hex() -> String {
    format!("0x{}", "cd".repeat(32))
}

pub fn pending_tx_pool_timestamp_hex() -> &'static str {
    "0x18bcfe5687b"
}

pub fn pending_transaction_rpc_response(hash: &str, status: &str) -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "transaction": {
                "hash": hash,
                "version": "0x0",
                "cell_deps": [],
                "header_deps": [],
                "inputs": [
                    {
                        "previous_output": {
                            "tx_hash": pending_previous_output_hash_hex(),
                            "index": "0x0"
                        },
                        "since": "0x0"
                    }
                ],
                "outputs": [
                    {
                        "capacity": "0x174876e800",
                        "lock": {
                            "code_hash": format!("0x{}", "11".repeat(32)),
                            "hash_type": "type",
                            "args": format!("0x{}", "22".repeat(20))
                        },
                        "type": null
                    }
                ],
                "outputs_data": ["0x"],
                "witnesses": ["0x5500000010000000550000004100000000000000"]
            },
            "cycles": "0x5208",
            "fee": "0x174",
            "time_added_to_pool": pending_tx_pool_timestamp_hex(),
            "min_replace_fee": "0x175",
            "tx_status": {
                "status": status,
                "block_hash": null,
                "block_number": null,
                "reason": null
            }
        }
    })
}

/// secp256k1-blake160, the standard lock used by pending-transaction fixtures.
pub const TEST_SECP_LOCK_CODE_HASH: &str =
    "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";

/// The default lock's code hash ([`TEST_SECP_LOCK_CODE_HASH`]) as bytes.
pub fn default_lock_code_hash() -> Vec<u8> {
    hex::decode(&TEST_SECP_LOCK_CODE_HASH[2..]).unwrap()
}

/// The bundled mainnet registry (label import, which names the default lock
/// by its pair: its code hash by `type`), and two locks on the default lock's
/// code hash with a secp-shaped 20-byte args: `by_type` is the default lock,
/// `by_data` the same code hash by `data`, another script (no cell's data
/// hashes to a type hash, so it runs no code the registry names). CKB names a
/// script by the pair (code hash, hash type).
pub fn seed_default_lock_by_type_and_by_data(
    store: &CkbadgerStore,
    by_type: &[u8],
    by_data: &[u8],
) {
    run_label_import_bundled(store, "mainnet").unwrap();
    let secp = default_lock_code_hash();
    observe_default_lock_deployment(store);
    let mut batch = StoreBatch::new(store);
    for (lock_hash, hash_type) in [(by_type, 1), (by_data, 0)] {
        batch.put_lock_script(
            lock_hash,
            &ckbadger_store::types::LockScriptEntry {
                code_hash: secp.clone(),
                hash_type,
                args: vec![lock_hash[0]; 20],
            },
        );
    }
    batch.commit().unwrap();
}

/// Lane rd/api-lock-names (T SHOULD-3): the three locks every naming route
/// must tell apart by their pair, with a secp-shaped 20-byte args. `by_type` is
/// the default lock ("Default Lock", the registry's reference); `by_data` is
/// its code hash by `data`, which runs no code (no name); `by_binary_data1` is
/// the default lock's binary by `data1`, which runs the default lock's code by
/// another reference than the registry's ("Default Lock", with "data1" beside
/// the name).
pub fn seed_default_lock_three_pairs(
    store: &CkbadgerStore,
    by_type: &[u8],
    by_data: &[u8],
    by_binary_data1: &[u8],
) {
    seed_default_lock_by_type_and_by_data(store, by_type, by_data);
    let mut batch = StoreBatch::new(store);
    batch.put_lock_script(
        by_binary_data1,
        &ckbadger_store::types::LockScriptEntry {
            code_hash: hex::decode(DEFAULT_LOCK_BINARY).unwrap(),
            hash_type: 2,
            args: vec![by_binary_data1[0]; 20],
        },
    );
    batch.commit().unwrap();
}

/// Lane rd/api-lock-names (T SHOULD-3): a family `name` whose one version, the
/// binary `binary`, the registry registers by its data hash (`data`), and the
/// indexer's binding of the Type ID hash `type_id` to that binary (it saw a
/// code cell of `binary` under that Type ID). The pair (`type_id`, type) runs
/// the family's code by another reference than the registry's: it is named
/// `name`, with "type" beside the name.
pub fn seed_family_run_by_its_type_id(
    store: &CkbadgerStore,
    binary: &[u8],
    type_id: &[u8],
    name: &str,
) {
    seed_script_label(store, binary, 0, name);
    store
        .put_script_reference_to_version_direct(1, type_id, binary)
        .unwrap();
}

/// A lock code hash the scripts registry does not name.
pub const UNREGISTERED_LOCK_CODE_HASH: [u8; 32] = [0x99; 32];

/// The default lock's binary (its genesis code cell's data hash), which the
/// bundled registry registers by the default lock's Type ID.
pub const DEFAULT_LOCK_BINARY: &str =
    "709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649";

/// What the indexer records when it sees the genesis secp256k1 code cell: the
/// default lock's Type ID bound to its binary. Without it a store holding the
/// bundled registry but no chain runs no code under that Type ID, and the
/// one naming rule (the code a pair runs: lane rd/api-lock-names) names none.
pub fn observe_default_lock_deployment(store: &CkbadgerStore) {
    store
        .put_script_reference_to_version_direct(
            1,
            &default_lock_code_hash(),
            &hex::decode(DEFAULT_LOCK_BINARY).unwrap(),
        )
        .unwrap();
}

/// What the indexer records when it sees every registered Type ID deployment's
/// code cell: each registered `type` reference bound to its registered binary
/// (a store with the bundled registry and no chain otherwise runs no code
/// under those Type IDs, and names none of them).
pub fn observe_registered_type_deployments(store: &CkbadgerStore) {
    for (binary, version) in store.list_script_versions().unwrap() {
        for (reference, hash_type) in &version.registered_references {
            if *hash_type == 1 {
                store
                    .put_script_reference_to_version_direct(1, reference, &binary)
                    .unwrap();
            }
        }
    }
}

/// Seed the scripts registry's family `name` registering the script
/// (`code_hash`, `hash_type`) as one of its references, as label import and
/// the indexer record it (lane rd/api-lock-names, the fix round's ruling: a
/// script is named by the code it runs): by `data*` the code hash is the
/// binary; by `type` a binary bound to that Type ID (the binding the indexer
/// records when it sees the code cell). The pair is named `name`; no other
/// hash type of the code hash is, unless it runs the same binary (the code
/// hash by another data hash type, which is named with its hash type beside).
pub fn seed_script_label(store: &CkbadgerStore, code_hash: &[u8], hash_type: u8, name: &str) {
    let binary: Vec<u8> = if hash_type == 1 {
        // a binary of its own per Type ID, never another pair's
        code_hash.iter().map(|byte| byte ^ 0xa5).collect()
    } else {
        code_hash.to_vec()
    };
    let existing = store.get_script_version(&binary).unwrap();
    // one family per seeded script (two scripts that share a name are two
    // families), the binary's own where it already has one
    let family_id = existing
        .as_ref()
        .and_then(|version| version.family_id.clone())
        .unwrap_or_else(|| format!("seeded-{}-{hash_type}", hex::encode(&code_hash[..8])));
    let mut family = store
        .get_script_family(&family_id)
        .unwrap()
        .unwrap_or_else(|| ckbadger_store::types::ScriptFamilyInfo {
            family_id: family_id.clone(),
            name: name.to_string(),
            ..Default::default()
        });
    let mut version = existing.unwrap_or_else(|| ckbadger_store::types::ScriptVersionInfo {
        version_hash: binary.clone(),
        name: Some(name.to_string()),
        family_id: Some(family_id.clone()),
        ..Default::default()
    });
    if !version
        .registered_references
        .contains(&(code_hash.to_vec(), hash_type))
    {
        version
            .registered_references
            .push((code_hash.to_vec(), hash_type));
        version.registered_references.sort();
        family.versions_count += 1;
    }
    store.put_script_version(&binary, &version).unwrap();
    store.put_script_family_direct(&family_id, &family).unwrap();
    store
        .put_script_version_by_family_direct(&family_id, &binary)
        .unwrap();
    if hash_type == 1 {
        store
            .put_script_reference_to_version_direct(1, code_hash, &binary)
            .unwrap();
    }
}

/// [`UNREGISTERED_LOCK_CODE_HASH`] as the API writes a code hash.
pub fn unregistered_lock_code_hash_hex() -> String {
    format!("0x{}", hex::encode(UNREGISTERED_LOCK_CODE_HASH))
}

/// 600 bytes of lock args: one byte past what the `bech32` crate's
/// 1,023-character code length lets a full address carry (599 bytes fill it
/// exactly: `ckb` + `1` + 1013 data characters + 6 checksum characters). Lock
/// args are unbounded on chain and RFC 0021 removes Bech32m's length limit, so
/// such a lock has an address like any other: [`LONG_ARGS_LOCK_ADDRESS`].
/// RE-PINNED (A1): this was `UNADDRESSABLE_LOCK_ARGS_LEN`, "a valid owner with
/// no address form".
pub const LONG_LOCK_ARGS_LEN: usize = 600;

/// The mainnet address of the lock [`seed_long_args_lock`] seeds
/// (secp256k1-blake160, `type`, args 0x77 × 600): 1,025 characters, from an
/// independent BIP-350 encoder with no length cap
/// (`lane-A-bip350-reference.py` of the 2026-11-12 review's lane A).
pub const LONG_ARGS_LOCK_ADDRESS: &str = "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqthwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwamhwacz8m2n7";

/// The mainnet address of secp256k1-blake160, `type`, args 0x11 × 600: 1,025
/// characters, from the same independent BIP-350 encoder with no length cap
/// (`lane-A-bip350-reference.py`), not from the encoder under test.
pub const SECP_ARGS_600_OF_11_ADDRESS: &str = "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg9zd4mt";

/// A full address (format 0x00) of 1,025 characters under the LEGACY Bech32
/// checksum (BIP-173), which RFC 0021 does not admit for the full format:
/// secp256k1-blake160, `type`, args byte `i` = `(7 i + 3) mod 256` for 600
/// bytes, from an independent encoder with no length cap
/// (`lane-H-bech32-legacy-vector.py` of the 2026-11-12 review).
pub const LONG_ARGS_LEGACY_BECH32: &str = "ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqgrpgg3s8ex956rksjf2pt4uetvwdagrzy0j6w6f2ajh8qv0nk4mn374u0clurq69qmyg5nqde7g4x9xknpdphhvlvy3wffng98466mes7268vdlehd7nasyzgszu0z2tpn8fq5sn6kt4jxkuneszrca9vu5w4trw9lcmxafklza8c00ls9psf35gfg9umr63zt2fvkqemww47g8z53nz06dtd5h0pvn5xhmmj7eul6qyyq79says4nyw2qga892hrrdfchslux3k2fhg4fkzmma3wv60dwr6807m7sgzcjryszwt3483p5552ctanx6arms2yep9u75kkt8wkper8adh0ya0e0jqq8pc23cge2xyur73jd23dky6tswalgtrynn2s63takhhzvh5keurn7aa0uqv9pzxqlyckngw6zf9g9whn9d3eh4qvg37tfmf9tk2uup37w6hww86h3lrlsvrg5rv3zjvph8ez5c566v95x7anasj9e9xdq57htt0xretga3hlxah60kqsfzqt3uffvxvayzjz02ewkg6mj0xqg0r54nj364vdchlrvm4xmut5lpal7q5xpxx3p9qhnv02yfdf9jcr8de6hequ2jxvflf4dkjau9jws6l0wtm8nlgqssrckr5jzkv3egpr5u42uvd48z7rls6xefxaz4xct00k9enfa4c0galm06pqtzgvjqfewx57yxjj3tp0kvmt50wpgnyyhn6j6eva6c8yvl4kaun4l97gqqu8p28pr9gcns06xf429kcnfwpmhapvvjwd2r290k67ufj7jm8sw0mh4lsps5ygcrunz6dpmgfy4q467v4k8x75p3z8ed8dy4wetnsx8em2aecl278u07psdzsdjy2fsxuly2nzntfsksmmk0kzghy5e5zn6adduc09drkxlumklf7czpygpw8399sen5s2gfat96eqa8gyfe";

/// Seed `lock_hash` as a secp256k1-blake160 lock, which the scripts registry
/// names "SECP256K1/blake160", whose args are [`LONG_LOCK_ARGS_LEN`] bytes: a
/// lock the chain accepts, whose address is [`LONG_ARGS_LOCK_ADDRESS`].
pub fn seed_long_args_lock(store: &CkbadgerStore, lock_hash: &[u8]) {
    let secp = hex::decode(&TEST_SECP_LOCK_CODE_HASH[2..]).unwrap();
    seed_script_label(store, &secp, 1, "SECP256K1/blake160");
    let mut batch = StoreBatch::new(store);
    batch.put_lock_script(
        lock_hash,
        &ckbadger_store::types::LockScriptEntry {
            code_hash: secp,
            hash_type: 1,
            args: vec![0x77; LONG_LOCK_ARGS_LEN],
        },
    );
    batch.commit().unwrap();
}

/// Seed `named` as a secp256k1-blake160 lock, which the scripts registry names
/// "SECP256K1/blake160", and `unnamed` as a lock of
/// [`UNREGISTERED_LOCK_CODE_HASH`], which the registry does not name (both
/// with a secp-shaped 20-byte args, so no kind can come from the args).
pub fn seed_named_and_unnamed_locks(store: &CkbadgerStore, named: &[u8], unnamed: &[u8]) {
    let secp = hex::decode(&TEST_SECP_LOCK_CODE_HASH[2..]).unwrap();
    seed_script_label(store, &secp, 1, "SECP256K1/blake160");
    let mut batch = StoreBatch::new(store);
    for (lock_hash, code_hash) in [
        (named, secp.as_slice()),
        (unnamed, UNREGISTERED_LOCK_CODE_HASH.as_slice()),
    ] {
        batch.put_lock_script(
            lock_hash,
            &ckbadger_store::types::LockScriptEntry {
                code_hash: code_hash.to_vec(),
                hash_type: 1,
                args: vec![lock_hash[0]; 20],
            },
        );
    }
    batch.commit().unwrap();
}

pub async fn mount_pending_transaction_rpc(server: &MockServer, hash: &str, status: &str) {
    mount_transaction_rpc(server, pending_transaction_rpc_response(hash, status)).await;
}

/// Serve `response` (a whole `get_transaction` JSON-RPC response) for exactly
/// the transaction it carries, so a test can script a transaction AND the
/// parents its inputs resolve through, each answered for its own hash.
pub async fn mount_transaction_rpc(server: &MockServer, response: serde_json::Value) {
    let hash = response["result"]["transaction"]["hash"]
        .as_str()
        .expect("get_transaction fixture carries its transaction hash")
        .to_string();
    Mock::given(method("POST"))
        .and(body_partial_json(serde_json::json!({
            "method": "get_transaction",
            "params": [hash]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(response))
        .mount(server)
        .await;
}

/// The node does not know this transaction: `{transaction: null, status: unknown}`.
pub async fn mount_transaction_unknown_to_node(server: &MockServer, hash: &str) {
    Mock::given(method("POST"))
        .and(body_partial_json(serde_json::json!({
            "method": "get_transaction",
            "params": [hash]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": {
                "transaction": null,
                "cycles": null,
                "fee": null,
                "time_added_to_pool": null,
                "min_replace_fee": null,
                "tx_status": {
                    "status": "unknown",
                    "block_hash": null,
                    "block_number": null,
                    "reason": null
                }
            }
        })))
        .mount(server)
        .await;
}

/// A whole `get_transaction` response for a transaction with these inputs
/// (`(previous tx hash, index)`), outputs and data, in `status`. A committed
/// one carries its block `(number, hash)` and, like a real node, no pool fee.
pub fn transaction_rpc_response(
    hash: &str,
    inputs: &[(&str, u32)],
    outputs: Vec<serde_json::Value>,
    outputs_data: Vec<String>,
    status: &str,
    block: Option<(u64, &str)>,
) -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "transaction": {
                "hash": hash,
                "version": "0x0",
                "cell_deps": [],
                "header_deps": [],
                "inputs": inputs
                    .iter()
                    .map(|(tx_hash, index)| serde_json::json!({
                        "previous_output": { "tx_hash": tx_hash, "index": format!("0x{index:x}") },
                        "since": "0x0"
                    }))
                    .collect::<Vec<_>>(),
                "outputs": outputs,
                "outputs_data": outputs_data,
                "witnesses": ["0x"]
            },
            "cycles": null,
            "fee": null,
            "time_added_to_pool": null,
            "min_replace_fee": null,
            "tx_status": {
                "status": status,
                "block_hash": block.map(|(_, hash)| hash),
                "block_number": block.map(|(number, _)| format!("0x{number:x}")),
                "reason": null
            }
        }
    })
}

/// The committed transaction that created the pending fixture's input
/// (`pending_previous_output_hash_hex():0`): one secp output owned by
/// `lock_args_hex`. The pending transaction spends it, so it is no longer live —
/// it resolves from this body, as it does against a real node.
pub fn funding_transaction_rpc_response(
    capacity_hex: &str,
    lock_args_hex: &str,
) -> serde_json::Value {
    let grandparent = format!("0x{}", "ee".repeat(32));
    transaction_rpc_response(
        &pending_previous_output_hash_hex(),
        &[(&grandparent, 0)],
        vec![serde_json::json!({
            "capacity": capacity_hex,
            "lock": {
                "code_hash": TEST_SECP_LOCK_CODE_HASH,
                "hash_type": "type",
                "args": lock_args_hex
            },
            "type": null
        })],
        vec!["0x".to_string()],
        "committed",
        Some((0x1000, &format!("0x{}", "cc".repeat(32)))),
    )
}

/// A header answering `get_header` (by hash) and `get_header_by_number`, whose
/// DAO field carries accumulated rate `ar` (bytes 8..16, little-endian).
pub async fn mount_header_rpc(server: &MockServer, number: u64, hash: &str, ar: u64) {
    let mut dao = [0u8; 32];
    dao[8..16].copy_from_slice(&ar.to_le_bytes());
    let header = serde_json::json!({
        "compact_target": "0x1e083126",
        "dao": format!("0x{}", hex::encode(dao)),
        "epoch": "0x0",
        "extra_hash": format!("0x{}", "00".repeat(32)),
        "hash": hash,
        "nonce": "0x0",
        "number": format!("0x{number:x}"),
        "parent_hash": format!("0x{}", "00".repeat(32)),
        "proposals_hash": format!("0x{}", "00".repeat(32)),
        "timestamp": "0x18bcfe5687b",
        "transactions_root": format!("0x{}", "00".repeat(32)),
        "version": "0x0"
    });
    for (rpc_method, param) in [
        ("get_header", serde_json::json!(hash)),
        (
            "get_header_by_number",
            serde_json::json!(format!("0x{number:x}")),
        ),
    ] {
        Mock::given(method("POST"))
            .and(body_partial_json(serde_json::json!({
                "method": rpc_method,
                "params": [param]
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "jsonrpc": "2.0",
                "id": 1,
                "result": header
            })))
            .mount(server)
            .await;
    }
}

/// A `get_block_economic_state.miner_reward`, shannons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MockMinerReward {
    pub primary: u64,
    pub secondary: u64,
    pub committed: u64,
    pub proposal: u64,
}

impl MockMinerReward {
    pub const fn total(&self) -> u64 {
        self.primary + self.secondary + self.committed + self.proposal
    }
}

/// The `miner_reward` every [`mount_block_economic_state_rpc`] answer carries,
/// at mainnet magnitudes: 532.72450532 CKB primary issuance, a 102.28311644 CKB
/// secondary share, and the miner/proposer split of one 2,057,612-shannon fee
/// (committed = fee − ⌊0.4 · fee⌋).
pub const MOCK_MINER_REWARD: MockMinerReward = MockMinerReward {
    primary: 53_272_450_532,
    secondary: 10_228_311_644,
    committed: 1_234_568,
    proposal: 89_012,
};

/// `primary + secondary + committed + proposal` of [`MOCK_MINER_REWARD`].
pub const BLOCK_ECONOMIC_STATE_REWARD_TOTAL: u64 = MOCK_MINER_REWARD.total();

/// The node's `get_block_economic_state`: each `(block_hash, finalized_at)`
/// pair answers for exactly that block hash (any other hash gets wiremock's
/// 404, which the API must treat as an error).
pub async fn mount_block_economic_state_rpc(server: &MockServer, pairs: &[(&str, &str)]) {
    mount_block_economic_state_rpc_with(
        server,
        pairs,
        MOCK_MINER_REWARD,
        std::time::Duration::ZERO,
    )
    .await;
}

/// [`mount_block_economic_state_rpc`], each answer sent after `delay`.
pub async fn mount_block_economic_state_rpc_delayed(
    server: &MockServer,
    pairs: &[(&str, &str)],
    delay: std::time::Duration,
) {
    mount_block_economic_state_rpc_with(server, pairs, MOCK_MINER_REWARD, delay).await;
}

/// [`mount_block_economic_state_rpc`] answering `reward` after `delay`.
pub async fn mount_block_economic_state_rpc_with(
    server: &MockServer,
    pairs: &[(&str, &str)],
    reward: MockMinerReward,
    delay: std::time::Duration,
) {
    for (block_hash, finalized_at) in pairs {
        Mock::given(method("POST"))
            .and(body_partial_json(serde_json::json!({
                "method": "get_block_economic_state",
                "params": [block_hash]
            })))
            .respond_with(block_economic_state_answer(finalized_at, reward).set_delay(delay))
            .mount(server)
            .await;
    }
}

/// The node's `get_block_economic_state` answer for a block finalized at
/// `finalized_at` whose miner got `reward`.
pub fn block_economic_state_answer(
    finalized_at: &str,
    reward: MockMinerReward,
) -> ResponseTemplate {
    let hex = |shannons: u64| format!("0x{shannons:x}");
    ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "finalized_at": finalized_at,
            // The whole secondary issuance; the miner gets a share.
            "issuance": {
                "primary": hex(reward.primary),
                "secondary": hex(reward.secondary * 3)
            },
            "miner_reward": {
                "primary": hex(reward.primary),
                "secondary": hex(reward.secondary),
                "committed": hex(reward.committed),
                "proposal": hex(reward.proposal)
            },
            "txs_fee": hex(2_057_612)
        }
    }))
}

/// The node's `get_block_economic_state` for blocks it has not finalized yet:
/// `result: null`, for any block hash.
pub async fn mount_block_economic_state_not_finalized(server: &MockServer) {
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({ "method": "get_block_economic_state" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": null
        })))
        .mount(server)
        .await;
}

/// One verbose `get_raw_tx_pool` entry, as the node reports it.
#[derive(Debug, Clone)]
pub struct PoolRpcTx {
    pub hash: String,
    /// The node's entry size (serialized size in block: molecule + 4).
    pub size: u64,
    pub fee: u64,
    pub cycles: u64,
    /// `timestamp`: when the node accepted it into its pool, ms.
    pub timestamp_ms: u64,
}

/// The node's tx pool at a tip: `tx_pool_info` plus verbose `get_raw_tx_pool`.
#[derive(Debug, Clone)]
pub struct PoolRpc {
    pub tip_number: u64,
    pub tip_hash: String,
    pub pending: Vec<PoolRpcTx>,
    pub proposed: Vec<PoolRpcTx>,
}

/// Mount `pool` as the node's `tx_pool_info` and verbose `get_raw_tx_pool`.
pub async fn mount_tx_pool_rpc_at(server: &MockServer, pool: &PoolRpc) {
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({ "method": "tx_pool_info" }),
        ))
        .respond_with(tx_pool_info_answer(pool))
        .mount(server)
        .await;

    let entries = |txs: &[PoolRpcTx]| -> serde_json::Map<String, serde_json::Value> {
        txs.iter()
            .map(|tx| {
                (
                    tx.hash.clone(),
                    serde_json::json!({
                        "cycles": format!("0x{:x}", tx.cycles),
                        "size": format!("0x{:x}", tx.size),
                        "fee": format!("0x{:x}", tx.fee),
                        "ancestors_count": "0x0",
                        "ancestors_size": format!("0x{:x}", tx.size),
                        "ancestors_cycles": format!("0x{:x}", tx.cycles),
                        "timestamp": format!("0x{:x}", tx.timestamp_ms)
                    }),
                )
            })
            .collect()
    };
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({ "method": "get_raw_tx_pool" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": { "pending": entries(&pool.pending), "proposed": entries(&pool.proposed) }
        })))
        .mount(server)
        .await;
}

/// The node's `tx_pool_info` answer for `pool`.
pub fn tx_pool_info_answer(pool: &PoolRpc) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "tip_hash": pool.tip_hash,
            "tip_number": format!("0x{:x}", pool.tip_number),
            "last_txs_updated_at": "0x1",
            "pending": format!("0x{:x}", pool.pending.len()),
            "proposed": format!("0x{:x}", pool.proposed.len()),
            "orphan": "0x0"
        }
    }))
}

/// The node's `tx_pool_info` and verbose `get_raw_tx_pool`, holding exactly
/// these pending transactions (`(tx_hash, time_added_to_pool_hex)`), at the
/// fixed tip `0x3e8` / `0x77…77`, each entry 500 bytes, fee 0x174, 0x5208
/// cycles.
pub async fn mount_tx_pool_rpc(server: &MockServer, pending: &[(&str, &str)]) {
    let pending = pending
        .iter()
        .map(|(hash, timestamp)| PoolRpcTx {
            hash: hash.to_string(),
            size: 0x1f4,
            fee: 0x174,
            cycles: 0x5208,
            timestamp_ms: u64::from_str_radix(timestamp.trim_start_matches("0x"), 16)
                .expect("fixture pool timestamp is hex"),
        })
        .collect();
    mount_tx_pool_rpc_at(
        server,
        &PoolRpc {
            tip_number: 0x3e8,
            tip_hash: format!("0x{}", "77".repeat(32)),
            pending,
            proposed: vec![],
        },
    )
    .await;
}

/// Run ONE tx-pool mirror round against the node at `rpc_url`, publishing into
/// `state`'s mirror exactly as the background loop would.
pub async fn refresh_pool_mirror_once(
    state: &Arc<AppState>,
    rpc_url: &str,
) -> ckbadger_api::pool::RefreshOutcome {
    let mut refresher = ckbadger_api::pool::PoolRefresher::new(
        Arc::new(ckbadger_api::pool::HttpPoolSource::new(
            ckbadger_api::utils::NodeRpc::new(rpc_url),
        )),
        state.store.clone(),
        state.pool_mirror.clone(),
        ckbadger_api::pool::PoolRefresherConfig {
            max_tracked_txs: std::num::NonZeroUsize::new(100).unwrap(),
            network: state.network(),
        },
    );
    refresher.refresh_once().await
}

/// Index `tx_hash` at its canonical position `(block, tx_idx)` (`tx_index` +
/// `tx_hash_map`, a minimal non-cellbase entry): what a row that points at
/// that position (a consumed cell's consumer, an activity) resolves to.
pub fn seed_tx_at(batch: &mut StoreBatch, tx_hash: &[u8], block: i64, tx_idx: i32) {
    batch.put_tx_hash_map(tx_hash, block, tx_idx);
    batch.put_tx_index(
        block,
        tx_idx,
        &TxIndexEntry {
            tx_hash: tx_hash.try_into().expect("32-byte tx hash"),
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

/// A minimal header of `block` with `hash` and raw / chain time `timestamp`:
/// what an `activities` row at that block completes its block hash from.
pub fn put_test_block_header(batch: &mut StoreBatch, block: i64, hash: &[u8], timestamp: i64) {
    batch.put_block_header(
        block,
        &CachedBlockHeader {
            hash: hash.to_vec(),
            timestamp,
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
            chain_time_ms: timestamp,
        },
    );
}

/// [`put_tx_actions_indexed`] for a store that may already hold the block's
/// header (a fixture's tip header, say): the header is written only when the
/// store has none for that block.
pub fn put_tx_actions_indexed_keeping_headers(
    store: &CkbadgerStore,
    batch: &mut StoreBatch,
    actions: &TxActions,
) {
    batch.put_tx_actions(actions);
    index_tx_of_actions(batch, actions);
    if store
        .get_block_header(actions.block_number)
        .unwrap()
        .is_none()
    {
        put_test_block_header(
            batch,
            actions.block_number,
            &actions.block_hash,
            actions.timestamp,
        );
    }
}

/// The channel row of every funding cell a committed Fiber action of
/// `actions` names (`channelOutpoint`): an open channel of that out point.
/// Re-sync round B, round 2 (R5): the API names a committed action's channel
/// from its row, and a committed funding cell without one is the store
/// contradicting itself, as the indexer never writes it.
pub fn put_fiber_channels_of_actions(batch: &mut StoreBatch, actions: &TxActions) {
    for action in &actions.protocol_actions {
        if action.protocol != "fiber" {
            continue;
        }
        let metadata = action.metadata_value().unwrap();
        let Some(encoded) = metadata["channelOutpoint"].as_str() else {
            continue;
        };
        let out_point = hex::decode(encoded.trim_start_matches("0x")).unwrap();
        let (tx_hash, index) = ckbadger_store::keys::decode_fiber_outpoint(&out_point);
        batch.put_fiber_channel(
            &ckbadger_store::keys::encode_fiber_channel_id(&tx_hash, index),
            &ckbadger_store::types::FiberChannel {
                funding_tx_hash: tx_hash.to_vec(),
                funding_output_index: index,
                state: ckbadger_store::types::FiberChannelState::Open,
                capacity: 500_00000000,
                udt_type_hash: None,
                udt_amount: None,
                open_block: actions.block_number,
                open_timestamp: actions.timestamp,
                close_tx_hash: None,
                close_block: None,
                close_timestamp: None,
                commitment_tx_hash: None,
                commitment_output_index: None,
                delay_epoch: None,
                settlement_tx_hash: None,
                settlement_block: None,
                settlement_timestamp: None,
                participants: vec![],
                funding_lock_args: vec![0x01; 20],
            },
        );
    }
}

/// The `tx_index` / `tx_hash_map` entry an `activities` row of `actions`
/// resolves to.
pub fn index_tx_of_actions(batch: &mut StoreBatch, actions: &TxActions) {
    batch.put_tx_hash_map(&actions.tx_hash, actions.block_number, actions.tx_index);
    batch.put_tx_index(
        actions.block_number,
        actions.tx_index,
        &TxIndexEntry {
            tx_hash: actions
                .tx_hash
                .as_slice()
                .try_into()
                .expect("32-byte tx hash"),
            is_cellbase: actions.is_cellbase,
            timestamp: actions.timestamp,
            inputs_count: 1,
            outputs_count: 1,
            fee: 0,
            tx_size: 1,
            cycles: None,
            semantic_tags: 0,
        },
    );
}

/// `actions` as the indexer leaves it: its `activities` row plus the
/// `tx_index` / `tx_hash_map` entry and the block header its position
/// resolves to (an `activities` row stores neither the hash, the timestamp nor
/// the block hash). For fixtures that seed no transaction or header of their
/// own at that position.
pub fn put_tx_actions_indexed(batch: &mut StoreBatch, actions: &TxActions) {
    batch.put_tx_actions(actions);
    index_tx_of_actions(batch, actions);
    put_test_block_header(
        batch,
        actions.block_number,
        &actions.block_hash,
        actions.timestamp,
    );
}

pub fn insert_committed_transaction(store: &Arc<CkbadgerStore>, tx_hash: &[u8]) {
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_block_header(
        321,
        &CachedBlockHeader {
            hash: vec![0x44; 32],
            timestamp: 1_700_000_123_456,
            epoch_number: 1,
            epoch_index: 0,
            epoch_length: 1000,
            dao: vec![0; 32],
            transactions_count: 1,
            uncles_count: 0,
            proposals_count: 0,
            compact_target: 0,
            miner_lock_hash: None,
            cycles: None,
            chain_time_ms: 1_700_000_123_456,
        },
    );
    batch.put_tx_hash_map(tx_hash, 321, 0);
    batch.put_tx_index(
        321,
        0,
        &TxIndexEntry {
            tx_hash: tx_hash
                .try_into()
                .expect("fixture transaction hash is 32 bytes"),
            is_cellbase: false,
            timestamp: 1_700_000_123_456,
            inputs_count: 1,
            outputs_count: 1,
            fee: 1234,
            tx_size: 222,
            cycles: Some(333),
            semantic_tags: 0,
        },
    );
    batch.commit().unwrap();
}

/// Create a TxActions with one participant for testing.
pub fn make_test_tx_actions(
    lock_hash: &[u8],
    tx_hash: &[u8],
    block_hash: &[u8],
    block_num: i64,
    tx_idx: i32,
    ckb_delta: i128,
    tags: u16,
) -> TxActions {
    use ckbadger_store::types::ParticipantDelta;
    TxActions {
        tx_hash: tx_hash.to_vec(),
        block_hash: block_hash.to_vec(),
        block_number: block_num,
        tx_index: tx_idx,
        timestamp: 1_700_000_000 + block_num,
        is_cellbase: false,
        protocol_actions: vec![],
        type_calls: vec![],
        lock_calls: vec![],
        recognized_type_codes: vec![],
        participants: vec![ParticipantDelta {
            id: ckbadger_store::types::ParticipantId::lock(lock_hash).unwrap(),
            ckb_delta,
            used_delta: 0,
            item_deltas: vec![],
            tags,
            roles: 0,
        }],
    }
}

/// A cell whose type script is `code` (hash type `type`) with `args`: the cell an item's own
/// record places (an object's creating output, an identity's cell in the item outpoint index).
pub fn typed_cell(code: [u8; 32], args: &[u8]) -> LiveCellInfo {
    LiveCellInfo {
        capacity: 200_00000000,
        lock_code_hash: [0x9b; 32],
        lock_hash_type: 1,
        lock_args: vec![0x01; 20],
        type_code_hash: Some(code),
        type_hash_type: Some(1),
        type_args: Some(args.to_vec()),
        data_size: 0,
        udt_amount: None,
        data_hash: None,
    }
}

/// An object's creating transaction: its location and index row at
/// `(block, tx_index)` and one output per id, each a `code` cell whose type args are the id.
pub fn seed_creating_tx(
    batch: &mut StoreBatch,
    block: i64,
    tx_index: i32,
    tx_hash: [u8; 32],
    code: [u8; 32],
    ids: &[&[u8]],
) {
    batch.put_tx_hash_map(&tx_hash, block, tx_index);
    batch.put_tx_index(
        block,
        tx_index,
        &TxIndexEntry {
            tx_hash,
            is_cellbase: false,
            timestamp: 1_700_000_000_000,
            inputs_count: 1,
            outputs_count: i16::try_from(ids.len()).unwrap(),
            fee: 0,
            tx_size: 100,
            cycles: None,
            semantic_tags: 0,
        },
    );
    for (index, id) in ids.iter().enumerate() {
        batch
            .put_cell_payload_by_outpoint(
                &tx_hash,
                i16::try_from(index).unwrap(),
                &typed_cell(code, id),
            )
            .unwrap();
    }
}

/// Seed one committed transaction for `lock_hash`: the block header, the tx
/// location/index, its `TxActions`, its `addr_txs` row and the address's
/// transaction counters — everything the address activity feed and
/// transaction list read.
#[allow(clippy::too_many_arguments)]
pub fn seed_committed_activity(
    store: &Arc<CkbadgerStore>,
    lock_hash: &[u8],
    tx_hash: &[u8],
    block_number: i64,
    tx_index: i32,
    ckb_delta: i128,
    tags: u16,
) {
    let block_hash = vec![0xba; 32];
    let timestamp = 1_700_000_000_000 + block_number;
    let mut batch = StoreBatch::new(store.as_ref());
    batch.put_tx_hash_map(tx_hash, block_number, tx_index);
    batch.put_tx_index(
        block_number,
        tx_index,
        &TxIndexEntry {
            tx_hash: tx_hash.try_into().expect("fixture tx hash is 32 bytes"),
            is_cellbase: false,
            timestamp,
            inputs_count: 1,
            outputs_count: 1,
            fee: 1_234,
            tx_size: 222,
            cycles: Some(333),
            semantic_tags: 0,
        },
    );
    batch.put_block_header(
        block_number,
        &CachedBlockHeader {
            hash: block_hash.clone(),
            timestamp,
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
            chain_time_ms: timestamp,
        },
    );
    let actions = make_test_tx_actions(
        lock_hash,
        tx_hash,
        &block_hash,
        block_number,
        tx_index,
        ckb_delta,
        tags,
    );
    batch.put_tx_actions(&actions);
    let capacity_change = i64::try_from(ckb_delta).expect("test ckb_delta fits i64");
    batch.put_addr_tx(
        lock_hash,
        block_number,
        tx_index,
        &AddrTxValue::new(capacity_change, false, true, tags),
    );
    batch.commit().unwrap();
    sync_address_tx_counters(store, lock_hash);
    store
        .update_sync_status(|status| {
            status.tip_block_number = status.tip_block_number.max(block_number);
        })
        .unwrap();
}

/// Write the `collection_activity_daily` rows the forward writers keep for
/// `collection_id`, from the collection activity rows a fixture seeded (object
/// and identity CFs alike): each row folded into the UTC+8 day of its block's
/// chain time by the store's own rule. Call it after committing the rows and
/// their headers, so the insights calendar agrees with them as after sync.
pub fn sync_collection_activity_daily(store: &CkbadgerStore, collection_id: &[u8]) {
    let prefix = ckbadger_store::keys::pad_id_32(collection_id);
    let mut daily = ckbadger_store::CollectionActivityDailyDeltas::new();
    for cf in [
        store.cf_object_collection_activities(),
        store.cf_identity_collection_activities(),
    ] {
        for item in store.prefix_iterator_cf(cf, &prefix) {
            let (key, value) = item.unwrap();
            let (_, block, _) =
                ckbadger_store::keys::decode_object_collection_activity_key(&key).unwrap();
            let actions = ckbadger_store::decode_stored_collection_activity(&value).unwrap();
            let header = store
                .get_block_header(block)
                .unwrap()
                .unwrap_or_else(|| panic!("fixture collection row of block {block} has no header"));
            daily
                .add_row(
                    collection_id,
                    ckbadger_store::keys::stats_day_yyyymmdd(header.chain_time_ms).unwrap(),
                    &actions,
                )
                .unwrap();
        }
    }
    let mut batch = StoreBatch::new(store);
    for ((collection, day), counts) in daily.iter() {
        batch.put_collection_activity_daily(collection, *day, counts);
    }
    batch.commit().unwrap();
}

/// Write the transaction counters the forward writers keep for `lock_hash`,
/// from the rows a fixture seeded: `AddressBalance.txs_count` = its `addr_txs`
/// rows, `cellbase_txs_count` = those whose `tx_index` entry is a cellbase, and
/// the prefix `AddrPrefixStats.txs_count` = its `addr_txs_by_prefix` rows. The
/// other balance fields are kept. Call it after committing the rows, so the
/// address activity `total` agrees with them exactly as it does after sync.
pub fn sync_address_tx_counters(store: &CkbadgerStore, lock_hash: &[u8]) {
    let (mut txs, mut cellbase_txs) = (0i64, 0i64);
    for item in store.prefix_iterator_cf(store.cf_addr_txs(), lock_hash) {
        let (key, _) = item.unwrap();
        if !key.starts_with(lock_hash) {
            break;
        }
        let (_, block, tx_idx) = ckbadger_store::keys::decode_addr_tx_key(&key).unwrap();
        txs += 1;
        let entry = store
            .get_tx_index(block, tx_idx)
            .unwrap()
            .unwrap_or_else(|| panic!("fixture addr_txs row {block}:{tx_idx} has no tx_index"));
        if entry.is_cellbase {
            cellbase_txs += 1;
        }
    }
    if txs > 0 {
        let mut balance = store
            .get_addr_balance(lock_hash)
            .unwrap()
            .unwrap_or_default();
        balance.txs_count = txs;
        balance.cellbase_txs_count = cellbase_txs;
        store.put_addr_balance_direct(lock_hash, &balance).unwrap();
    }
    let named = store
        .list_addr_txs_by_prefix_recent(&lock_hash[..20], 10_000, None)
        .unwrap()
        .len();
    if named > 0 {
        let mut batch = StoreBatch::new(store);
        batch.put_addr_prefix_stats(
            &lock_hash[..20],
            &ckbadger_store::types::AddrPrefixStats {
                txs_count: i64::try_from(named).unwrap(),
            },
        );
        batch.commit().unwrap();
    }
}

/// One mirrored pool transaction for this lock, interpreted and attributed.
///
/// Built through the same `AddrTxValue::new` constructor the indexer uses for
/// committed rows, so a fixture cannot assert a `txType` the production path
/// would not produce.
pub fn make_test_pool_record(
    tx_hash: &[u8],
    lock_hash: &[u8],
    ckb_delta: i128,
    time_added_to_pool_ms: u64,
    pool_status: ckbadger_api::pool::PoolStatus,
) -> ckbadger_api::pool::PoolTxRecord {
    make_test_pool_record_with(
        tx_hash,
        lock_hash,
        ckb_delta,
        time_added_to_pool_ms,
        pool_status,
        0,
        ckbadger_api::pool::Interpretation::Complete,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn make_test_pool_record_with(
    tx_hash: &[u8],
    lock_hash: &[u8],
    ckb_delta: i128,
    time_added_to_pool_ms: u64,
    pool_status: ckbadger_api::pool::PoolStatus,
    tags: u16,
    interpretation: ckbadger_api::pool::Interpretation,
) -> ckbadger_api::pool::PoolTxRecord {
    let actions = make_test_tx_actions(lock_hash, tx_hash, &[0u8; 32], 0, 0, ckb_delta, tags);
    let capacity_change = i64::try_from(ckb_delta).expect("test ckb_delta fits i64");
    ckbadger_api::pool::PoolTxRecord {
        tx_hash: <[u8; 32]>::try_from(tx_hash).expect("tx hash is 32 bytes"),
        pool_status,
        entry: ckbadger_api::pool::PoolEntryMeta {
            fee: 1_000,
            size: 500,
            cycles: 200_000,
            ancestors_count: 0,
            time_added_to_pool_ms,
        },
        outputs: vec![],
        input_locks: vec![],
        actions: Some(actions),
        participants: vec![ckbadger_api::pool::PoolParticipant {
            id: ckbadger_store::types::ParticipantId::lock(lock_hash)
                .expect("lock hash is 32 bytes"),
            addr_tx: AddrTxValue::new(
                capacity_change,
                capacity_change < 0,
                capacity_change > 0,
                tags,
            ),
        }],
        inputs_count: 1,
        outputs_count: 1,
        semantic_tags: 0,
        is_cellbase: false,
        interpretation,
        first_seen_ms: time_added_to_pool_ms as i64,
    }
}

/// A healthy published snapshot holding exactly these records.
pub fn healthy_pool_snapshot(
    records: Vec<ckbadger_api::pool::PoolTxRecord>,
) -> ckbadger_api::pool::PoolSnapshot {
    ckbadger_api::pool::PoolSnapshot::from_records(
        records.into_iter().map(Arc::new).collect(),
        ckbadger_api::pool::MirrorStatus {
            enabled: true,
            healthy: true,
            last_polled_at_ms: Some(1_700_000_000_000),
            ..Default::default()
        },
    )
}

/// A snapshot from a mirror that cannot reach the node.
pub fn unhealthy_pool_snapshot() -> ckbadger_api::pool::PoolSnapshot {
    ckbadger_api::pool::PoolSnapshot::from_records(
        vec![],
        ckbadger_api::pool::MirrorStatus {
            enabled: true,
            healthy: false,
            last_polled_at_ms: Some(1_700_000_000_000),
            last_error: Some("connection refused".to_string()),
            ..Default::default()
        },
    )
}

/// Create a participant delta for multi-participant TxActions.
#[allow(dead_code)]
pub fn make_test_participant(
    lock_byte: u8,
    ckb_delta: i128,
    tags: u16,
) -> ckbadger_store::types::ParticipantDelta {
    ckbadger_store::types::ParticipantDelta {
        id: ckbadger_store::types::ParticipantId::Lock([lock_byte; 32]),
        ckb_delta,
        used_delta: 0,
        item_deltas: vec![],
        tags,
        roles: 0,
    }
}

/// Seed a script family with two type-form member references resolving to one
/// version, mirroring the production rollup shape: family record + name index +
/// version (with family_id) + version-by-family index + reference->version
/// mappings + per-form reference counters + per-reference ScriptInfos.
///
/// `r_main` carries the family name as its ScriptInfo label; `r_alt` carries
/// `alt_label` (the USDI-style separately-labeled member). Usage sums:
/// r_main type 200/120, r_alt type 100/60, version and family 300/180.
pub fn seed_two_reference_script_family(
    store: &Arc<CkbadgerStore>,
    family_name: &str,
    family_id: &str,
    version_hash: &[u8],
    r_main: &[u8],
    r_alt: &[u8],
    alt_label: &str,
) {
    store
        .put_script_family_direct(
            family_id,
            &ScriptFamilyInfo {
                family_id: family_id.to_string(),
                name: family_name.to_string(),
                versions_count: 1,
                live_cells_count: 3,
                cells_count: 3,
                type_cells_count: 3,
                owned_capacity_sum: 300,
                owned_knowledge_sum: 180,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_family_name_direct(family_name, family_id)
        .unwrap();
    store
        .put_script_version(
            version_hash,
            &ScriptVersionInfo {
                version_hash: version_hash.to_vec(),
                name: Some(family_name.to_string()),
                family_id: Some(family_id.to_string()),
                type_cells_count: 3,
                type_live_cells_count: 3,
                type_capacity_sum: 300,
                type_owned_capacity_sum: 300,
                type_used_capacity_sum: 180,
                type_owned_knowledge_sum: 180,
                ..Default::default()
            },
        )
        .unwrap();
    store
        .put_script_version_by_family_direct(family_id, version_hash)
        .unwrap();

    for (reference_hash, label, cells, capacity, knowledge) in [
        (r_main, family_name, 2i64, 200i128, 120i128),
        (r_alt, alt_label, 1i64, 100i128, 60i128),
    ] {
        store
            .put_script_reference_to_version_direct(1, reference_hash, version_hash)
            .unwrap();
        store
            .put_script_reference_info_direct(
                1,
                reference_hash,
                &ScriptReferenceInfo {
                    reference_hash: reference_hash.to_vec(),
                    hash_type: 1,
                    type_cells_count: cells,
                    type_live_cells_count: cells,
                    type_capacity_sum: capacity,
                    type_owned_capacity_sum: capacity,
                    type_used_capacity_sum: knowledge,
                    type_owned_knowledge_sum: knowledge,
                    ..Default::default()
                },
            )
            .unwrap();
        // `label` (`alt_label` for the second reference) named the reference
        // in a store from before lane rd/api-lock-names; a version's pair has
        // no label row now: it is named by its family, the code it runs.
        let _ = label;
    }
}

/// Open a fresh seeded network store for API tests (a couple of nodes + a status + history).
pub fn test_network_store() -> std::sync::Arc<ckbadger_store::CkbadgerStore> {
    use ckbadger_store::network_keys::{Granularity, Metric};
    use ckbadger_store::{
        ActiveCandidateProbe, ActiveCandidateState, ActiveCrawl, AddressObservationHistogram,
        AddressProbeEvidence, AddressProbeResult, AdvertisementEvidence, CkbadgerStore,
        CompletedCandidateEvidence, CompletedCandidateOutcome, CompletedPeerOutcomes, CrawlAddress,
        CrawlCandidate, DiscoveryEvidence, HistoryPoint, LatestStatus, NodeRecord,
        StagedProbeOutcome,
    };
    let s = std::sync::Arc::new(CkbadgerStore::open_test_network_temp().unwrap());
    let mut node = NodeRecord {
        own_addrs: vec!["/ip4/1.2.3.4/tcp/8115".into()],
        client_version: "0.119.0".into(),
        flags: 0,
        protocols: vec!["/ckb/discovery".into()],
        first_seen: 100,
        last_seen: 200,
        last_reachable_at: 200,
        reachable: true,
        geo: Some(ckbadger_store::Geo {
            country: "US".into(),
            city: "NYC".into(),
            lat: Some(0.0),
            lon: Some(0.0),
        }),
        asn: Some(ckbadger_store::Asn {
            number: 65000,
            org: "Ex".into(),
        }),
        last_rtt_ms: Some(9),
        discovery: DiscoveryEvidence {
            valid_nodes_messages: 1,
            valid_response_messages: 1,
            normalized_advertised_addresses: 1,
            ..Default::default()
        },
        known_peers: vec![b"peerC".to_vec()],
    };
    let mut node_a = node.clone();
    node_a.first_seen = 200;
    node.reachable = false;
    node.client_version = "0.118.0".into();
    node.geo = None;
    let node_b = node.clone();
    // peerB represents a verification retained from an earlier round.
    s.put_node(b"peerB", &node).unwrap();
    let status = LatestStatus {
        round_id: 5,
        started: 100,
        finished: 200,
        peer_outcomes: CompletedPeerOutcomes {
            same_network_identified: 1,
            exhausted_with_retained_verification: 1,
            exhausted_without_retained_verification: 1,
            ..Default::default()
        },
        address_observations: AddressObservationHistogram {
            dial_request_failed: 2,
            same_network_identified: 1,
            ..Default::default()
        },
        discovery: DiscoveryEvidence {
            valid_nodes_messages: 1,
            valid_response_messages: 1,
            normalized_advertised_addresses: 1,
            ..Default::default()
        },
        new_verified_peers: 1,
        ..Default::default()
    };
    let durable_transition = |peer: &[u8], outcome: CompletedCandidateOutcome, result| {
        let address = format!("addr{}", String::from_utf8_lossy(peer));
        let observation = AddressProbeEvidence {
            address: address.clone(),
            round_id: 5,
            observed_at: 200,
            elapsed_ms: 9,
            result,
        };
        let active_state = match outcome {
            CompletedCandidateOutcome::SameNetworkIdentified => ActiveCandidateState::Succeeded,
            CompletedCandidateOutcome::Exhausted => ActiveCandidateState::Exhausted,
            CompletedCandidateOutcome::ForeignNetwork => ActiveCandidateState::ForeignNetwork,
        };
        let checkpoint = CrawlCandidate {
            addresses: vec![CrawlAddress {
                addr: address,
                first_advertised_at: 100,
                last_advertised_at: 200,
                last_verified_at: (outcome == CompletedCandidateOutcome::SameNetworkIdentified)
                    .then_some(200),
            }],
            first_discovered_at: 100,
            last_advertised_at: 200,
            active: Some(ActiveCandidateProbe {
                round_id: 5,
                state: active_state,
                observations: vec![observation.clone()],
                staged_success: (outcome == CompletedCandidateOutcome::SameNetworkIdentified)
                    .then_some(StagedProbeOutcome {
                        observed_at: 200,
                        client_version: "0.119.0".into(),
                        protocols: vec!["/ckb/discovery".into()],
                        own_addrs: vec!["/ip4/1.2.3.4/tcp/8115".into()],
                        rtt_ms: Some(9),
                        discovered_addrs: vec!["addrpeerC".into()],
                        discovery: DiscoveryEvidence {
                            valid_nodes_messages: 1,
                            valid_response_messages: 1,
                            normalized_advertised_addresses: 1,
                            ..Default::default()
                        },
                        flags: 0,
                    }),
                staged_advertisements: vec![],
            }),
            ..Default::default()
        };
        let completed = CrawlCandidate {
            active: None,
            last_completed: Some(CompletedCandidateEvidence {
                round_id: 5,
                outcome,
                observations: vec![observation],
                consecutive_exhausted_rounds: u64::from(
                    outcome == CompletedCandidateOutcome::Exhausted,
                ),
            }),
            ..checkpoint.clone()
        };
        (checkpoint, completed)
    };
    let mut transitions = vec![
        (
            b"peerA".to_vec(),
            durable_transition(
                b"peerA",
                CompletedCandidateOutcome::SameNetworkIdentified,
                AddressProbeResult::SameNetworkIdentified,
            ),
        ),
        (
            b"peerB".to_vec(),
            durable_transition(
                b"peerB",
                CompletedCandidateOutcome::Exhausted,
                AddressProbeResult::DialRequestFailed,
            ),
        ),
        (
            b"peerC".to_vec(),
            durable_transition(
                b"peerC",
                CompletedCandidateOutcome::Exhausted,
                AddressProbeResult::DialRequestFailed,
            ),
        ),
    ];
    let (_, (advertised_checkpoint, advertised_completed)) = transitions
        .iter_mut()
        .find(|(peer_id, _)| peer_id.as_slice() == b"peerC")
        .expect("peerC transition");
    let advertisement = AdvertisementEvidence {
        advertiser_peer_id: b"peerA".to_vec(),
        alias: "addrpeerC".into(),
        first_observed_at: 200,
        last_observed_at: 200,
        first_observed_round: 5,
        last_observed_round: 5,
        observation_count: 1,
    };
    advertised_checkpoint
        .active
        .as_mut()
        .expect("peerC active checkpoint")
        .staged_advertisements = vec![advertisement.clone()];
    advertised_completed.advertisements = vec![advertisement];
    let checkpoint_candidates = transitions
        .iter()
        .map(|(peer_id, (checkpoint, _))| (peer_id.clone(), checkpoint.clone()))
        .collect::<Vec<_>>();
    let completed_candidates = transitions
        .into_iter()
        .map(|(peer_id, (_, completed))| (peer_id, completed))
        .collect::<Vec<_>>();
    s.checkpoint_crawl(
        &ActiveCrawl {
            round_id: 5,
            started_at: 100,
            last_checkpoint_at: 200,
            address_observations: status.address_observations.clone(),
            ..Default::default()
        },
        &checkpoint_candidates,
    )
    .unwrap();
    s.commit_crawl_round(
        5,
        &[(b"peerA".to_vec(), node_a), (b"peerB".to_vec(), node_b)],
        &[],
        &completed_candidates,
        &[],
        &status,
        &[(
            Metric::VerifiedPeers,
            Granularity::Hour,
            10,
            HistoryPoint {
                scalar: 2,
                buckets: vec![],
            },
        )],
        &[],
    )
    .unwrap();
    s
}

#[test]
fn network_store_helper_seeds_two_nodes() {
    let s = test_network_store();
    assert_eq!(s.scan_nodes().unwrap().len(), 2);
    assert!(s.get_network_status().unwrap().is_some());
}

// ---------------------------------------------------------------------------
// Real indexer writer fixtures (Task 5.1)
//
// These drive the production `BatchWriter` daily writer and the production
// `EntityStatsOverlay`/undo-log rollback, so an API test can assert what the
// endpoints serve after a REAL shallow fork instead of after a hand-seeded
// `put_token_daily_delta`. Seeding rows directly cannot pin this behaviour:
// it never writes an undo pre-image, so it cannot tell a correct rollback
// from one that deletes the bucket.
// ---------------------------------------------------------------------------

/// 2026-09-22 09:00:00 UTC+8 — the UTC+8 calendar day every fixture block lands on.
pub const WRITER_FIXTURE_TS_MS: i64 = 1_790_038_800_000;
/// The `date_yyyymmdd` key component `WRITER_FIXTURE_TS_MS` belongs to.
pub const WRITER_FIXTURE_DATE: u32 = 20_260_922;

/// One block's token daily contribution: `(block, type_hash, capacity, knowledge)`.
pub type TokenDailyBlock = (i64, [u8; 32], i128, i128);

/// Every indexed item names its creating block, and the indexer writes every
/// indexed block's header, so a fixture that puts items holds their creating
/// blocks' headers too: every item answer states that block's time (polish
/// lane L, 6.3), read from its header, and refuses an item whose block has
/// none. Puts a fixture header for each creating block of a spore or a cluster,
/// an m-NFT or an identity in `store` that has none yet.
/// An item's or a cluster's `createdBlockTimestamp` is its creating block's
/// header time in ms, as the store holds it (polish lane L, 6.3).
pub fn assert_created_block_time(store: &CkbadgerStore, json: &serde_json::Value) {
    let block = json["createdAtBlock"]
        .as_i64()
        .unwrap_or_else(|| panic!("no createdAtBlock: {json}"));
    let header = store.get_block_header(block).unwrap().expect("header");
    assert_eq!(
        json["createdBlockTimestamp"],
        header.timestamp.to_string(),
        "the creating block {block}'s time: {json}"
    );
}

pub fn seed_creating_headers(store: &CkbadgerStore) {
    let mut blocks = std::collections::BTreeSet::new();
    for (_, entry) in store.list_spores(usize::MAX).unwrap() {
        blocks.insert(entry.created_at_block);
    }
    for (_, entry) in store.list_mnfts(usize::MAX).unwrap() {
        blocks.insert(entry.created_at_block);
    }
    for (_, entry) in store.list_identities(usize::MAX).unwrap() {
        blocks.insert(entry.created_at_block);
    }
    let mut batch = StoreBatch::new(store);
    for block in blocks {
        if store.get_block_header(block).unwrap().is_none() {
            batch.put_block_header(block, &writer_fixture_header(block));
        }
    }
    batch.commit().unwrap();
}

fn writer_fixture_header(block_num: i64) -> CachedBlockHeader {
    let mut hash = vec![0u8; 32];
    hash[0..8].copy_from_slice(&block_num.to_le_bytes());
    CachedBlockHeader {
        hash,
        timestamp: WRITER_FIXTURE_TS_MS + block_num * 1_000,
        epoch_number: 11,
        epoch_index: (block_num % 1800) as i32,
        epoch_length: 1800,
        dao: vec![0u8; 32],
        transactions_count: 0,
        uncles_count: 0,
        proposals_count: 0,
        compact_target: 0x1e083126,
        miner_lock_hash: None,
        cycles: None,
        chain_time_ms: WRITER_FIXTURE_TS_MS + block_num * 1_000,
    }
}

/// Rollback fails fast when the boundary epoch row is missing, so a fixture has
/// to uphold the same invariant the real write path does.
fn seed_writer_fixture_epoch(store: &CkbadgerStore, blocks: &[TokenDailyBlock]) {
    let Some(lo) = blocks.iter().map(|(b, ..)| *b).min() else {
        return;
    };
    let hi = blocks.iter().map(|(b, ..)| *b).max().unwrap();
    let existing = store.get_epoch_stats(11).unwrap();
    let (start_block, start_timestamp) = match &existing {
        Some(row) => (row.start_block.min(lo), row.start_timestamp),
        None => (
            lo,
            chrono::DateTime::from_timestamp_millis(WRITER_FIXTURE_TS_MS + lo * 1_000).unwrap(),
        ),
    };
    let end_block = existing
        .as_ref()
        .and_then(|row| row.end_block)
        .unwrap_or(hi)
        .max(hi);
    store
        .put_epoch_stats(
            11,
            &EpochStats {
                epoch_number: 11,
                start_block,
                end_block: Some(end_block),
                blocks_count: (end_block - start_block + 1) as i32,
                length: 1800,
                start_timestamp,
                end_timestamp: None,
                transactions_count: 0,
            },
        )
        .unwrap();
}

/// Commit one batch of blocks through the real per-block token daily writer:
/// one journaled `StoreBatch`, one `EntityStatsOverlay` on its block overlay,
/// per-block journal entries, one final write per touched key — the exact
/// shape `write_parsed_batch` uses in production.
pub fn commit_token_daily_blocks(
    writer: &BatchWriter,
    store: &CkbadgerStore,
    blocks: &[TokenDailyBlock],
) {
    // The live batch's shape: one journaled block overlay, the entity stats
    // overlay its stats side.
    let block_overlay = ckbadger_store::SharedBlockOverlay::new(store).unwrap();
    let mut batch = StoreBatch::journaled(store, &block_overlay, 0);
    let mut overlay = EntityStatsOverlay::sharing(&block_overlay);
    let mut journal_seqs: std::collections::HashMap<i64, u64> = std::collections::HashMap::new();

    // Each entry is one transaction touching the token's cells.
    let mut changes = TokenDailyChanges::<EntityDateKey>::new();
    for (block, type_hash, capacity, knowledge) in blocks {
        // One member cell per transaction: created when the capacity rises,
        // consumed when it falls.
        changes
            .add_tx(
                *block,
                (type_hash.to_vec(), WRITER_FIXTURE_DATE),
                *capacity,
                *knowledge,
                i64::try_from(capacity.signum()).unwrap(),
            )
            .unwrap();
    }
    writer
        .update_token_daily_deltas_batch(&changes, &mut overlay)
        .unwrap();
    overlay.stage_final(&mut batch).unwrap();
    // This fixture starts at block 1. Materialize its genesis predecessor.
    if store.get_block_header(0).unwrap().is_none() {
        batch.at(0).put_block_header(0, &writer_fixture_header(0));
    }
    let distinct_blocks: std::collections::BTreeSet<i64> =
        blocks.iter().map(|(block, ..)| *block).collect();
    for block in distinct_blocks {
        batch
            .at(block)
            .put_block_header(block, &writer_fixture_header(block));
    }
    batch
        .stage_journal(&mut |block| {
            ckbadger_store::block_overlay::journal_seq(&mut journal_seqs, block)
        })
        .unwrap();
    batch.commit().unwrap();
    seed_writer_fixture_epoch(store, blocks);
}

/// The production rollback (the block journal) to `fork_point`.
pub fn rollback_entity_stats(store: &CkbadgerStore, fork_point: i64) {
    store.rollback_to_block(fork_point).unwrap();
}

/// Deep-fork pause fixture shared by cycles dispatch regression tests.
pub fn seed_deep_fork_pause(store: &CkbadgerStore, fork_point: i64) {
    store
        .update_sync_status(|status| {
            status.deep_fork_detected = true;
            status.deep_fork_info = Some(DeepForkInfo {
                db_tip: 150,
                db_tip_hash: vec![0x11; 32],
                chain_tip: 151,
                chain_tip_hash: vec![0x22; 32],
                depth: 50,
                fork_point,
            });
        })
        .unwrap();
}

/// A test's token as the indexer writes it, its label where label import keeps it (resync fix
/// round 3, item 3, tests SHOULD-2): a token whose source is `Label` (its name, symbol, decimals,
/// icon and description the label's) is split into the chain's row, the label's fields out of it
/// (its bound chain metadata's where it has some, as the indexer's merge gives them), and the
/// label, which the API joins when it reads the token; any other token is the row as it is. So a
/// route that read the row without the join would answer no label's name.
pub fn token_as_indexed(
    token: &ckbadger_store::types::TokenInfo,
) -> (
    ckbadger_store::types::TokenInfo,
    Option<ckbadger_store::types::TokenLabel>,
) {
    use ckbadger_store::types::TokenMetadataSource;
    if token.metadata_source != Some(TokenMetadataSource::Label) {
        return (token.clone(), None);
    }
    let label = ckbadger_store::types::TokenLabel {
        name: token.name.clone().expect("a label names the token"),
        symbol: token
            .symbol
            .clone()
            .expect("a label states the token's symbol"),
        decimals: token.decimals.expect("a label states the token's decimals"),
        icon_url: token.icon_url.clone(),
        description: token.description.clone(),
    };
    let mut row = token.clone();
    row.icon_url = None;
    row.description = None;
    match &token.chain_metadata {
        Some(chain) => {
            row.name = chain.name.clone();
            row.symbol = chain.symbol.clone();
            row.decimals = Some(i32::from(chain.decimals));
            row.metadata_source = Some(TokenMetadataSource::Chain);
        }
        None => {
            row.name = None;
            row.symbol = None;
            row.decimals = None;
            row.metadata_source = None;
        }
    }
    (row, Some(label))
}

/// Write `token` at `type_hash` as the indexer and label import would ([`token_as_indexed`]).
pub fn put_token_as_indexed(
    store: &CkbadgerStore,
    type_hash: &[u8],
    token: &ckbadger_store::types::TokenInfo,
) -> anyhow::Result<()> {
    let (row, label) = token_as_indexed(token);
    store.put_token_direct(type_hash, &row)?;
    if let Some(label) = label {
        store.put_token_label_direct(type_hash, &label)?;
    }
    Ok(())
}

/// [`put_token_as_indexed`] with the row in `batch` (the label beside it, label import's write).
pub fn put_token_in_batch_as_indexed(
    batch: &mut StoreBatch,
    type_hash: &[u8],
    token: &ckbadger_store::types::TokenInfo,
) {
    let (row, label) = token_as_indexed(token);
    batch.put_token(type_hash, &row);
    if let Some(label) = label {
        batch
            .store()
            .put_token_label_direct(type_hash, &label)
            .expect("write the token's label");
    }
}

/// Node-backed block routes now require actual serialized evidence. These
/// fixtures retain each test's canonical hashes and economics while seeding
/// the node's independent read-only database with matching transactions.
pub fn attach_block_evidence(config: AppConfig, numbers: &[i64]) -> AppConfig {
    attach_block_evidence_with_message(config, numbers, b"ckb 0.210.0")
}

/// [`attach_block_evidence`] with every cellbase witness carrying `message`.
pub fn attach_block_evidence_with_message(
    config: AppConfig,
    numbers: &[i64],
    message: &[u8],
) -> AppConfig {
    attach_block_evidence_mined_by(config, numbers, &fixture_miner_lock(), message)
}

/// [`attach_block_evidence_with_message`] with every cellbase witness naming
/// `miner_lock` as the block's miner (the lock its reward pays).
pub fn attach_block_evidence_mined_by(
    config: AppConfig,
    numbers: &[i64],
    miner_lock: &ckb_types::packed::Script,
    message: &[u8],
) -> AppConfig {
    attach_block_evidence_full(config, numbers, miner_lock, message, &|number, i| {
        use ckb_types::{core, prelude::*};
        core::BlockBuilder::default()
            .number((number as u64).pack())
            .epoch(core::EpochNumberWithFraction::new(1, 0, 1800).pack())
            .nonce((i as u128).pack())
            .build()
            .as_uncle()
    })
}

/// The miner lock every `attach_block_evidence*` cellbase names unless the
/// test names another: an unregistered code hash, `type`, args `0x11 × 20`.
pub fn fixture_miner_lock() -> ckb_types::packed::Script {
    use ckb_types::{packed, prelude::*};
    packed::Script::new_builder()
        .code_hash(packed::Byte32::new([0x99; 32]))
        .hash_type(1u8.into())
        .args(ckb_types::bytes::Bytes::from(vec![0x11; 20]).pack())
        .build()
}

/// [`attach_block_evidence_with_message`] with block `number`'s uncle `i`
/// (of the header's `uncles_count`) built by `uncle(number, i)`.
pub fn attach_block_evidence_with_uncles(
    config: AppConfig,
    numbers: &[i64],
    message: &[u8],
    uncle: &dyn Fn(i64, i32) -> ckb_types::core::UncleBlockView,
) -> AppConfig {
    attach_block_evidence_full(config, numbers, &fixture_miner_lock(), message, uncle)
}

fn attach_block_evidence_full(
    mut config: AppConfig,
    numbers: &[i64],
    miner_lock: &ckb_types::packed::Script,
    message: &[u8],
    uncle: &dyn Fn(i64, i32) -> ckb_types::core::UncleBlockView,
) -> AppConfig {
    use ckb_types::{core, packed, prelude::*};
    let mut blocks = Vec::new();
    for &number in numbers {
        let mut header = config.store.get_block_header(number).unwrap().unwrap();
        if header.transactions_count == 0 {
            header.transactions_count = 1;
        }
        let witness = packed::CellbaseWitness::new_builder()
            .lock(miner_lock.clone())
            .message(ckb_types::bytes::Bytes::from(message.to_vec()).pack())
            .build();
        let cellbase = core::TransactionBuilder::default()
            .input(packed::CellInput::new_cellbase_input(number as u64))
            .output(packed::CellOutput::new_builder().build())
            .output_data(ckb_types::bytes::Bytes::new().pack())
            .witness(witness.as_bytes().pack())
            .build();
        let mut transactions = vec![cellbase];
        for index in 1..header.transactions_count {
            transactions.push(
                core::TransactionBuilder::default()
                    .header_dep(packed::Byte32::new([index as u8; 32]))
                    .build(),
            );
        }
        let mut batch = StoreBatch::new(&config.store);
        // The node block names the store's block below it as its parent (the
        // store keeps no parent hash); index one when the fixture has none.
        let parent_hash = if number == 0 {
            vec![0u8; 32]
        } else if let Some(parent) = config.store.get_block_header(number - 1).unwrap() {
            parent.hash
        } else {
            let mut parent = header.clone();
            parent.hash = vec![0x11; 32];
            parent.hash[..8].copy_from_slice(&(number - 1).to_be_bytes());
            parent.timestamp -= 10_000;
            parent.chain_time_ms = parent.timestamp;
            batch.put_block_header(number - 1, &parent);
            parent.hash
        };
        // Every block below an indexed block is indexed: the block whose
        // reward this one's cellbase pays (mainnet window, `number - 11`) too.
        let target = number - 11;
        if target > 0
            && target != number - 1
            && config.store.get_block_header(target).unwrap().is_none()
        {
            let mut paid = header.clone();
            paid.hash = vec![0xEE; 32];
            paid.hash[..8].copy_from_slice(&target.to_be_bytes());
            paid.timestamp -= 110_000;
            paid.chain_time_ms = paid.timestamp;
            batch.put_block_header(target, &paid);
        }
        for (index, tx) in transactions.iter().enumerate() {
            batch.put_tx_index(
                number,
                index as i32,
                &TxIndexEntry {
                    tx_hash: tx.hash().unpack(),
                    is_cellbase: index == 0,
                    timestamp: header.timestamp,
                    inputs_count: tx.inputs().len() as i16,
                    outputs_count: tx.outputs().len() as i16,
                    fee: if index == 0 { 0 } else { 12345 },
                    tx_size: tx.data().as_slice().len() as i32,
                    cycles: if index == 0 { None } else { Some(1234567) },
                    semantic_tags: 0,
                },
            );
        }
        batch.put_block_header(number, &header);
        batch.commit().unwrap();
        let proposals = (0..header.proposals_count)
            .map(|i| packed::ProposalShortId::new([i as u8; 10]))
            .collect();
        let uncles = (0..header.uncles_count).map(|i| uncle(number, i)).collect();
        let block = core::BlockBuilder::default()
            .parent_hash(packed::Byte32::from_slice(&parent_hash).unwrap())
            .set_proposals(proposals)
            .set_uncles(uncles)
            .number((number as u64).pack())
            .timestamp((header.timestamp as u64).pack())
            .epoch(
                core::EpochNumberWithFraction::new(
                    header.epoch_number as u64,
                    header.epoch_index as u64,
                    header.epoch_length as u64,
                )
                .pack(),
            )
            .set_transactions(transactions)
            .build()
            .fake_hash(packed::Byte32::from_slice(&header.hash).unwrap());
        blocks.push(block);
    }
    let chain = seed_ckb_chain(&blocks);
    config.ckb_db_path = chain.path;
    config.ckb_db_cleanup = Some(chain.cleanup);
    config
}

/// Export an API answer a frontend fixture is made from: with
/// `CKBADGER_D4_PRODUCER_DIR` set, `value` is written there as `<name>.json`
/// (pretty-printed); without it, nothing. The frontend test that uses the
/// fixture names the test that exports it.
pub fn capture_producer(name: &str, value: &serde_json::Value) {
    if let Some(dir) = std::env::var_os("CKBADGER_D4_PRODUCER_DIR") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("{name}.json")),
            serde_json::to_vec_pretty(value).unwrap(),
        )
        .unwrap();
    }
}

/// A block header's DAO field with this accumulated rate (`[C | AR | S | U]`, little-endian u64s;
/// the rest zero), where a fixture's DAO records read their block's AR as the indexer does.
pub fn dao_field_with_ar(ar: u64) -> Vec<u8> {
    let mut dao = vec![0u8; 32];
    dao[8..16].copy_from_slice(&ar.to_le_bytes());
    dao
}

/// The Nervos DAO records the indexer's live DAO writer leaves in the store for one deposit's
/// history (`crates/indexer/src/db/writer/dao.rs`), mirrored field for field so a fixture states
/// what the indexer writes (lane J6, READ-J6 L2):
/// - the deposit (`build_dao_cache_entry`): status 0; its capacity, its exact occupied capacity
///   (`occupied_capacity_shannons` of 8 bytes of data, its lock's args, the DAO type's empty
///   args), its block, that block's AR, its timestamp and chain time, its lock hash;
/// - its withdrawal request at the same index (`apply_withdraw_request`): status 1; the request's
///   transaction, index and block, that block's AR, the request cell's occupied capacity; and the
///   request's `dao_by_withdraw_tx` row (`stage`);
/// - its completion (`apply_withdraw_completion`): status 2; the completion's block and
///   transaction, the output it pays (`infer_withdraw_to_output_index_from_outputs`, given by the
///   fixture), the compensation frozen at the request (`dao_frozen_request_compensation`).
///
/// The store keeps the deposit's last state and the request row: [`DaoHistory::put`].
///
/// Bound to the writer by `api_dao_consumed_cells::dao_history_states_the_rows_the_live_dao_writer_writes`
/// (lane D7, READ-J6 M3): the real live writer writes a history of two deposits (one under a
/// lock of 33 bytes of args, whose request's lock has 20), both requested, one completed, a block
/// a batch, and after each block its `dao_deposits` and `dao_by_withdraw_tx` rows are, decoded
/// field for field, the rows this helper builds for that history (blocks whose timestamps rise).
///
/// Its two limits, where it states another store than the writer writes (no fixture today has
/// either history):
/// - it writes its one `timestamp_ms` into both `deposit_timestamp` and `deposit_chain_time_ms`.
///   The writer stores the block's own timestamp and the chain's running-maximum time, which
///   differ for a deposit in a block whose timestamp is behind the chain time (legal on chain,
///   POSTMORTEM STATS-014): such a history is not what the writer stores;
/// - it counts a DAO cell's occupied capacity with empty type args (`Some(0)`). The writer counts
///   the cell's own type args.
pub struct DaoHistory {
    key: [u8; 34],
    entry: DaoDepositCacheEntry,
    request: Option<([u8; 32], i16)>,
}

impl DaoHistory {
    #[allow(clippy::too_many_arguments)]
    pub fn deposit(
        tx: &[u8; 32],
        index: i16,
        capacity: i64,
        lock_args_len: usize,
        lock_hash: &[u8],
        block: i64,
        ar: i64,
        timestamp_ms: i64,
    ) -> Self {
        Self {
            key: ckbadger_store::keys::encode_outpoint(tx, index),
            entry: DaoDepositCacheEntry {
                capacity,
                occupied_capacity: ckbadger_common::dao::occupied_capacity_shannons(
                    8,
                    lock_args_len,
                    Some(0),
                )
                .unwrap(),
                deposit_block_number: block,
                deposit_timestamp: timestamp_ms,
                deposit_chain_time_ms: timestamp_ms,
                lock_script_hash: lock_hash.to_vec(),
                deposit_ar: ar,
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
            request: None,
        }
    }

    /// Asked to withdraw by the transaction `tx`, whose output `index` (the deposit's input
    /// index) is the request cell, with that cell's lock args.
    pub fn requested(
        mut self,
        tx: &[u8; 32],
        index: i16,
        block: i64,
        ar: i64,
        lock_args_len: usize,
    ) -> Self {
        assert_eq!(self.entry.status, 0, "a request consumes an active deposit");
        assert!(
            block > self.entry.deposit_block_number,
            "a request follows its deposit's block"
        );
        self.entry.status = 1;
        self.entry.withdraw_request_block = Some(block);
        self.entry.withdraw_request_tx = Some(tx.to_vec());
        self.entry.withdraw_request_output_index = Some(index);
        self.entry.withdraw_request_ar = Some(ar);
        self.entry.withdraw_request_occupied_capacity = Some(
            ckbadger_common::dao::occupied_capacity_shannons(8, lock_args_len, Some(0)).unwrap(),
        );
        self.request = Some((*tx, index));
        self
    }

    /// Completed by the transaction `tx`, paying its output `withdraw_to`.
    pub fn completed(mut self, tx: &[u8; 32], block: i64, withdraw_to: Option<i16>) -> Self {
        assert_eq!(self.entry.status, 1, "a completion consumes a request");
        assert!(
            self.entry.withdraw_request_block.unwrap() < block,
            "a completion follows its request's block"
        );
        let compensation = ckbadger_store::dao_frozen_request_compensation(&self.entry).unwrap();
        self.entry.status = 2;
        self.entry.withdraw_block = Some(block);
        self.entry.withdraw_tx = Some(tx.to_vec());
        self.entry.withdraw_to_output_index = withdraw_to;
        self.entry.compensation = Some(compensation);
        self
    }

    pub fn entry(&self) -> &DaoDepositCacheEntry {
        &self.entry
    }

    /// The rows the history leaves: the deposit's last state, and its request's
    /// `dao_by_withdraw_tx` row.
    pub fn put(&self, batch: &mut StoreBatch) {
        batch.put_dao_deposit(&self.key, &self.entry);
        if let Some((tx, index)) = self.request {
            batch.put_dao_by_withdraw_tx(&tx, index, &self.key);
        }
    }
}
